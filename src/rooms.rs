//! Les admissions restent gérées par le créateur. Les membres admis peuvent
//! échanger leurs publications sans attendre sa présence sur le réseau.
mod files;
mod mesh;
pub(crate) use mesh::Direct;
mod posts;
mod sync;
#[cfg(test)]
mod tests;

use crate::{
    App,
    db::{Db, Message},
    files::Meta,
    now, uid, valid_name, valid_text,
    wire::check_id,
};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) fn install(conn: &Connection) -> Result<()> {
    conn.execute_batch("
        CREATE TABLE IF NOT EXISTS rooms(
            id TEXT PRIMARY KEY, owner TEXT NOT NULL, name TEXT NOT NULL,
            kind TEXT NOT NULL, epoch TEXT NOT NULL, ts INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS room_members(
            room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            peer TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL,
            epoch TEXT NOT NULL, since INTEGER NOT NULL,
            PRIMARY KEY(room,peer)
        );
        CREATE TABLE IF NOT EXISTS room_posts(
            room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            id TEXT NOT NULL, token TEXT NOT NULL UNIQUE, mine INTEGER NOT NULL,
            author TEXT NOT NULL, name TEXT NOT NULL, seq INTEGER,
            ts INTEGER NOT NULL, text TEXT NOT NULL, filename TEXT, size INTEGER,
            hash TEXT, path TEXT, status TEXT NOT NULL, revoked INTEGER NOT NULL DEFAULT 0,
            error TEXT NOT NULL DEFAULT '', unread INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(room,id), UNIQUE(room,seq)
        );
        CREATE INDEX IF NOT EXISTS room_badges ON room_posts(room,unread);
        -- Les avis de départ survivent à la suppression de l'archive locale.
        CREATE TABLE IF NOT EXISTS room_queue(
            n INTEGER PRIMARY KEY AUTOINCREMENT, peer TEXT NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
            room TEXT NOT NULL, packet TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS room_outbox ON room_queue(peer,n);
        UPDATE room_posts SET status='failed',error='Préparation interrompue.' WHERE status='preparing';
        UPDATE room_posts SET status='paused',error='Téléchargement interrompu.' WHERE status='transferring';
    ")?;
    mesh::install(conn)
}

#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Envelope {
    room: String,
    epoch: String,
    event: Event,
}
#[derive(Serialize, Deserialize, Clone)]
enum Event {
    Roster {
        name: String,
        members: Vec<Member>,
        #[serde(default)]
        invitations: Vec<String>,
    },
    Join,
    Leave,
    End,
    Submit {
        id: String,
        text: String,
        file: Option<Meta>,
    },
    Publish(Post),
    Signed(Direct),
    Revoke {
        id: String,
    },
}
#[derive(Serialize, Deserialize, Clone)]
struct Member {
    id: String,
    name: String,
    kind: String,
    #[serde(default)]
    epoch: String,
    #[serde(default)]
    since: i64,
}
#[derive(Serialize, Deserialize, Clone)]
struct Post {
    id: String,
    author: String,
    name: String,
    seq: i64,
    ts: i64,
    text: String,
    file: Option<Meta>,
    revoked: bool,
}
struct Room {
    owner: String,
    name: String,
    kind: String,
    epoch: String,
}

fn check_name(s: &str) -> Result<()> {
    ensure!(
        !s.trim().is_empty()
            && s.chars().count() <= 48
            && !s
                .chars()
                .any(|c| c.is_control()
                    || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
        "Choisissez un nom de discussion de 1 à 48 caractères sur une ligne."
    );
    Ok(())
}
fn room_info(db: &Connection, room: &str) -> Result<Room> {
    db.query_row(
        "SELECT owner,name,kind,epoch FROM rooms WHERE id=?",
        [room],
        |r| {
            Ok(Room {
                owner: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                epoch: r.get(3)?,
            })
        },
    )
    .context("Discussion introuvable.")
}
fn members(db: &Connection, room: &str) -> Result<Vec<Member>> {
    Ok(db
        .prepare(
            "SELECT peer,name,kind,epoch,since FROM room_members WHERE room=?
        ORDER BY kind='owner' DESC,kind='joined' DESC,name COLLATE NOCASE,peer",
        )?
        .query_map([room], |r| {
            Ok(Member {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                epoch: r.get(3)?,
                since: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}
fn current_seq(db: &Connection, room: &str) -> Result<i64> {
    Ok(db.query_row(
        "SELECT coalesce(max(seq),0) FROM room_posts WHERE room=?",
        [room],
        |r| r.get(0),
    )?)
}
fn check_active(info: &Room) -> Result<()> {
    ensure!(
        matches!(info.kind.as_str(), "owner" | "joined"),
        "Vous ne participez pas à cette discussion."
    );
    Ok(())
}
impl Db {
    fn room_message(&self, room: &str, id: &str) -> Result<Message> {
        self.0
            .query_row(
                &format!(
                    "SELECT {},path FROM room_posts WHERE room=? AND id=?",
                    Message::FIELDS
                ),
                [room, id],
                Message::from_row,
            )
            .context("Message introuvable.")
    }
}
impl App {
    pub(super) fn room_command(&self, cmd: &str, v: &Value) -> Result<Value> {
        let room = v["room"].as_str().unwrap_or_default();
        let id = v["id"].as_str().unwrap_or_default();
        match cmd {
            "room_create" | "room_edit" => {
                let name = v["name"].as_str().unwrap_or_default().trim();
                check_name(name)?;
                let people: BTreeSet<String> = serde_json::from_value(v["members"].clone())?;
                ensure!(people.len() <= 63, "Choisissez 63 personnes au maximum.");
                let create = cmd == "room_create";
                ensure!(!create || !people.is_empty(), "Invitez au moins un ami.");
                let id = if create { uid() } else { room.to_owned() };
                self.room_edit(&id, name, people, create)?;
                return Ok(json!(id));
            }
            "room_accept" | "room_leave" | "room_delete" => self.room_membership(room, cmd)?,
            "room_read" => {
                self.0.db.lock().0.execute(
                    "UPDATE room_posts SET unread=0 WHERE room=? AND unread=1",
                    [room],
                )?;
            }
            "room_send" => self.room_send(room, v)?,
            "room_retry" => self.room_retry(room, id)?,
            "room_cancel" if self.0.db.lock().room_message(room, id)?.mine => {
                self.room_revoke(room, id)?
            }
            "room_download" | "room_decline" | "room_cancel" | "room_reveal" => {
                return self.room_file_action(cmd, room, id);
            }
            _ => bail!("Action de discussion inconnue."),
        }
        Ok(Value::Null)
    }

    fn room_edit(
        &self,
        room: &str,
        name: &str,
        people: BTreeSet<String>,
        create: bool,
    ) -> Result<()> {
        let db = self.0.db.lock();
        let tx = db.0.unchecked_transaction()?;
        let me = self.id();
        for p in &people {
            db.friend(p)?;
        }
        if create {
            tx.execute(
                "INSERT INTO rooms(id,owner,name,kind,epoch,ts) VALUES(?,?,?,'owner',?,?)",
                params![room, me, name, uid(), now()],
            )?;
            tx.execute(
                "INSERT INTO room_members VALUES(?,?,?,'owner','',0)",
                params![room, me, db.profile()?.0],
            )?;
        } else {
            ensure!(
                room_info(&tx, room)?.kind == "owner",
                "Seul le créateur peut modifier la discussion."
            );
            tx.execute("UPDATE rooms SET name=? WHERE id=?", [name, room])?;
            for m in members(&tx, room)? {
                if m.id != me && !people.contains(&m.id) {
                    self.detach_member(&tx, room, &m.id, true)?;
                }
            }
        }
        let since = current_seq(&tx, room)?;
        for p in people {
            tx.execute(
                "INSERT OR IGNORE INTO room_members(room,peer,name,kind,epoch,since)
                SELECT ?,id,name,'invited',?,? FROM contacts WHERE id=? AND kind='friend'",
                params![room, uid(), since, p],
            )?;
        }
        sync::roster(&tx, room)?;
        tx.commit()?;
        Ok(())
    }

    fn room_membership(&self, room: &str, cmd: &str) -> Result<()> {
        let db = self.0.db.lock();
        let tx = db.0.unchecked_transaction()?;
        let info = room_info(&tx, room)?;
        match cmd {
            "room_accept" => {
                ensure!(
                    info.kind == "invited",
                    "Cette invitation n’est plus disponible."
                );
                db.friend(&info.owner)?;
                tx.execute("UPDATE rooms SET kind='joined' WHERE id=?", [room])?;
                tx.execute(
                    "UPDATE room_members SET kind='joined' WHERE room=? AND peer=?",
                    [room, &self.id()],
                )?;
                sync::queue(&tx, &info.owner, room, &info.epoch, &Event::Join)?;
            }
            "room_delete" => {
                ensure!(
                    matches!(info.kind.as_str(), "left" | "closed"),
                    "Quittez d’abord la discussion."
                );
                let partials=tx.prepare("SELECT token FROM room_posts WHERE room=? AND mine=0 AND filename IS NOT NULL AND status!='done'")?
                    .query_map([room],|r|r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
                tx.execute("DELETE FROM rooms WHERE id=?", [room])?;
                tx.commit()?;
                self.stop_peer("", &partials);
                return Ok(());
            }
            _ => {
                ensure!(
                    matches!(info.kind.as_str(), "owner" | "joined" | "invited"),
                    "Discussion déjà fermée."
                );
                let owner = info.kind == "owner";
                self.archive_room(&tx, room, if owner { "closed" } else { "left" })?;
                if owner {
                    sync::broadcast(&tx, room, &Event::End, true)?;
                } else {
                    sync::queue(&tx, &info.owner, room, &info.epoch, &Event::Leave)?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
}
