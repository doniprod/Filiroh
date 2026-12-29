//! Téléchargement auprès de l'auteur. À défaut de lien entre deux membres,
//! le créateur peut toujours relayer le flux sans créer de copie locale.
use crate::{
    App,
    db::Message,
    files,
    transfer::Job,
    wire::{self, Reply, Request},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use rusqlite::params;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::{sleep, timeout},
};

const IDLE: Duration = Duration::from_secs(45);

fn fetch(room: &str, id: &str) -> Request {
    Request::RoomFetch {
        room: room.to_owned(),
        id: id.to_owned(),
    }
}

impl App {
    fn room_connection(&self, peer: &str) -> Result<Connection> {
        self.0
            .network
            .lock()
            .as_ref()
            .and_then(|n| n.mesh_connection(peer).or_else(|| n.connection(peer)))
            .context(
                "L’auteur du fichier doit être connecté. Réessayez lorsque la liaison est établie.",
            )
    }

    pub(crate) fn room_file_action(&self, cmd: &str, room: &str, id: &str) -> Result<Value> {
        let db = self.0.db.lock();
        if cmd == "room_download" {
            let (m, next) = self.room_file_route(&db, room, id, None)?;
            ensure!(
                !m.mine
                    && matches!(
                        m.status.as_str(),
                        "offered" | "paused" | "failed" | "declined"
                    ),
                "Cette réception n’est plus disponible."
            );
            let peer = next.context("Auteur introuvable.")?;
            let conn = self.room_connection(&peer)?;
            let meta = m.file.context("Aucun fichier.")?;
            files::validate(&meta)?;
            let destination = self.target_for(&db, "", room, &m.token)?;
            let job = self.job(&peer, &m.token, false)?;
            if let Err(e) = db.0.execute(
                "UPDATE room_posts SET status='transferring', path=?,error='' WHERE token=?",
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
            let request = fetch(room, id);
            tokio::spawn(async move {
                let result = tokio::select! {
                    biased;
                    _ = job.stop.cancelled() => Err(anyhow!("")),
                    r = async {
                        let _slot = app.0.file_slots.acquire().await?;
                        files::download_from(&destination, &m.token, &meta, |offset| async move {
                            let (reply,rx) = wire::fetch(&conn, request, offset).await
                                .context("Connexion interrompue. Réessayez une fois l’auteur en ligne.")?;
                            ensure!(matches!(reply, Reply::Ok), "Fichier indisponible. Vérifiez que l’auteur est en ligne et que le fichier est encore partagé.");
                            Ok(rx)
                        }, |n| job.transferred(n)).await
                    } => r
                };
                let db = app.0.db.lock();
                if result.is_ok() {
                    app.0.partials.lock().remove(&m.token);
                }
                let _ = match result {
                    Ok(path) => db.0.execute(
                        "UPDATE room_posts SET status='done', path=?, error=''
                         WHERE token=? AND status='transferring'",
                        params![path.to_str(), m.token],
                    ),
                    Err(e) => db.0.execute(
                        "UPDATE room_posts SET status='paused', error=?
                         WHERE token=? AND status='transferring'",
                        params![e.to_string(), m.token],
                    ),
                };
                app.finish_job(&m.token);
            });
            return Ok(Value::Null);
        }
        let m = db.room_message(room, id)?;
        ensure!(
            !m.mine && m.file.is_some(),
            "Ce fichier n’est pas une réception."
        );
        match (cmd, m.status.as_str()) {
            ("room_reveal", "done") => {
                ensure!(m.path()?.exists(), "Cet élément a été déplacé ou supprimé.");
                return Ok(json!(m.path()?));
            }
            ("room_cancel", "transferring") => {
                if let Some(job) = self.0.jobs.lock().get(&m.token) {
                    job.stop.cancel();
                }
            }
            ("room_decline", "offered" | "paused" | "failed") => {
                db.0.execute(
                    "UPDATE room_posts SET status='declined', error='' WHERE token=?",
                    [&m.token],
                )?;
                self.stop_peer("", &[m.token]);
            }
            _ => bail!("Cette action n’est plus disponible."),
        }
        Ok(Value::Null)
    }

    // L’inscription du flux et la validation se font sous le même verrou.
    // Un retrait de membre ou de fichier peut donc annuler même un flux en attente.
    fn room_source(
        &self,
        peer: &str,
        room: &str,
        id: &str,
    ) -> Result<(Message, Option<Connection>, String, Job)> {
        let db = self.0.db.lock();
        let (m, next) = self.room_file_route(&db, room, id, Some(peer))?;
        files::validate(m.file.as_ref().context("Aucun fichier.")?)?;
        let source = if let Some(next) = next {
            ensure!(next != peer && !m.mine, "Auteur incorrect.");
            Some(self.room_connection(&next)?)
        } else {
            ensure!(
                m.mine && matches!(m.status.as_str(), "offered" | "queued"),
                "Offre indisponible."
            );
            m.path()?;
            None
        };
        let (token, job) = self.room_stream(room, id, peer)?;
        Ok((m, source, token, job))
    }

    pub(crate) async fn serve_room(
        &self,
        peer: &str,
        room: &str,
        id: &str,
        mut tx: SendStream,
        mut rx: RecvStream,
    ) -> Result<()> {
        let Ok((m, source, token, job)) = self.room_source(peer, room, id) else {
            wire::reply(&mut tx, Reply::Denied).await?;
            tx.finish()?;
            return Ok(());
        };
        let stopped = tx.stopped();
        let result = tokio::select! {
            biased;
            _ = job.stop.cancelled() => Err(anyhow!("Partage interrompu.")),
            _ = stopped => Err(anyhow!("Réception interrompue.")),
            result = async {
                wire::reply(&mut tx, Reply::Ok).await?;
                // Un relais ne monopolise pas un emplacement d’envoi de l’auteur.
                // Deux hôtes de discussions distinctes peuvent ainsi se servir mutuellement.
                let slots = if source.is_some() { &self.0.room_relay_slots } else { &self.0.upload_slots };
                let slot = slots.acquire();
                tokio::pin!(slot);
                let _permit = loop {
                    tokio::select! {
                        permit = &mut slot => break permit?,
                        _ = sleep(Duration::from_secs(5)) => {
                            timeout(IDLE, tx.write_u8(0)).await??;
                        }
                    }
                };
                let meta = m.file.as_ref().context("Aucun fichier.")?;
                if let Some(source) = source {
                    let offset = resume_offset(&mut rx, meta.size).await?;
                    let (reply, mut from_author) = wire::fetch(&source, fetch(room, id), offset).await?;
                    if !matches!(reply, Reply::Ok) {
                        timeout(IDLE, tx.write_u8(2)).await??;
                        tx.finish()?;
                        return Ok(());
                    }
                    relay(&mut from_author, &mut tx, meta.size - offset, |n| job.transferred(offset + n)).await
                } else {
                    files::serve(m.path()?, meta, &mut tx, &mut rx, |n| job.transferred(n)).await
                }
            } => result
        };
        if result.is_err() {
            // Une fermeture implicite du flux QUIC pourrait être interprétée comme un FIN réussi.
            let _ = tx.reset(1u8.into());
        }
        self.finish_job(&token);
        result
    }
}

// Uniquement une position (u64, ordre réseau) et FIN vers l’auteur.
async fn resume_offset(rx: &mut (impl AsyncRead + Unpin), size: u64) -> Result<u64> {
    let offset = timeout(IDLE, rx.read_u64()).await??;
    ensure!(
        offset <= size && timeout(IDLE, rx.read(&mut [0])).await?? == 0,
        "Position de reprise incorrecte."
    );
    Ok(offset)
}

// Rejouer le protocole de files::serve. La vérification BLAKE3 de la copie
// complète (y compris les octets précédant la reprise) reste chez le destinataire.
async fn relay(
    rx: &mut (impl AsyncRead + Unpin),
    tx: &mut (impl AsyncWrite + Unpin),
    mut remaining: u64,
    progress: impl Fn(u64),
) -> Result<()> {
    let mut waits = 0;
    loop {
        let code = timeout(IDLE, rx.read_u8()).await??;
        match code {
            0 => {
                // Une vérification produit au plus un témoin toutes les cinq secondes.
                waits += 1;
                ensure!(waits <= 17_280, "Vérification trop longue.");
                timeout(IDLE, tx.write_u8(0)).await??;
            }
            1 => break,
            2 => {
                timeout(IDLE, tx.write_u8(2)).await??;
                timeout(IDLE, tx.shutdown()).await??;
                return Ok(());
            }
            _ => bail!("Réponse de transfert incorrecte."),
        }
    }
    timeout(IDLE, tx.write_u8(1)).await??;
    let total = remaining;
    let mut report = files::reporter(progress, total);
    report(0);
    let mut block = vec![0; 128 * 1024];
    loop {
        let len = timeout(IDLE, rx.read(&mut block)).await??;
        if len == 0 {
            ensure!(remaining == 0, "Fichier incomplet.");
            timeout(IDLE, tx.shutdown()).await??;
            return Ok(());
        }
        ensure!(len as u64 <= remaining, "Taille du fichier dépassée.");
        timeout(IDLE, tx.write_all(&block[..len])).await??;
        remaining -= len as u64;
        report(total - remaining);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn relay_validates_resume_before_contacting_the_author() {
        let mut bytes = 7u64.to_be_bytes().to_vec();
        assert_eq!(resume_offset(&mut bytes.as_slice(), 7).await.unwrap(), 7);
        assert!(resume_offset(&mut bytes.as_slice(), 6).await.is_err());
        assert!(resume_offset(&mut &bytes[..7], 9).await.is_err());
        bytes.push(0);
        assert!(resume_offset(&mut bytes.as_slice(), 9).await.is_err());
    }

    #[tokio::test]
    async fn relay_forwards_only_controls_and_the_requested_suffix() {
        for bytes in [vec![1], vec![0, 0, 2]] {
            let mut out = vec![];
            relay(&mut bytes.as_slice(), &mut out, 0, |_| {})
                .await
                .unwrap();
            assert_eq!(out, bytes);
        }
        let mut response = vec![0, 0, 1];
        response.extend((0..400_123).map(|i| (i % 251) as u8));
        let mut out = vec![];
        let progress = std::cell::Cell::new(0);
        relay(&mut response.as_slice(), &mut out, 400_123, |n| {
            progress.set(n)
        })
        .await
        .unwrap();
        assert_eq!(progress.get(), 400_123);
        assert_eq!(out, response);
        for bytes in [vec![9], vec![1, 4], vec![1, 4, 5, 6], vec![0; 17_281]] {
            let mut out = vec![];
            assert!(
                relay(&mut bytes.as_slice(), &mut out, 2, |_| {})
                    .await
                    .is_err()
            );
            if bytes[0] != 0 {
                assert!(out.len() <= 3);
            }
        }
    }
}
