//! Les réglages choisissent la racine. Chaque expéditeur y a son propre dossier.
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
        CREATE TABLE IF NOT EXISTS sender_folders(
            root TEXT NOT NULL, sender TEXT NOT NULL, folder TEXT NOT NULL, folded TEXT NOT NULL,
            PRIMARY KEY(root,sender), UNIQUE(root,folded)
        );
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

// Un pseudo peut contenir des caractères interdits dans un nom de dossier.
// Conserver les accents, mais jamais un chemin, un nom de périphérique ou
// un répertoire caché. La longueur des pseudos Filiroh est limitée à 32.
fn folder_name(display: &str) -> String {
    let cleaned: String = display
        .chars()
        .take(32)
        .map(|c| if files::unsafe_name_char(c) { '_' } else { c })
        .collect();
    let name = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if name.is_empty() {
        "Contact".into()
    } else if files::check_name(name).is_err() {
        format!("_{name}")
    } else {
        name.to_owned()
    }
}

impl Db {
    fn sender(&self, peer: &str, room: &str, token: &str) -> Result<(String, String)> {
        if room.is_empty() {
            return Ok(self
                .0
                .prepare_cached("SELECT id,name FROM contacts WHERE id=?")?
                .query_row([peer], |r| Ok((r.get(0)?, r.get(1)?)))?);
        }
        // Le prochain saut réseau peut être le créateur de la discussion.
        // Le véritable auteur peut aussi ne pas figurer dans nos contacts.
        Ok(self
            .0
            .prepare_cached(
                "SELECT p.author,COALESCE(NULLIF(c.name,''),NULLIF(m.name,''),p.name)
             FROM room_posts p
             LEFT JOIN contacts c ON c.id=p.author AND c.kind='friend'
             LEFT JOIN room_members m ON m.room=p.room AND m.peer=p.author
             WHERE p.room=? AND p.token=? AND p.mine=0",
            )?
            .query_row([room, token], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    fn sender_folder(
        &self,
        root: &Path,
        key: &str,
        sender: &str,
        display: &str,
    ) -> Result<PathBuf> {
        #[cfg(target_os = "android")]
        let _parents = archives::guard_parents(root)?;
        if !root.try_exists()? {
            std::fs::create_dir_all(root)
                .context("Impossible de créer le dossier de réception.")?;
        }
        let _root = archives::open_checked(root, archives::Kind::Ancestor)?;

        // Réutiliser la réservation même après un changement de pseudo ou un
        // retrait du contact. Le profil portable peut changer d'emplacement.
        let previous = self
            .0
            .prepare_cached("SELECT folder FROM sender_folders WHERE root=? AND sender=?")?
            .query_row([key, sender], |r| r.get::<_, String>(0))
            .optional()?;
        if let Some(name) = previous {
            files::check_name(&name)?;
            return Ok(root.join(name));
        }

        // La première attribution est exclusive, même si un ancien dossier
        // reçu ou créé à la main porte déjà ce nom. Le verrou de la base
        // sérialise les attributions simultanées d'un même profil.
        let base = folder_name(display);
        let mut reserved = self.0.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM sender_folders WHERE root=? AND folded=?)",
        )?;
        for i in 1..=10_000 {
            let name = if i == 1 {
                base.clone()
            } else {
                format!("{base} ({i})")
            };
            files::check_name(&name)?;
            let folded = name.to_lowercase();
            if reserved.query_row([key, &folded], |r| r.get::<_, bool>(0))? {
                continue;
            }
            let path = root.join(&name);
            match std::fs::create_dir(&path) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e).context("Impossible de créer le sous-dossier du contact."),
            }
            self.0.execute(
                "INSERT INTO sender_folders(root,sender,folder,folded) VALUES(?,?,?,?)",
                params![key, sender, name, folded],
            )?;
            return Ok(path);
        }
        bail!("Aucun nom de dossier disponible pour ce contact.")
    }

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
        let root = db.destination(peer, room, &default.path)?.path;
        let (sender, display) = db.sender(peer, room, token)?;
        let key = if root == self.0.downloads {
            String::new()
        } else {
            root.to_str()
                .context("Chemin incompatible.")?
                .to_lowercase()
        };
        db.sender_folder(&root, &key, &sender, &display)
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

    #[test]
    fn sender_names_are_portable_single_components() -> Result<()> {
        assert_eq!(folder_name("  Éloïse Martin  "), "Éloïse Martin");
        assert_eq!(folder_name(".."), "Contact");
        assert_eq!(folder_name("NUL.txt"), "_NUL.txt");
        assert_eq!(folder_name("Anne/Claire"), "Anne_Claire");
        for raw in [
            "..\\..\\Windows",
            "/tmp",
            "C:\\Users",
            "COM¹",
            "a\u{202e}b",
            ".filiroh-ab.part",
            "Léo. ",
        ] {
            let folder = folder_name(raw);
            files::check_name(&folder)?;
            assert!(!folder.starts_with('.'));
            assert_eq!(Path::new(&folder).components().count(), 1);
        }
        Ok(())
    }

    #[tokio::test]
    async fn reservations_survive_restart_name_changes_and_old_receipts() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path().join("Filiroh");
        fs::create_dir_all(root.join("Léa"))?;
        fs::write(root.join("Léa/ancien.txt"), "ancien")?;
        fs::write(root.join("Léa (2)"), "fichier")?;
        let open = || App::open(home.path().to_owned(), root.clone());
        let app = open().await?;
        {
            let db = app.0.db.lock();
            db.0.execute_batch(
                "
                INSERT INTO contacts(id,name,kind,ts) VALUES
                ('a','Léa','friend',0),('b','Léa','friend',0),('c','LÉA','friend',0);
                INSERT INTO rooms VALUES ('r','me','Travail','owner','epoch',0);
                INSERT INTO room_posts(room,id,token,mine,author,name,ts,text,status)
                  VALUES('r','1','group',0,'a','Ancien pseudo',0,'','offered'),
                        ('r','2','guest',0,'d','Lou/Max',0,'','offered');",
            )?;
            let first = app.target_for(&db, "a", "", "private")?;
            assert_eq!(first, root.join("Léa (3)"));
            assert_eq!(app.target_for(&db, "", "r", "group")?, first);
            assert_eq!(app.target_for(&db, "", "r", "guest")?, root.join("Lou_Max"));
            assert_eq!(app.target_for(&db, "b", "", "b1")?, root.join("Léa (4)"));
            fs::remove_dir(&first)?;
            db.0.execute("UPDATE contacts SET name='Autre pseudo' WHERE id='a'", [])?;
            assert_eq!(app.target_for(&db, "c", "", "c1")?, root.join("LÉA (5)"));
        }
        app.shutdown().await;
        drop(app);
        let app = open().await?;
        assert_eq!(
            app.target_for(&app.0.db.lock(), "a", "", "new")?,
            root.join("Léa (3)")
        );
        assert_eq!(fs::read_to_string(root.join("Léa/ancien.txt"))?, "ancien");
        assert_eq!(fs::read_to_string(root.join("Léa (2)"))?, "fichier");
        let custom = home.path().join("Bureau");
        fs::create_dir(&custom)?;
        app.set_download_folder("b", "", Some(custom.clone()))?;
        assert_eq!(
            app.target_for(&app.0.db.lock(), "b", "", "b2")?,
            custom.join("Léa")
        );
        app.set_download_folder("b", "", None)?;
        assert_eq!(
            app.target_for(&app.0.db.lock(), "b", "", "b3")?,
            root.join("Léa (4)")
        );
        app.shutdown().await;
        Ok(())
    }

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
