//! Android 8 à 10. Les URL du sélecteur ne sont pas des chemins natifs.
//! Enregistrer chaque nouvelle réception dans la même transaction que sa fin.
use crate::db::Db;
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

pub(super) fn install(db: &Db) -> Result<()> {
    db.0.execute_batch(
        "CREATE TABLE IF NOT EXISTS android_saves (
            token TEXT PRIMARY KEY, source TEXT NOT NULL, saved_as TEXT
         );
         CREATE INDEX IF NOT EXISTS pending_saves ON android_saves(saved_as)
            WHERE saved_as IS NULL;",
    )?;
    for table in ["messages", "room_posts"] {
        db.0.execute_batch(&format!(
            "CREATE TEMP TRIGGER IF NOT EXISTS save_{table} AFTER UPDATE OF status ON {table}
             WHEN OLD.status='transferring' AND NEW.status='done' AND NEW.mine=0
                  AND NEW.filename IS NOT NULL AND NEW.path IS NOT NULL BEGIN
                INSERT OR IGNORE INTO android_saves(token,source) VALUES (NEW.token,NEW.path);
             END;
             CREATE TEMP TRIGGER IF NOT EXISTS forget_save_{table} AFTER DELETE ON {table} BEGIN
                DELETE FROM android_saves WHERE token=OLD.token;
             END;"
        ))?;
    }
    Ok(())
}

pub(super) fn next(db: &Db, previous: &str, name: &str) -> Result<Option<(String, String)>> {
    if !previous.is_empty() {
        db.0.execute(
            "UPDATE android_saves SET saved_as=? WHERE token=? AND saved_as IS NULL",
            params![name, previous],
        )?;
    }
    Ok(db
        .0
        .query_row(
            "SELECT token,source FROM android_saves WHERE saved_as IS NULL ORDER BY rowid LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

#[cfg(target_os = "android")]
pub(super) fn annotate(db: &Db, messages: &mut [crate::db::Message]) -> Result<()> {
    if crate::archives::downloads().is_some() || !crate::android::legacy_enabled() {
        return Ok(());
    }
    let mut saved =
        db.0.prepare_cached("SELECT saved_as FROM android_saves WHERE token=?")?;
    for m in messages
        .iter_mut()
        .filter(|m| !m.mine && m.status == "done" && m.file.is_some())
    {
        match saved
            .query_row([&m.token], |r| r.get::<_, Option<String>>(0))
            .optional()?
        {
            None => (),
            Some(None) => m.status = "saving".into(),
            Some(Some(name)) if name.is_empty() => {
                m.error = "Enregistrement automatique impossible. L’original reste dans Filiroh. Vérifiez l’espace disponible et utilisez Enregistrer.".into();
            }
            Some(Some(name)) => m.saved_as = Some(name),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_verified_incoming_items_are_queued_across_restarts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let open = || -> Result<Db> {
            let db = Db(rusqlite::Connection::open(dir.path().join("test.db"))?);
            for table in ["messages", "room_posts"] {
                db.0.execute_batch(&format!(
                    "CREATE TABLE IF NOT EXISTS {table}(token TEXT, status TEXT, mine INTEGER, filename TEXT, path TEXT);"
                ))?;
            }
            install(&db)?;
            Ok(db)
        };
        let db = open()?;
        db.0.execute_batch(
            "INSERT INTO messages VALUES ('old','done',0,'a','a'), ('send','transferring',1,'b','b'),
                 ('file','transferring',0,'c','c'), ('partial','transferring',0,'d','d');
             UPDATE messages SET status='done' WHERE token!='partial';
             UPDATE messages SET status='paused' WHERE token='partial';
             INSERT INTO room_posts VALUES ('tree','transferring',0,'e','e');
             UPDATE room_posts SET status='done';"
        )?;
        assert_eq!(next(&db, "", "")?, Some(("file".into(), "c".into())));
        drop(db);
        let db = open()?;
        assert_eq!(next(&db, "", "")?, Some(("file".into(), "c".into())));
        assert_eq!(
            next(&db, "file", "c (1)")?,
            Some(("tree".into(), "e".into()))
        );
        assert_eq!(next(&db, "tree", "")?, None);
        assert_eq!(
            db.0.query_row(
                "SELECT saved_as FROM android_saves WHERE token='file'",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "c (1)"
        );
        db.0.execute_batch("DELETE FROM room_posts; DELETE FROM messages;")?;
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM android_saves", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
}
