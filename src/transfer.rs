use crate::{
    App,
    db::Message,
    files,
    speed::Rate,
    uid,
    wire::{self, Reply, Request},
};
use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::{RecvStream, SendStream};
use parking_lot::Mutex;
use rusqlite::params;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct Job {
    peer: String,
    pub stop: CancellationToken,
    pub(crate) bytes: Arc<AtomicU64>,
    pub(crate) rate: Arc<Mutex<Rate>>,
    discard: Arc<AtomicBool>,
    pub(crate) serving: bool,
}

impl Job {
    // La préparation renseigne la jauge sans alimenter le débit.
    pub(crate) fn transferred(&self, position: u64) {
        self.rate.lock().record(std::time::Instant::now(), position);
        self.bytes.store(position, Relaxed);
    }
}

impl App {
    pub(crate) fn job(&self, peer: &str, token: &str, serving: bool) -> Result<Job> {
        let job = Job {
            peer: peer.into(),
            stop: CancellationToken::new(),
            bytes: Arc::default(),
            rate: Arc::default(),
            discard: Arc::default(),
            serving,
        };
        let mut jobs = self.0.jobs.lock();
        ensure!(
            !jobs.contains_key(token),
            "Transfert déjà en cours. Réessayez dans un instant."
        );
        jobs.insert(token.into(), job.clone());
        Ok(job)
    }

    pub(crate) fn finish_job(&self, token: &str) {
        #[cfg(target_os = "android")]
        crate::android::wake_exports();
        let job = self.0.jobs.lock().remove(token);
        if job.is_some_and(|j| j.discard.load(Relaxed))
            && let Some(dir) = self.0.partials.lock().remove(token)
        {
            let token = token.to_owned();
            tokio::task::spawn_blocking(move || {
                let _ = files::discard(&dir, &token);
            });
        }
    }

    pub(crate) fn stop_peer(&self, peer: &str, discard: &[String]) {
        let jobs = self.0.jobs.lock();
        for job in jobs.values().filter(|j| j.peer == peer) {
            job.stop.cancel();
        }
        let mut cleanup = Vec::new();
        for token in discard {
            if let Some(job) = jobs.get(token) {
                job.discard.store(true, Relaxed);
                job.stop.cancel();
            } else if let Some(dir) = self.0.partials.lock().remove(token) {
                cleanup.push((dir, token.clone()));
            }
        }
        drop(jobs);
        if !cleanup.is_empty() {
            tokio::task::spawn_blocking(move || {
                for (dir, token) in cleanup {
                    let _ = files::discard(&dir, &token);
                }
            });
        }
    }

    pub(crate) fn drafts(&self, paths: Vec<PathBuf>) -> Result<Vec<(PathBuf, files::Meta)>> {
        ensure!(
            (1..=32).contains(&paths.len()),
            "Choisissez de 1 à 32 fichiers ou dossiers."
        );
        let mut batch = Vec::new();
        for path in paths {
            let stat = path.symlink_metadata().context("Fichier inaccessible.")?;
            ensure!(
                (stat.is_file() || stat.is_dir()) && path.is_absolute() && !files::is_link(&stat),
                "Sélectionnez des fichiers ordinaires ou des dossiers locaux."
            );
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .context("Nom de fichier incompatible.")?
                .to_owned();
            let mut meta = files::draft(name, if stat.is_dir() { 0 } else { stat.len() })?;
            if stat.is_dir() {
                let source = path.canonicalize()?;
                let lower = |p: &std::path::Path| -> Result<PathBuf> {
                    Ok(p.to_str()
                        .context("Chemin incompatible.")?
                        .to_lowercase()
                        .into())
                };
                ensure!(
                    !lower(&self.0.profile)?.starts_with(lower(&source)?),
                    "Ce dossier contient le profil Filiroh. Sélectionnez seulement les sous-dossiers à partager."
                );
                meta.hash = crate::tree::PREFIX.to_owned();
            }
            batch.push((path, meta));
        }
        Ok(batch)
    }

    pub(crate) fn offer(&self, peer: &str, paths: Vec<PathBuf>) -> Result<()> {
        let drafts = self.drafts(paths)?;
        let db = self.0.db.lock();
        db.friend(peer)?;
        let tx = db.0.unchecked_transaction()?;
        let mut preparations = Vec::new();
        for (path, meta) in drafts {
            let token = db.insert(peer, &uid(), true, "", Some(&meta), Some(&path))?;
            preparations.push((token, path, meta.is_tree()));
        }
        tx.commit()?;
        for (token, path, tree) in preparations {
            self.prepare_for(vec![(peer.into(), token)], path, tree)?;
        }
        Ok(())
    }

    // Une lecture initiale du fichier par lot. Les destinataires partagent le
    // compteur, mais gardent chacun leur autorisation et leur propre annulation.
    pub(crate) fn prepare_for(
        &self,
        owners: Vec<(String, String)>,
        path: PathBuf,
        tree: bool,
    ) -> Result<()> {
        let progress = Arc::new(AtomicU64::new(0));
        let mut stops = Vec::with_capacity(owners.len());
        {
            let mut jobs = self.0.jobs.lock();
            ensure!(
                !owners.is_empty() && owners.iter().all(|(_, t)| !jobs.contains_key(t)),
                "Préparation déjà en cours."
            );
            for (peer, token) in &owners {
                let stop = CancellationToken::new();
                jobs.insert(
                    token.clone(),
                    Job {
                        peer: peer.clone(),
                        stop: stop.clone(),
                        bytes: progress.clone(),
                        rate: Arc::default(),
                        discard: Arc::default(),
                        serving: false,
                    },
                );
                stops.push(stop);
            }
        }
        let app = self.clone();
        tokio::spawn(async move {
            let result = tokio::select! {
                _=async {for stop in stops {stop.cancelled().await;}}=>Err(anyhow::anyhow!("Préparation interrompue.")),
                r=async {
                    let _slot=app.0.hash_slots.acquire().await?;
                    files::prepare_selection(&path,tree,|n|progress.store(n,Relaxed)).await
                }=>r,
            };
            let db = app.0.db.lock();
            let tokens =
                serde_json::json!(owners.iter().map(|(_, t)| t).collect::<Vec<_>>()).to_string();
            let queued = match result {
                Ok(f) => {
                    db.0.execute(
                        "UPDATE messages SET status='queued',size=?,hash=?,pending=1,error=''
                    WHERE token IN (SELECT value FROM json_each(?)) AND status='preparing'",
                        params![f.size as i64, f.hash, tokens],
                    )
                    .context("Impossible de préparer cet envoi.")
                }
                Err(e) => Err(e),
            };
            if let Err(e) = queued {
                let _ = db.0.execute(
                    "UPDATE messages SET status='failed',error=?
                    WHERE token IN (SELECT value FROM json_each(?)) AND status='preparing'",
                    params![e.to_string(), tokens],
                );
            }
            for (_, token) in owners {
                app.finish_job(&token);
            }
            drop(db);
            if let Some(net) = app.0.network.lock().as_ref() {
                net.queued(false);
            }
        });
        Ok(())
    }

    pub(crate) fn action(&self, cmd: &str, peer: &str, id: &str) -> Result<()> {
        let db = self.0.db.lock();
        db.friend(peer)?;
        let m = db.message(peer, id)?;
        let status = m.status.as_str();
        match cmd {
            "retry" if m.mine && status == "failed" => {
                if m.file.is_none() {
                    db.0.execute(
                        "UPDATE messages SET status='queued',pending=1,error='' WHERE token=?",
                        [m.token],
                    )?;
                } else {
                    let path = m.path()?.to_owned();
                    self.prepare_for(
                        vec![(peer.into(), m.token.clone())],
                        path,
                        m.file.as_ref().is_some_and(files::Meta::is_tree),
                    )?;
                    db.0.execute(
                        "UPDATE messages SET status='preparing',error='' WHERE token=?",
                        [m.token],
                    )?;
                }
            }
            "cancel"
                if m.mine
                    && m.file.is_some()
                    && matches!(status, "preparing" | "queued" | "offered") =>
            {
                db.0.execute(
                    "UPDATE messages SET status='cancelled',pending=?,error='' WHERE token=?",
                    params![status != "preparing", m.token],
                )?;
                if let Some(job) = self.0.jobs.lock().get(&m.token) {
                    job.stop.cancel();
                }
            }
            "cancel" if !m.mine && status == "transferring" => {
                if let Some(job) = self.0.jobs.lock().get(&m.token) {
                    job.stop.cancel();
                }
            }
            "decline" if !m.mine && matches!(status, "offered" | "paused" | "failed") => {
                db.0.execute(
                    "UPDATE messages SET status='declined',pending=1,error='' WHERE token=?",
                    [&m.token],
                )?;
                self.stop_peer("", &[m.token]);
            }
            "download" if !m.mine && matches!(status, "offered" | "paused" | "failed") => {
                let net = self
                    .0
                    .network
                    .lock()
                    .clone()
                    .context("Réseau indisponible.")?;
                let conn = net
                    .connection(peer)
                    .context("Votre ami doit être connecté pour transférer le fichier.")?;
                let meta = m.file.context("Aucun fichier.")?;
                let destination = self.target_for(&db, peer, "", &m.token)?;
                let job = self.job(peer, &m.token, false)?;
                if let Err(e) = db.0.execute(
                    "UPDATE messages SET status='transferring',path=?,error='' WHERE token=?",
                    params![destination.to_str(), m.token],
                ) {
                    self.finish_job(&m.token);
                    return Err(e.into());
                }
                self.0
                    .partials
                    .lock()
                    .insert(m.token.clone(), destination.clone());
                let app = self.clone();
                tokio::spawn(async move {
                    let result = tokio::select! {
                        _=job.stop.cancelled()=>Err(anyhow::anyhow!("")),
                        r=async {
                            let _slot=app.0.file_slots.acquire().await?;
                            files::download_from(&destination, &m.token, &meta, |offset| async move {
                                let (reply, rx) = wire::fetch(&conn, Request::Fetch { id: m.id }, offset).await
                                    .context("Connexion interrompue. Réessayez quand votre ami sera en ligne.")?;
                                ensure!(matches!(reply,Reply::Ok),"Fichier indisponible ou occupé. Réessayez dans un instant.");
                                Ok(rx)
                            }, |n| job.transferred(n)).await
                        }=>r
                    };
                    let db = app.0.db.lock();
                    if result.is_ok() {
                        app.0.partials.lock().remove(&m.token);
                    }
                    let _ = match result {
                        Ok(path) => db.0.execute(
                            "UPDATE messages SET status='done',pending=1,path=?,error=''
                            WHERE token=? AND status='transferring'",
                            params![path.to_str(), m.token],
                        ),
                        Err(e) => db.0.execute(
                            "UPDATE messages SET status='paused',error=?
                            WHERE token=? AND status='transferring'",
                            params![e.to_string(), m.token],
                        ),
                    };
                    drop(db);
                    app.finish_job(&m.token);
                    if let Some(net) = app.0.network.lock().as_ref() {
                        net.queued(false);
                    }
                });
            }
            _ => bail!("Cette action n’est plus disponible."),
        }
        Ok(())
    }

    // Only IDs are accepted over the network. The path comes exclusively from
    // this user's file picker and is bound to the peer that received the offer.
    fn authorized(&self, peer: &str, id: &str) -> Result<(Message, Job)> {
        let db = self.0.db.lock();
        db.friend(peer)?;
        let m = db.message(peer, id)?;
        ensure!(
            m.mine && m.file.is_some() && matches!(m.status.as_str(), "queued" | "offered"),
            "Offre indisponible."
        );
        let job = self.job(peer, &m.token, true)?;
        Ok((m, job))
    }
    pub(crate) async fn serve(
        &self,
        peer: &str,
        id: &str,
        mut tx: SendStream,
        mut rx: RecvStream,
    ) -> Result<()> {
        let Ok((m, job)) = self.authorized(peer, id) else {
            wire::reply(&mut tx, Reply::Denied).await?;
            tx.finish()?;
            return Ok(());
        };
        let result = tokio::select! {
            _=job.stop.cancelled()=>Ok(()),
            r=async {
                wire::reply(&mut tx,Reply::Ok).await?;
                // Même octet d'attente que pendant la vérification de la source.
                // Les destinataires supplémentaires patientent sans devoir relancer.
                let slot=self.0.upload_slots.acquire();
                tokio::pin!(slot);
                let _slot=loop {
                    tokio::select!{
                        permit=&mut slot=>break permit?,
                        _=tokio::time::sleep(std::time::Duration::from_secs(5))=>{
                            tokio::time::timeout(std::time::Duration::from_secs(10),tx.write_all(&[0])).await??;
                        }
                        _=tx.stopped()=>bail!("Réception interrompue."),
                    }
                };
                files::serve(m.path()?,m.file.as_ref().unwrap(),&mut tx,&mut rx,|n|job.transferred(n)).await
            }=>r
        };
        self.finish_job(&m.token);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn mixed_selection_never_includes_the_profile_or_creates_an_archive() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let profile = root.join("Profil");
        let app = App::open(profile.clone(), root.join("Destination")).await?;
        let docs = root.join("Documents");
        fs::create_dir(&docs)?;
        let file = root.join("Note.zip");
        fs::write(&file, b"fichier ordinaire")?;
        assert!(app.drafts(vec![profile.clone()]).is_err());
        assert!(app.drafts(vec![file.clone(), root.to_owned()]).is_err());
        let draft = app.drafts(vec![file, docs.clone()])?;
        assert!(!draft[0].1.is_tree());
        assert!(draft[1].1.is_tree());
        assert_eq!(draft[1].1.name, "Documents");
        assert_eq!(draft[1].0, docs);
        assert!(!profile.join("Envois").exists());
        app.shutdown().await;
        Ok(())
    }
}
