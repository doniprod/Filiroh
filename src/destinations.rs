//! Dossiers locaux. Les chemins sont choisis dans le dialogue Windows.
//! Un transfert conserve son répertoire jusqu'à sa publication ou son abandon.
use super::*;
use rusqlite::OptionalExtension;
use std::path::Path;

#[derive(serde::Serialize)]
pub(crate) struct Destination {
    pub path: PathBuf,
    pub custom: bool,
}

pub(super) fn install(db: &Db, standard: &Path) -> Result<HashMap<String, PathBuf>> {
    db.0.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS destinations(scope TEXT PRIMARY KEY, path TEXT NOT NULL);
        CREATE TRIGGER IF NOT EXISTS forget_peer_folder AFTER DELETE ON contacts BEGIN
          DELETE FROM destinations WHERE scope='peer:'||OLD.id;
        END;
        CREATE TRIGGER IF NOT EXISTS forget_room_folder AFTER DELETE ON rooms BEGIN
          DELETE FROM destinations WHERE scope='room:'||OLD.id;
        END;
    ",
    )?;
    // Au démarrage, les transferts interrompus ont déjà été passés en pause.
    // Les versions antérieures laissaient path à NULL jusqu'à la fin du transfert.
    let mut stmt = db.0.prepare(
        "SELECT token,path FROM messages WHERE mine=0 AND status='paused'
         UNION ALL SELECT token,path FROM room_posts WHERE mine=0 AND status='paused'",
    )?;
    Ok(stmt
        .query_map([], |r| {
            let path = r
                .get::<_, Option<String>>(1)?
                .map(PathBuf::from)
                .unwrap_or_else(|| standard.into());
            Ok((r.get(0)?, path))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

fn scope(peer: &str, room: &str) -> Result<String> {
    ensure!(peer.is_empty() || room.is_empty(), "Destination ambiguë.");
    Ok(if !room.is_empty() {
        format!("room:{room}")
    } else if !peer.is_empty() {
        format!("peer:{peer}")
    } else {
        String::from("default")
    })
}

impl Db {
    fn validate_destination(&self, peer: &str, room: &str) -> Result<()> {
        if !peer.is_empty() {
            self.friend(peer)?;
        }
        if !room.is_empty() {
            ensure!(
                self.0.query_row(
                    "SELECT EXISTS(SELECT 1 FROM rooms WHERE id=? AND kind IN ('owner','joined'))",
                    [room],
                    |r| r.get::<_, bool>(0)
                )?,
                "Cette discussion n’est plus disponible."
            );
        }
        Ok(())
    }

    pub(crate) fn destination(
        &self,
        peer: &str,
        room: &str,
        fallback: &Path,
    ) -> Result<Destination> {
        let selected = self
            .0
            .prepare_cached("SELECT path FROM destinations WHERE scope=?")?
            .query_row([scope(peer, room)?], |r| r.get::<_, String>(0))
            .optional()?;
        Ok(Destination {
            custom: selected.is_some(),
            path: selected.map_or_else(|| fallback.to_owned(), PathBuf::from),
        })
    }
}

impl App {
    pub fn download_folder(&self, peer: &str, room: &str) -> Result<PathBuf> {
        let db = self.0.db.lock();
        db.validate_destination(peer, room)?;
        let default = db.destination("", "", &self.0.downloads)?;
        Ok(db.destination(peer, room, &default.path)?.path)
    }

    /// Seul le sélecteur natif fournit un nouveau chemin. Un chemin provenant
    /// de la page HTML ou d'un autre membre ne peut pas définir le répertoire.
    pub fn set_download_folder(&self, peer: &str, room: &str, path: Option<PathBuf>) -> Result<()> {
        let key = scope(peer, room)?;
        if let Some(dir) = path.as_ref() {
            ensure!(dir.is_absolute(), "Choisissez un dossier local.");
            files::check_directory(dir).context("Dossier de réception inaccessible.")?;
            tempfile::Builder::new()
                .prefix(".filiroh-test-")
                .tempfile_in(dir)
                .context("Impossible d’écrire dans ce dossier. Choisissez un autre emplacement.")?
                .close()?;
        }
        let db = self.0.db.lock();
        db.validate_destination(peer, room)?;
        if let Some(dir) = path {
            db.0.execute(
                "INSERT INTO destinations(scope,path) VALUES(?,?)
              ON CONFLICT(scope) DO UPDATE SET path=excluded.path",
                params![key, dir.to_str().context("Chemin incompatible.")?],
            )?;
        } else {
            db.0.execute("DELETE FROM destinations WHERE scope=?", [key])?;
        }
        Ok(())
    }

    pub(crate) fn target_for(
        &self,
        db: &Db,
        peer: &str,
        room: &str,
        token: &str,
    ) -> Result<PathBuf> {
        if let Some(path) = self.0.partials.lock().get(token).cloned() {
            return Ok(path);
        }
        let default = db.destination("", "", &self.0.downloads)?;
        Ok(db.destination(peer, room, &default.path)?.path)
    }

    pub(crate) fn partial_progress(&self, token: &str) -> u64 {
        let dir = self.0.partials.lock().get(token).cloned();
        files::partial_size(dir.as_deref().unwrap_or(&self.0.downloads), token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn local_folders_persist_and_paused_transfers_keep_their_original_path() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let standard = root.join("Reçus");
        let global = root.join("Téléchargements");
        let folder = root.join("Amis");
        let office = root.join("Bureau");
        for dir in [&global, &folder, &office] {
            fs::create_dir(dir)?;
        }
        let app = App::open(root.to_owned(), standard.clone()).await?;
        app.0.db.lock().0.execute_batch("
            INSERT INTO contacts(id,name,kind,ts) VALUES ('alice','Alice','friend',0),('bob','Bob','friend',0);
            INSERT INTO rooms VALUES ('salon','moi','Travail','owner','epoch',0);
        ")?;
        assert!(
            app.set_download_folder("unknown", "", Some(folder.clone()))
                .is_err()
        );
        assert!(
            app.set_download_folder("alice", "salon", Some(folder.clone()))
                .is_err()
        );
        assert!(
            app.set_download_folder("alice", "", Some(root.join("absent")))
                .is_err()
        );
        assert!(
            app.command(json!({"cmd":"choose_folder","path":folder}))
                .await
                .is_err()
        );
        assert_eq!(app.download_folder("alice", "")?, standard);
        app.set_download_folder("", "", Some(global.clone()))?;
        app.set_download_folder("alice", "", Some(folder.clone()))?;
        app.set_download_folder("", "salon", Some(office.clone()))?;
        assert_eq!(app.download_folder("bob", "")?, global);
        assert_eq!(app.download_folder("alice", "")?, folder);
        assert_eq!(app.download_folder("", "salon")?, office);
        let token = uid();
        fs::write(folder.join(format!(".filiroh-{token}.part")), b"abc")?;
        app.0.db.lock().0.execute(
            "INSERT INTO messages(peer,id,token,mine,ts,filename,size,hash,path,status)
             VALUES('alice','1',?,0,1,'essai.bin',50,'abc',?,'transferring')",
            params![token, folder.to_str()],
        )?;
        app.shutdown().await;
        drop(app);
        let app = App::open(root.to_owned(), standard.clone()).await?;
        assert_eq!(
            app.view("", 100, "", "salon")?["destination"]["path"],
            json!(office)
        );
        let req = json!({"cmd":"state","peer":"alice","since":""});
        let view = app.command(req.clone()).await?;
        assert_eq!(view["messages"][0]["progress"], 3);
        assert_eq!(view["destination"]["path"], json!(folder));
        app.command(json!({"cmd":"reset_folder","peer":"alice"}))
            .await?;
        let next = app
            .command(json!({"cmd":"state","peer":"alice","since":view["revision"]}))
            .await?;
        assert_eq!(next["destination"]["path"], json!(global));
        assert_eq!(next["destination"]["custom"], false);
        assert_eq!(
            app.target_for(&app.0.db.lock(), "alice", "", &token)?,
            folder
        );
        app.set_download_folder("", "", None)?;
        assert_eq!(app.download_folder("alice", "")?, standard);
        assert_eq!(app.download_folder("", "salon")?, office);
        app.command(json!({"cmd":"decline","peer":"alice","id":"1"}))
            .await?;
        tokio::time::timeout(Duration::from_secs(3), async {
            while files::partial_size(&folder, &token) > 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        Ok(())
    }
}
