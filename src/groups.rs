//! Groupes de diffusion privés. Le protocole Iroh ne transporte que les
//! envois individuels. L'arborescence et le suivi restent dans ce profil.
use crate::{App, db::Db, files::Meta, uid, valid_text};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf};

pub(crate) fn install(conn: &Connection) -> Result<()> {
    // Migration additive : les profils 0.1 et leurs messages sont conservés.
    conn.execute_batch("
        CREATE TABLE IF NOT EXISTS contact_groups(
            id TEXT PRIMARY KEY, parent TEXT REFERENCES contact_groups(id) ON DELETE CASCADE,
            name TEXT NOT NULL, folded TEXT NOT NULL, CHECK (parent IS NULL OR parent != id)
        );
        CREATE UNIQUE INDEX IF NOT EXISTS sibling_name ON contact_groups(coalesce(parent,''),folded);
        CREATE INDEX IF NOT EXISTS subgroups ON contact_groups(parent);
        CREATE TABLE IF NOT EXISTS group_members(
            group_id TEXT NOT NULL REFERENCES contact_groups(id) ON DELETE CASCADE,
            peer TEXT NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
            PRIMARY KEY(group_id,peer)
        );
        CREATE INDEX IF NOT EXISTS memberships ON group_members(peer);
        CREATE TRIGGER IF NOT EXISTS leave_groups AFTER UPDATE OF kind ON contacts
        WHEN NEW.kind!='friend' BEGIN
            DELETE FROM group_members WHERE peer=NEW.id;
        END;
        CREATE TABLE IF NOT EXISTS group_deliveries(
            token TEXT PRIMARY KEY REFERENCES messages(token) ON DELETE CASCADE,
            group_id TEXT NOT NULL REFERENCES contact_groups(id) ON DELETE CASCADE,
            batch TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS group_history ON group_deliveries(group_id,batch);
    ")?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Group {
    #[serde(default, alias = "group")]
    id: String,
    name: String,
    parent: Option<String>,
    members: BTreeSet<String>,
}

#[derive(Deserialize)]
pub(crate) struct SendGroup {
    group: String,
    recursive: bool,
    recipients: BTreeSet<String>,
    text: Option<String>,
    paths: Option<Vec<PathBuf>>,
}

#[derive(Serialize)]
pub(crate) struct Broadcast {
    id: String,
    ts: i64,
    text: String,
    file: Option<Meta>,
    deliveries: Vec<Delivery>,
}

#[derive(Serialize)]
struct Delivery {
    peer: String,
    id: String,
    status: String,
    progress: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes_per_second: Option<u64>,
    error: String,
}

impl Db {
    fn require_group(&self, id: &str) -> Result<()> {
        let exists: bool = self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM contact_groups WHERE id=?)",
            [id],
            |r| r.get(0),
        )?;
        ensure!(exists, "Ce groupe n’existe plus.");
        Ok(())
    }

    pub(crate) fn groups(&self) -> Result<Vec<Group>> {
        let mut stmt = self.0.prepare_cached(
            "SELECT g.id,g.name,g.parent,m.peer FROM contact_groups g
             LEFT JOIN group_members m ON m.group_id=g.id
             ORDER BY g.folded,g.id,m.peer",
        )?;
        let mut result: Vec<Group> = Vec::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            if result.last().is_none_or(|g| g.id != id) {
                result.push(Group {
                    id,
                    name: row.get(1)?,
                    parent: row.get(2)?,
                    members: BTreeSet::new(),
                });
            }
            if let Some(peer) = row.get::<_, Option<String>>(3)? {
                result.last_mut().unwrap().members.insert(peer);
            }
        }
        Ok(result)
    }

    pub(crate) fn save_group(&mut self, group: Group) -> Result<String> {
        let name = group.name.trim();
        ensure!(
            !name.is_empty()
                && name.chars().count() <= 48
                && !name.chars().any(|c| c.is_control()
                    || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
            "Choisissez un nom de groupe de 1 à 48 caractères sur une seule ligne."
        );
        let id = if group.id.is_empty() {
            uid()
        } else {
            self.require_group(&group.id)?;
            group.id
        };
        let parent = group.parent.filter(|p| !p.is_empty());
        if let Some(p) = &parent {
            self.require_group(p)?;
            let cycle: bool = self.0.query_row(
                "WITH RECURSIVE ancestors(id,parent) AS (
                    SELECT id,parent FROM contact_groups WHERE id=?1
                    UNION SELECT g.id,g.parent FROM contact_groups g JOIN ancestors a ON g.id=a.parent
                 ) SELECT EXISTS(SELECT 1 FROM ancestors WHERE id=?2)",
                [p, &id],
                |r| r.get(0),
            )?;
            ensure!(
                !cycle,
                "Impossible de placer un groupe dans lui-même ou dans un de ses sous-groupes."
            );
        }
        let folded = name.to_lowercase();
        let duplicate: bool = self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM contact_groups WHERE parent IS ? AND folded=? AND id!=?)",
            params![parent, folded, id],
            |r| r.get(0),
        )?;
        ensure!(!duplicate, "Un groupe porte déjà ce nom à cet emplacement.");
        for peer in &group.members {
            self.friend(peer)
                .context("Seuls les amis acceptés peuvent rejoindre un groupe.")?;
        }
        let tx = self.0.transaction()?;
        tx.execute(
            "INSERT INTO contact_groups(id,name,folded,parent) VALUES(?,?,?,?)
             ON CONFLICT(id) DO UPDATE SET
               name=excluded.name,folded=excluded.folded,parent=excluded.parent",
            params![id, name, folded, parent],
        )?;
        tx.execute("DELETE FROM group_members WHERE group_id=?", [&id])?;
        for peer in &group.members {
            tx.execute(
                "INSERT INTO group_members(group_id,peer) VALUES(?,?)",
                [&id, peer],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub(crate) fn delete_group(&self, id: &str) -> Result<()> {
        self.require_group(id)?;
        self.0
            .execute("DELETE FROM contact_groups WHERE id=?", [id])?;
        Ok(())
    }

    fn recipients(&self, group: &str, recursive: bool) -> Result<BTreeSet<String>> {
        self.require_group(group)?;
        let mut stmt = self.0.prepare(
            "WITH RECURSIVE branch(id) AS (
                SELECT id FROM contact_groups WHERE id=?1
                UNION SELECT g.id FROM contact_groups g JOIN branch b ON g.parent=b.id WHERE ?2
             ) SELECT DISTINCT m.peer FROM branch b
             JOIN group_members m ON m.group_id=b.id
             JOIN contacts c ON c.id=m.peer AND c.kind='friend'",
        )?;
        Ok(stmt
            .query_map(params![group, recursive], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}

impl App {
    pub(crate) fn send_group(&self, request: SendGroup) -> Result<usize> {
        let SendGroup {
            group,
            recursive,
            recipients,
            text,
            paths,
        } = request;
        ensure!(
            !recipients.is_empty(),
            "Sélectionnez au moins un destinataire."
        );
        let items = match (text, paths) {
            (Some(s), None) => {
                let text = s.trim();
                valid_text(text)?;
                vec![(text.to_owned(), None)]
            }
            (None, Some(paths)) => self
                .drafts(paths)?
                .into_iter()
                .map(|f| (String::new(), Some(f)))
                .collect(),
            _ => bail!("Choisissez un message ou des fichiers à envoyer."),
        };
        let db = self.0.db.lock();
        // Une seule transaction sur la connexion déjà verrouillée, y compris
        // pour Db::insert. Aucun pair ne peut observer un lot à moitié créé.
        let tx = db.0.unchecked_transaction()?;
        let eligible = db.recipients(&group, recursive)?;
        ensure!(
            recipients.is_subset(&eligible),
            "La liste des membres a changé. Vérifiez les destinataires avant de renvoyer."
        );
        let mut preparations = Vec::new();
        for (text, attachment) in items {
            let batch = uid();
            let mut owners = Vec::new();
            for peer in &recipients {
                let token = db.insert(
                    peer,
                    &uid(),
                    true,
                    &text,
                    attachment.as_ref().map(|(_, m)| m),
                    attachment.as_ref().map(|(p, _)| p.as_path()),
                )?;
                tx.execute(
                    "INSERT INTO group_deliveries(token,group_id,batch) VALUES(?,?,?)",
                    params![token, group, batch],
                )?;
                if attachment.is_some() {
                    owners.push((peer.clone(), token));
                }
            }
            if let Some((path, meta)) = attachment {
                preparations.push((path, owners, meta.is_tree()));
            }
        }
        tx.commit()?;
        for (path, owners, tree) in preparations {
            self.prepare_for(owners, path, tree)?;
        }
        Ok(recipients.len())
    }

    pub(crate) fn broadcasts(
        &self,
        db: &Db,
        group: &str,
        transfers: &crate::view::Transfers,
        watches: &mut crate::view::Watches,
    ) -> Result<Vec<Broadcast>> {
        if group.is_empty() {
            return Ok(Vec::new());
        }
        // Seuls les liens vers les messages sont stockés. Les statuts sont
        // lus au même endroit que dans la conversation individuelle.
        let mut stmt = db.0.prepare_cached(
            "WITH recent AS (
                SELECT batch,min(rowid) AS first_row,max(rowid) AS last_row FROM group_deliveries
                WHERE group_id=?1 GROUP BY batch ORDER BY last_row DESC LIMIT 100
             ) SELECT d.rowid=r.first_row, m.peer, m.id, m.status, m.error,m.token,m.size,
                 CASE WHEN d.rowid=r.first_row THEN d.batch END,
                 CASE WHEN d.rowid=r.first_row THEN m.ts END,
                 CASE WHEN d.rowid=r.first_row THEN m.text END,
                 CASE WHEN d.rowid=r.first_row THEN m.filename END,
                 CASE WHEN d.rowid=r.first_row THEN m.hash END FROM recent r
             JOIN group_deliveries d ON d.group_id=?1 AND d.batch=r.batch
             JOIN messages m ON m.token=d.token ORDER BY r.last_row,d.rowid",
        )?;
        let mut rows = stmt.query([group])?;
        let mut result: Vec<Broadcast> = Vec::new();
        while let Some(row) = rows.next()? {
            let size = row.get::<_, Option<i64>>(6)?.map(|s| s as u64);
            if row.get::<_, bool>(0)? {
                let file = match row.get::<_, Option<String>>(10)? {
                    Some(name) => Some(Meta {
                        name,
                        size: size.unwrap_or_default(),
                        hash: row.get(11)?,
                    }),
                    None => None,
                };
                result.push(Broadcast {
                    id: row.get(7)?,
                    ts: row.get(8)?,
                    text: row.get(9)?,
                    file,
                    deliveries: vec![],
                });
            }
            let mut status: String = row.get(3)?;
            let (progress, bytes_per_second) = match size {
                Some(size) => {
                    let token = row.get_ref(5)?.as_str()?;
                    let value = transfers.progress(token, &mut status, size);
                    if transfers.active(token) {
                        watches.delivery(
                            result.len() - 1,
                            result.last().unwrap().deliveries.len(),
                            token,
                            size,
                            &status,
                        );
                    }
                    value
                }
                None => (0, None),
            };
            result.last_mut().unwrap().deliveries.push(Delivery {
                peer: row.get(1)?,
                id: row.get(2)?,
                status,
                progress,
                bytes_per_second,
                error: row.get(4)?,
            });
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
