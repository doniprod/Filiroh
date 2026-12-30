use crate::{files::Meta, now, uid};
use anyhow::{Context, Result, ensure};
use iroh::SecretKey;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub(super) fn dpapi(input: &mut [u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let src = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into()?,
        pbData: input.as_mut_ptr(),
    };
    let mut dst = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates the result with LocalAlloc. The input stays valid for both calls.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &src,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        } else {
            CryptUnprotectData(
                &src,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let bytes = std::slice::from_raw_parts_mut(dst.pbData, dst.cbData as usize);
        let result = bytes.to_vec();
        bytes.fill(0);
        LocalFree(dst.pbData.cast());
        Ok(result)
    }
}

pub fn open(
    dir: &Path,
    mut protect: impl FnMut(&mut [u8], bool) -> Result<Vec<u8>>,
) -> Result<(Db, SecretKey)> {
    std::fs::create_dir_all(dir)?;
    let conn = Connection::open(dir.join("filiroh.sqlite3"))?;
    conn.set_prepared_statement_cache_capacity(48);
    conn.execute_batch("
        PRAGMA journal_mode = WAL;
        PRAGMA foreign_keys = ON;
        PRAGMA secure_delete = ON;
        CREATE TABLE IF NOT EXISTS profile (
            id INTEGER PRIMARY KEY CHECK(id=1), secret BLOB NOT NULL,
            name TEXT NOT NULL DEFAULT '', internet INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS photos (
            peer TEXT PRIMARY KEY, hash TEXT NOT NULL, jpeg BLOB NOT NULL
        );
        CREATE INDEX IF NOT EXISTS photo_hash ON photos(hash);
        CREATE TABLE IF NOT EXISTS contacts (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL, ts INTEGER NOT NULL,
            addr TEXT, invited INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS messages (
            peer TEXT NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
            id TEXT NOT NULL, token TEXT NOT NULL UNIQUE, mine INTEGER NOT NULL,
            ts INTEGER NOT NULL, text TEXT NOT NULL DEFAULT '', filename TEXT,
            size INTEGER, hash TEXT, path TEXT, status TEXT NOT NULL,
            error TEXT NOT NULL DEFAULT '', unread INTEGER NOT NULL DEFAULT 0,
            pending INTEGER NOT NULL DEFAULT 0, UNIQUE(peer,id)
        );
        CREATE INDEX IF NOT EXISTS conversation ON messages(peer);
        CREATE INDEX IF NOT EXISTS unread ON messages(peer,unread);
        CREATE INDEX IF NOT EXISTS pending ON messages(peer,pending);
        UPDATE messages SET status='failed',error='Préparation interrompue.' WHERE status='preparing';
        UPDATE messages SET status='paused',error='Téléchargement interrompu.' WHERE status='transferring' AND mine=0;
    ")?;
    crate::groups::install(&conn)?;
    crate::rooms::install(&conn)?;
    let encoded = conn
        .query_row("SELECT secret FROM profile", [], |r| r.get::<_, Vec<u8>>(0))
        .optional()?;
    let key = if let Some(mut blob) = encoded {
        let mut plain = protect(&mut blob, false)
            .context("Impossible de déverrouiller cette identité sur cet appareil.")?;
        let key = SecretKey::from_bytes(
            plain
                .as_slice()
                .try_into()
                .context("Identité endommagée.")?,
        );
        plain.fill(0);
        key
    } else {
        let key = SecretKey::generate();
        let mut secret = key.to_bytes();
        let blob = protect(&mut secret, true);
        secret.fill(0);
        let blob = blob?;
        conn.execute("INSERT INTO profile(id,secret) VALUES(1,?)", [blob])?;
        key
    };
    Ok((Db(conn), key))
}

pub struct Db(pub Connection);

#[derive(Debug, Serialize)]
pub struct Contact {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub ts: i64,
    pub preview: String,
    pub unread: i64,
    pub route: &'static str,
}

#[derive(Debug, Serialize, Hash)]
pub struct Message {
    pub id: String,
    pub mine: bool,
    pub ts: i64,
    pub text: String,
    pub file: Option<Meta>,
    pub status: String,
    #[cfg(target_os = "android")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_as: Option<String>,
    pub error: String,
    pub progress: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_per_second: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relay_bytes_per_second: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streams: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip)]
    pub path: Option<PathBuf>,
    #[serde(skip)]
    pub token: String,
}

impl Message {
    // Sur Android, n'afficher que le chemin relatif dans Téléchargements/Filiroh.
    // Les anciennes réceptions publiques sont directement à la racine.
    #[cfg(target_os = "android")]
    pub(crate) const HISTORY_PATH: &'static str =
        "CASE WHEN mine=0 AND status='done' THEN path END";
    #[cfg(not(target_os = "android"))]
    pub(crate) const HISTORY_PATH: &'static str = "NULL";
    pub(crate) const FIELDS: &'static str = "id,mine,ts,text,filename,size,hash,status,error,token";
    pub fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        let file = match r.get::<_, Option<String>>(4)? {
            None => None,
            Some(name) => Some(Meta {
                name,
                size: r.get::<_, i64>(5)? as u64,
                hash: r.get(6)?,
            }),
        };
        let path = r.get::<_, Option<String>>(10)?.map(PathBuf::from);
        Ok(Self {
            id: r.get(0)?,
            mine: r.get(1)?,
            ts: r.get(2)?,
            text: r.get(3)?,
            file,
            status: r.get(7)?,
            error: r.get(8)?,
            progress: 0,
            bytes_per_second: None,
            relay_bytes_per_second: None,
            streams: None,
            author: None,
            name: None,
            #[cfg(target_os = "android")]
            saved_as: path.as_deref().and_then(|path| {
                let relative = path.strip_prefix(crate::archives::downloads()?).ok()?;
                let count = relative.components().count();
                if !(1..=2).contains(&count)
                    || !relative
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
                {
                    return None;
                }
                Some(relative.to_str()?.to_owned())
            }),
            path,
            token: r.get(9)?,
        })
    }

    pub fn path(&self) -> Result<&Path> {
        self.path
            .as_deref()
            .context("Ce fichier n’est pas disponible sur cet appareil.")
    }
}

impl Db {
    pub fn profile(&self) -> Result<(String, bool)> {
        Ok(self
            .0
            .prepare_cached("SELECT name,internet FROM profile")?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    pub fn kind(&self, peer: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .prepare_cached("SELECT kind FROM contacts WHERE id=?")?
            .query_row([peer], |r| r.get(0))
            .optional()?)
    }

    pub fn friend(&self, peer: &str) -> Result<()> {
        ensure!(
            self.kind(peer)?.as_deref() == Some("friend"),
            "Il faut d’abord accepter l’invitation."
        );
        Ok(())
    }

    pub fn contacts(&self) -> Result<Vec<Contact>> {
        let mut stmt = self.0.prepare_cached(
            "
            SELECT c.id,c.name,c.kind,COALESCE(m.ts,c.ts) AS recent,
                   COALESCE(m.filename,substr(m.text,1,160),''),
                   (SELECT count(*) FROM messages WHERE peer=c.id AND unread=1)
            FROM contacts c LEFT JOIN messages m
                ON m.rowid=(SELECT max(rowid) FROM messages WHERE peer=c.id)
            ORDER BY recent DESC, c.id",
        )?;
        Ok(stmt
            .query_map([], |r| {
                Ok(Contact {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    ts: r.get(3)?,
                    preview: r.get(4)?,
                    unread: r.get(5)?,
                    route: "offline",
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn messages(&self, peer: &str, limit: usize) -> Result<Vec<Message>> {
        if peer.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.0.prepare_cached(&format!(
            "SELECT {},{} FROM messages WHERE peer=? ORDER BY rowid DESC LIMIT ?",
            Message::FIELDS,
            Message::HISTORY_PATH
        ))?;
        Ok(stmt
            .query_map(params![peer, limit as i64], Message::from_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn message(&self, peer: &str, id: &str) -> Result<Message> {
        self.0
            .query_row(
                &format!(
                    "SELECT {},path FROM messages WHERE peer=? AND id=?",
                    Message::FIELDS
                ),
                [peer, id],
                Message::from_row,
            )
            .context("Message introuvable.")
    }

    pub fn pending(&self, peer: &str) -> Result<Option<Message>> {
        Ok(self
            .0
            .prepare_cached(&format!(
                "SELECT {},path FROM messages WHERE peer=? AND pending=1 ORDER BY rowid LIMIT 1",
                Message::FIELDS
            ))?
            .query_row([peer], Message::from_row)
            .optional()?)
    }

    pub fn insert(
        &self,
        peer: &str,
        id: &str,
        mine: bool,
        text: &str,
        file: Option<&Meta>,
        path: Option<&Path>,
    ) -> Result<String> {
        self.friend(peer)?;
        let token = uid();
        let status = match (mine, file.is_some()) {
            (true, true) => "preparing",
            (true, false) => "queued",
            (false, true) => "offered",
            (false, false) => "received",
        };
        self.0.execute("INSERT INTO messages(peer,id,token,mine,ts,text,filename,size,hash,path,status,unread,pending)
                         VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",params![
            peer,id,token,mine,now(),text,file.map(|f| &f.name),file.map(|f| f.size as i64),
            file.map(|f| &f.hash),path.and_then(Path::to_str),status,!mine,status=="queued"])?;
        Ok(token)
    }

    // Only the authenticated peer and its own message ID are considered.
    // Replayed deliveries are acknowledged without creating another unread message.
    pub fn deliver(&self, peer: &str, id: &str, text: &str, file: Option<&Meta>) -> Result<()> {
        self.friend(peer)?;
        if let Some(m) = self
            .0
            .query_row(
                &format!(
                    "SELECT {},path FROM messages WHERE peer=? AND id=?",
                    Message::FIELDS
                ),
                [peer, id],
                Message::from_row,
            )
            .optional()?
        {
            ensure!(
                !m.mine
                    && m.text == text
                    && match (m.file.as_ref(), file) {
                        (Some(a), Some(b)) =>
                            a.hash == b.hash && a.name == b.name && a.size == b.size,
                        (None, None) => true,
                        _ => false,
                    },
                "Identifiant déjà utilisé."
            );
        } else {
            self.insert(peer, id, false, text, file, None)?;
        }
        Ok(())
    }
}
