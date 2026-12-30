//! Filiroh's local command interface. The WebView never receives the private key
//! or a peer-supplied path. Each profile is independent.
#[cfg(target_os = "android")]
mod android;
#[cfg(any(test, target_os = "android"))]
mod android_saves;
mod archives;
mod db;
mod destinations;
mod files;
mod groups;
mod network;
mod photo;
mod rooms;
mod speed;
mod transfer;
mod tree;
mod updates;
mod view;
mod wire;

use anyhow::{Context, Result, bail, ensure};
use db::Db;
use iroh::{EndpointId, SecretKey};
use network::Network;
use parking_lot::Mutex;
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Semaphore;
pub use updates::release_url;
use uuid::Uuid;

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn uid() -> String {
    Uuid::new_v4().simple().to_string()
}

fn local_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback(),
        IpAddr::V6(v) => v.is_unique_local() || v.is_unicast_link_local() || v.is_loopback(),
    }
}

fn valid_name(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty()
            && s.chars().count() <= 32
            && !s
                .chars()
                .any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
        "Choisissez un pseudo de 1 à 32 caractères, sur une seule ligne."
    );
    Ok(())
}
fn valid_text(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty() && s.chars().count() <= 8000,
        "Le message doit contenir de 1 à 8 000 caractères."
    );
    Ok(())
}

#[derive(Clone)]
pub struct App(Arc<Inner>);

struct Inner {
    db: Mutex<Db>,
    key: SecretKey,
    downloads: PathBuf,
    partials: Mutex<HashMap<String, PathBuf>>,
    profile: PathBuf,
    network: Mutex<Option<Network>>,
    settings: tokio::sync::Mutex<()>,
    jobs: Mutex<HashMap<String, transfer::Job>>,
    hash_slots: Semaphore,
    file_slots: Semaphore,
    upload_slots: Semaphore,
    room_relay_slots: Semaphore,
    view_cache: Mutex<view::ViewCache>,
    updates: updates::Manager,
}

impl App {
    // Les tests Rust sur l'émulateur tournent sans JVM. Garder les clés de
    // leurs profils éphémères uniquement en mémoire pendant le test.
    #[cfg(all(test, target_os = "android"))]
    pub async fn open(profile: PathBuf, downloads: PathBuf) -> Result<Self> {
        static KEYS: std::sync::LazyLock<Mutex<HashMap<Vec<u8>, Vec<u8>>>> =
            std::sync::LazyLock::new(Default::default);
        let (db, key) = db::open(&profile, |data, encrypt| {
            if encrypt {
                let id = Uuid::new_v4().as_bytes().to_vec();
                KEYS.lock().insert(id.clone(), data.to_vec());
                Ok(id)
            } else {
                KEYS.lock()
                    .get(data)
                    .cloned()
                    .context("Profil de test inconnu")
            }
        })?;
        Self::start(profile, downloads, db, key).await
    }

    #[cfg(windows)]
    pub async fn open(profile: PathBuf, downloads: PathBuf) -> Result<Self> {
        let (db, key) =
            db::open(&profile, db::dpapi).context("Ouverture du profil Filiroh impossible.")?;
        Self::start(profile, downloads, db, key).await
    }

    async fn start(profile: PathBuf, downloads: PathBuf, db: Db, key: SecretKey) -> Result<Self> {
        let (name, internet) = db.profile()?;
        let profile = std::fs::canonicalize(profile)?;
        updates::cleanup(&profile);
        let partials = destinations::install(&db, &downloads)?;
        let archive_cache = profile.join("Envois");
        if archive_cache.exists() {
            let referenced = db.0.prepare(
                "SELECT path FROM messages WHERE mine=1 AND path IS NOT NULL AND status IN ('preparing','failed','queued','offered')
                 UNION SELECT path FROM room_posts WHERE mine=1 AND path IS NOT NULL AND revoked=0
                 AND status IN ('preparing','failed','queued','offered')"
            )?.query_map([], |r| r.get::<_,String>(0).map(PathBuf::from))?
              .collect::<rusqlite::Result<_>>()?;
            archives::purge(&archive_cache, &referenced);
        }
        let app = Self(Arc::new(Inner {
            db: Mutex::new(db),
            key,
            downloads,
            partials: Mutex::new(partials),
            profile,
            network: Mutex::new(None),
            settings: tokio::sync::Mutex::new(()),
            jobs: Mutex::new(HashMap::new()),
            hash_slots: Semaphore::new(2),
            file_slots: Semaphore::new(5),
            upload_slots: Semaphore::new(5),
            room_relay_slots: Semaphore::new(5),
            view_cache: Mutex::default(),
            updates: updates::Manager::default(),
        }));
        if !name.is_empty() {
            app.configure(&name, internet, None).await?;
        }
        let weak = Arc::downgrade(&app.0);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(8)).await;
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let Ok(_guard) = inner.settings.try_lock() else {
                    continue;
                };
                let old = inner.network.lock().clone();
                let busy = !inner.jobs.lock().is_empty();
                if let Some(old) = old
                    && old.needs_rebind(busy)
                    && let Ok(new) = Network::bind(inner.key.clone(), false).await
                {
                    inner.network.lock().replace(new.clone());
                    old.close().await;
                    new.run(App(inner.clone()));
                }
            }
        });
        Ok(app)
    }

    fn id(&self) -> String {
        self.0.key.public().to_string()
    }

    async fn configure(&self, name: &str, internet: bool, photo: Option<&str>) -> Result<()> {
        valid_name(name)?;
        let photo = photo.map(photo::decode).transpose()?;
        let _guard = self.0.settings.lock().await;
        let restart = self
            .0
            .network
            .lock()
            .as_ref()
            .is_none_or(|net| net.internet() != internet);
        let new = if restart {
            Some(Network::bind(self.0.key.clone(), internet).await?)
        } else {
            None
        };
        {
            let db = self.0.db.lock();
            let tx = db.0.unchecked_transaction()?;
            tx.execute(
                "UPDATE profile SET name=?,internet=? WHERE name!=? OR internet!=?",
                params![name, internet, name, internet],
            )?;
            if let Some(data) = photo {
                photo::save(&tx, &self.id(), &data)?;
            }
            tx.commit()?;
        }
        if let Some(new) = new {
            let old = self.0.network.lock().replace(new.clone());
            if let Some(old) = old {
                old.close().await;
            }
            new.run(self.clone());
        } else if let Some(net) = self.0.network.lock().as_ref() {
            net.refresh();
        }
        Ok(())
    }

    pub async fn shutdown(&self) {
        let _guard = self.0.settings.lock().await;
        let net = self.0.network.lock().take();
        for job in self.0.jobs.lock().values() {
            job.stop.cancel();
        }
        if let Some(net) = net {
            net.close().await;
        }
        for _ in 0..50 {
            if self.0.jobs.lock().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn invite(&self, code: &str) -> Result<String> {
        let (id, addr) = match code.trim().split_once('@') {
            None => (code.trim(), None),
            Some((id, s)) => {
                ensure!(
                    s.split(',').count() <= 6 && s.len() <= 185,
                    "Code Wi-Fi incorrect."
                );
                for part in s.split(',') {
                    let addr: SocketAddr = part.parse().context("Adresse Wi-Fi incorrecte.")?;
                    ensure!(
                        local_ip(addr.ip()) && addr.port() != 0,
                        "Le code Wi-Fi doit indiquer une adresse locale."
                    );
                }
                (id, Some(s.to_owned()))
            }
        };
        let id = id
            .parse::<EndpointId>()
            .map_err(|_| {
                anyhow::anyhow!("Code Filiroh non valide. Copiez le code complet de votre ami.")
            })?
            .to_string();
        ensure!(id != self.id(), "C’est votre propre code.");
        let db = self.0.db.lock();
        match db.kind(&id)?.as_deref() {
            Some("blocked") => bail!("Débloquez ce contact avant de l’inviter."),
            Some("incoming") => {
                db.0.execute(
                    "UPDATE contacts SET kind='friend',addr=coalesce(?,addr) WHERE id=?",
                    params![addr, id],
                )?;
            }
            Some(_) => {
                ensure!(addr.is_some(), "Ce contact est déjà dans votre liste.");
                db.0.execute("UPDATE contacts SET addr=? WHERE id=?", params![addr, id])?;
            }
            None => {
                db.0.execute(
                    "INSERT INTO contacts(id,name,kind,ts,addr) VALUES(?,?,'outgoing',?,?)",
                    params![id, format!("Contact {}", &id[..6]), now(), addr],
                )?;
            }
        }
        drop(db);
        self.refresh_peer(&id);
        Ok(id)
    }

    fn refresh_peer(&self, peer: &str) {
        if let Some(net) = self.0.network.lock().as_ref() {
            net.wake(peer);
        }
    }

    fn forget(&self, peer: &str, block: bool) -> Result<()> {
        let (tokens, withdraw) = {
            let mut db = self.0.db.lock();
            let withdraw =
                !block && matches!(db.kind(peer)?.as_deref(), Some("incoming" | "outgoing"));
            let tx = db.0.transaction()?;
            self.forget_in_rooms(&tx, peer)?;
            tx.execute("DELETE FROM photos WHERE peer=?", [peer])?;
            let tokens = tx.prepare("SELECT token FROM messages WHERE peer=? AND mine=0 AND filename IS NOT NULL AND status!='done'")?
                .query_map([peer], |r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            if block {
                tx.execute("UPDATE contacts SET kind='blocked' WHERE id=?", [peer])?;
                tx.execute("UPDATE messages SET pending=0,unread=0,status=CASE WHEN status IN
                    ('offered','preparing','transferring','paused','queued','failed') THEN 'cancelled' ELSE status END WHERE peer=?",[peer])?;
            } else {
                tx.execute("DELETE FROM contacts WHERE id=?", [peer])?;
            }
            tx.commit()?;
            (tokens, withdraw)
        };
        if let Some(net) = self.0.network.lock().as_ref() {
            net.disconnect(peer, withdraw);
        }
        self.stop_peer(peer, &tokens);
        Ok(())
    }

    pub async fn command(&self, v: Value) -> Result<Value> {
        let field = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
        let cmd = field("cmd");
        let peer = field("peer");
        let id = field("id");
        match cmd {
            "state" => return Ok(serde_json::to_value(self.screen(&v)?)?),
            "check_updates" => {
                if v["manual"] != true {
                    let (name, internet) = self.0.db.lock().profile()?;
                    ensure!(
                        !name.is_empty() && (internet || v["localOptIn"] == true),
                        "Recherche automatique désactivée en mode local."
                    );
                }
                return self.check_updates().await;
            }
            "download_update" => return self.download_update(field("tag")).await,
            "update_progress" | "cancel_update" => {
                return self
                    .0
                    .updates
                    .progress(field("tag"), cmd == "cancel_update");
            }
            #[cfg(target_os = "android")]
            "install_update" => return self.android_update(field("tag")),
            "open_release" => return Ok(Value::String(release_url(field("tag"))?)),
            cmd if cmd.starts_with("room_") => return self.room_command(cmd, &v),
            "group_save" => {
                return Ok(json!(
                    self.0.db.lock().save_group(serde_json::from_value(v)?)?
                ));
            }
            "group_delete" => self.0.db.lock().delete_group(field("group"))?,
            "group_send" => return Ok(json!(self.send_group(serde_json::from_value(v)?)?)),
            "profile" => {
                self.configure(
                    field("name").trim(),
                    v["internet"]
                        .as_bool()
                        .context("Choisissez le mode réseau.")?,
                    v.get("photo")
                        .map(|p| p.as_str().context("Photo incorrecte."))
                        .transpose()?,
                )
                .await?
            }
            "folder" => {
                let dir = self.download_folder(peer, field("room"))?;
                std::fs::create_dir_all(&dir)?;
                files::check_directory(&dir)?;
                return Ok(json!(dir));
            }
            "reset_folder" => self.set_download_folder(peer, field("room"), None)?,
            "reveal" => {
                let m = self.0.db.lock().message(peer, id)?;
                ensure!(
                    !m.mine && m.status == "done" && m.path()?.exists(),
                    "Cet élément a été déplacé ou supprimé."
                );
                return Ok(json!(m.path()?));
            }
            "invite" => return Ok(json!(self.invite(peer)?)),
            "accept" => {
                let count = self.0.db.lock().0.execute(
                    "UPDATE contacts SET kind='friend' WHERE id=? AND kind='incoming'",
                    [peer],
                )?;
                ensure!(count == 1, "Demande introuvable.");
                self.refresh_peer(peer);
            }
            "block" | "remove" => self.forget(peer, cmd == "block")?,
            "read" => {
                self.0.db.lock().0.execute(
                    "UPDATE messages SET unread=0 WHERE peer=? AND unread=1",
                    [peer],
                )?;
            }
            "send" => {
                let text = field("text").trim();
                valid_text(text)?;
                self.0
                    .db
                    .lock()
                    .insert(peer, &uid(), true, text, None, None)?;
            }
            "offer" => self.offer(peer, serde_json::from_value(v["paths"].clone())?)?,
            "download" | "cancel" | "decline" | "retry" => self.action(cmd, peer, id)?,
            _ => bail!("Action inconnue."),
        }
        Ok(Value::Null)
    }
}
