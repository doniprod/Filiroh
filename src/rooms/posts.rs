use super::*;
use crate::{files as storage, transfer::Job};
use std::{path::PathBuf, sync::atomic::Ordering::Relaxed};

pub(super) fn validate(id: &str, text: &str, file: Option<&Meta>) -> Result<()> {
    check_id(id)?;
    if let Some(meta) = file {
        storage::validate(meta)?;
        ensure!(text.is_empty(), "Fichier inattendu.");
    } else {
        valid_text(text)?;
    }
    Ok(())
}

fn read_post(row: &rusqlite::Row<'_>) -> rusqlite::Result<Post> {
    let m = Message::from_row(row)?;
    Ok(Post {
        id: m.id,
        author: row.get("author")?,
        name: row.get("name")?,
        seq: row.get("seq")?,
        ts: m.ts,
        text: m.text,
        file: m.file,
        revoked: row.get("revoked")?,
    })
}
pub(super) fn catch_up(
    db: &Connection,
    peer: &str,
    room: &str,
    epoch: &str,
    since: i64,
) -> Result<()> {
    let mut stmt = db.prepare(&format!("SELECT {},path,author,name,seq,revoked FROM room_posts WHERE room=? AND seq>? ORDER BY seq", Message::FIELDS))?;
    for p in stmt.query_map(params![room, since], read_post)? {
        let post = p?;
        if mesh::audience(db, room, &post.id)?.is_none_or(|a| a.iter().any(|e| e == epoch)) {
            sync::queue(db, peer, room, epoch, &Event::Publish(post))?;
        }
    }
    Ok(())
}

pub(super) fn same_content(m: &Message, text: &str, file: Option<&Meta>) -> bool {
    m.text == text
        && match (m.file.as_ref(), file) {
            (None, None) => true,
            (Some(a), Some(b)) => a.hash == b.hash && a.name == b.name && a.size == b.size,
            _ => false,
        }
}
pub(super) fn store_post(db: &Connection, room: &str, p: &Post) -> Result<()> {
    let file = p.file.as_ref();
    let status = if p.revoked {
        "cancelled"
    } else if file.is_some() {
        "offered"
    } else {
        "received"
    };
    db.execute("INSERT INTO room_posts(room,id,token,author,name,seq,ts,text,filename,size,hash,revoked,status,mine,unread)
                VALUES(?,?,?,?,?,nullif(?,0),?,?,?,?,?,?,?,0,1)",params![room,p.id,uid(),p.author,p.name,p.seq,p.ts,p.text,
                  file.map(|m|&m.name),file.map(|m|m.size as i64),file.map(|m|&m.hash),p.revoked,status])?;
    Ok(())
}

impl App {
    // Les soumissions ne contiennent ni pseudo, ni auteur, ni rang choisis
    // par le client. Seul l'hôte les renseigne à partir du canal authentifié.
    pub(super) fn accept_post(
        &self,
        db: &Db,
        room: &str,
        peer: &str,
        id: String,
        text: String,
        file: Option<Meta>,
    ) -> Result<()> {
        validate(&id, &text, file.as_ref())?;
        if let Ok(existing) = db.room_message(room, &id) {
            let author: String = db.0.query_row(
                "SELECT author FROM room_posts WHERE token=?",
                [&existing.token],
                |r| r.get(0),
            )?;
            ensure!(
                author == peer && same_content(&existing, &text, file.as_ref()),
                "Cette publication existe déjà."
            );
            return Ok(());
        }
        let name = db.0.query_row(
            "SELECT name FROM contacts WHERE id=? AND kind='friend'",
            [peer],
            |r| r.get(0),
        )?;
        let p = Post {
            id,
            author: peer.into(),
            name,
            seq: current_seq(&db.0, room)? + 1,
            ts: mesh::timestamp(&db.0, room)?,
            text,
            file,
            revoked: false,
        };
        store_post(&db.0, room, &p)?;
        sync::broadcast(&db.0, room, &Event::Publish(p), false)
    }

    pub(super) fn receive_post(&self, db: &Db, room: &str, p: Post) -> Result<()> {
        validate(&p.id, &p.text, p.file.as_ref())?;
        valid_name(&p.name)?;
        let author = p
            .author
            .parse::<iroh::EndpointId>()
            .map_err(|_| anyhow::anyhow!("Auteur incorrect."))?;
        ensure!(
            author.to_string() == p.author
                && p.seq > 0
                && (1..=8_640_000_000_000_000).contains(&p.ts)
                && (!p.revoked || p.file.is_some()),
            "Publication incorrecte."
        );
        if let Ok(m) = db.room_message(room, &p.id) {
            let (author, seq): (String, Option<i64>) = db.0.query_row(
                "SELECT author,seq FROM room_posts WHERE token=?",
                [&m.token],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            ensure!(
                author == p.author && same_content(&m, &p.text, p.file.as_ref()),
                "Publication modifiée."
            );
            if let Some(seq) = seq {
                ensure!(seq == p.seq, "Rang incorrect.");
                return Ok(());
            }
            // Une publication directe peut précéder la copie du créateur.
            // Conserver l'état du téléchargement et le compteur de lecture.
            ensure!(m.mine == (p.author == self.id()), "Auteur incorrect.");
            db.0.execute(
                "UPDATE room_posts SET seq=?,ts=?,name=?,status=CASE WHEN revoked=1 OR mine=0 THEN status
                WHEN filename IS NULL THEN 'sent' ELSE 'offered' END WHERE token=?",
                params![p.seq, p.ts, p.name, m.token],
            )?;
            if p.revoked {
                self.revoke_file(&db.0, room, &p.id)?;
            }
        } else {
            ensure!(p.author != self.id(), "Publication locale inconnue.");
            if db.kind(&p.author)?.as_deref() != Some("blocked") {
                store_post(&db.0, room, &p)?;
            }
        }
        Ok(())
    }

    pub(super) fn room_send(&self, room: &str, v: &Value) -> Result<()> {
        let items = match (v.get("text"), v.get("paths")) {
            (Some(t), None) => {
                let text = t.as_str().unwrap_or_default().trim();
                valid_text(text)?;
                vec![(text.to_owned(), None)]
            }
            (None, Some(paths)) => self
                .drafts(serde_json::from_value(paths.clone())?)?
                .into_iter()
                .map(|pair| (String::new(), Some(pair)))
                .collect(),
            _ => bail!("Choisissez un message ou des fichiers."),
        };
        let db = self.0.db.lock();
        let info = room_info(&db.0, room)?;
        check_active(&info)?;
        let tx = db.0.unchecked_transaction()?;
        let me = self.id();
        let name = db.profile()?.0;
        let mut prepare = Vec::new();
        for (text, attachment) in items {
            let token = uid();
            let id = uid();
            let file = attachment.as_ref().map(|(_, m)| m);
            let path = attachment
                .as_ref()
                .map(|(p, _)| p.to_str().context("Chemin incompatible."))
                .transpose()?;
            tx.execute("INSERT INTO room_posts(room,id,token,mine,author,name,ts,text,filename,size,hash,path,status)
               VALUES(?,?,?,1,?,?,?,?,?,?,?,?,?)",params![room,id,token,me,name,mesh::timestamp(&tx,room)?,text,file.map(|m|&m.name),
                 file.map(|m|m.size as i64),file.map(|m|&m.hash),path,if file.is_some(){"preparing"}else{"queued"}])?;
            if let Some((path, meta)) = attachment {
                prepare.push((path, token, meta.is_tree()));
            } else {
                self.publish_local(&db, room, &id)?;
            }
        }
        tx.commit()?;
        for (path, token, tree) in prepare {
            self.prepare_room_file(room, token, path, tree)?;
        }
        Ok(())
    }

    fn publish_local(&self, db: &Db, room: &str, id: &str) -> Result<()> {
        let info = room_info(&db.0, room)?;
        check_active(&info)?;
        let m = db.room_message(room, id)?;
        ensure!(m.mine && m.status == "queued", "Publication indisponible.");
        validate(id, &m.text, m.file.as_ref())?;
        if info.kind == "owner" {
            let seq = current_seq(&db.0, room)? + 1;
            let name = db.profile()?.0;
            let p = Post {
                id: id.into(),
                author: self.id(),
                name,
                seq,
                ts: m.ts,
                text: m.text,
                file: m.file,
                revoked: false,
            };
            db.0.execute(
                "UPDATE room_posts SET seq=?,ts=?,status=? WHERE token=?",
                params![
                    seq,
                    p.ts,
                    if p.file.is_some() { "offered" } else { "sent" },
                    m.token
                ],
            )?;
            sync::broadcast(&db.0, room, &Event::Publish(p), false)
        } else {
            db.friend(&info.owner)?;
            if self.send_mesh(&db.0, room, &info, &m, false)? {
                return Ok(());
            }
            sync::queue(
                &db.0,
                &info.owner,
                room,
                &info.epoch,
                &Event::Submit {
                    id: m.id,
                    text: m.text,
                    file: m.file,
                },
            )
        }
    }

    fn prepare_room_file(
        &self,
        room: &str,
        token: String,
        path: PathBuf,
        tree: bool,
    ) -> Result<()> {
        let job = self.job("preparation", &token, false)?;
        let room = room.to_owned();
        let app = self.clone();
        tokio::spawn(async move {
            let result = tokio::select! {
                _=job.stop.cancelled()=>Err(anyhow::anyhow!("Préparation interrompue.")),
                r=async {
                    let _slot=app.0.hash_slots.acquire().await?;
                    storage::prepare_selection(&path,tree,|n|job.bytes.store(n,Relaxed)).await
                }=>r,
            };
            let db = app.0.db.lock();
            let result = result.and_then(|m| {
                let tx = db.0.unchecked_transaction()?;
                let id: String = tx.query_row(
                    "UPDATE room_posts SET hash=?,size=?,status='queued'
                    WHERE token=? AND status='preparing' AND revoked=0 RETURNING id",
                    params![m.hash, m.size as i64, token],
                    |r| r.get(0),
                )?;
                app.publish_local(&db, &room, &id)?;
                tx.commit()?;
                Ok(())
            });
            if let Err(e) = result {
                let _=db.0.execute("UPDATE room_posts SET status='failed',error=? WHERE token=? AND status='preparing'",
                    params![e.to_string(),token]);
            }
            app.finish_job(&token);
            drop(db);
            if let Some(net) = app.0.network.lock().as_ref() {
                net.queued(true);
            }
        });
        Ok(())
    }

    pub(super) fn room_retry(&self, room: &str, id: &str) -> Result<()> {
        let db = self.0.db.lock();
        check_active(&room_info(&db.0, room)?)?;
        let m = db.room_message(room, id)?;
        ensure!(m.mine && m.status == "failed", "Nouvel essai indisponible.");
        let tx = db.0.unchecked_transaction()?;
        let count = tx.execute(
            "UPDATE room_posts SET error='',status=CASE WHEN filename IS NULL THEN 'queued'
            ELSE 'preparing' END WHERE token=? AND seq IS NULL AND revoked=0",
            [&m.token],
        )?;
        ensure!(count == 1, "Publication indisponible.");
        if let Some(meta) = &m.file {
            self.prepare_room_file(room, m.token.clone(), m.path()?.to_owned(), meta.is_tree())?;
        } else {
            self.publish_local(&db, room, id)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(super) fn room_revoke(&self, room: &str, id: &str) -> Result<()> {
        let db = self.0.db.lock();
        let info = room_info(&db.0, room)?;
        check_active(&info)?;
        let m = db.room_message(room, id)?;
        ensure!(
            m.mine
                && m.file.is_some()
                && matches!(m.status.as_str(), "preparing" | "queued" | "offered"),
            "Ce partage ne peut plus être arrêté."
        );
        let tx = db.0.unchecked_transaction()?;
        self.revoke_file(&tx, room, id)?;
        if m.status != "preparing" {
            let event = Event::Revoke { id: id.to_owned() };
            if info.kind == "owner" {
                sync::broadcast(&tx, room, &event, false)?;
            } else if !self.send_mesh(&tx, room, &info, &m, true)? {
                sync::queue(&tx, &info.owner, room, &info.epoch, &event)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub(super) fn revoke_file(&self, db: &Connection, room: &str, id: &str) -> Result<()> {
        let token=db.query_row("UPDATE room_posts SET revoked=1,status=CASE WHEN status='done' THEN 'done' ELSE 'cancelled' END
            WHERE room=? AND id=? AND filename IS NOT NULL AND revoked=0 RETURNING token",[room,id],|r|r.get::<_,String>(0)).optional()?;
        if let Some(token) = token {
            db.execute("DELETE FROM mesh_queue WHERE token=?", [&token])?;
            self.stop_room_streams(room, Some(id), None);
            self.stop_peer("", &[token]);
        }
        Ok(())
    }

    pub(super) fn room_stream(&self, room: &str, id: &str, peer: &str) -> Result<(String, Job)> {
        let token = format!("room:{room}:{id}:{peer}:{}", uid());
        let job = self.job(peer, &token, true)?;
        Ok((token, job))
    }
    pub(super) fn stop_room_streams(&self, room: &str, id: Option<&str>, peer: Option<&str>) {
        let prefix = format!("room:{room}:");
        for (key, job) in self.0.jobs.lock().iter() {
            if let Some(rest) = key.strip_prefix(&prefix) {
                let mut fields = rest.split(':');
                let (post, target) = (fields.next(), fields.next());
                if (id.is_none() || post == id) && (peer.is_none() || target == peer) {
                    job.stop.cancel();
                }
            }
        }
    }

    // Un membre peut servir uniquement ses propres fichiers aux autres
    // participants autorisés. Seul le créateur peut servir de relais.
    pub(super) fn room_file_route(
        &self,
        db: &Db,
        room: &str,
        id: &str,
        requester: Option<&str>,
    ) -> Result<(Message, Option<String>)> {
        let info = room_info(&db.0, room)?;
        check_active(&info)?;
        let m = db.room_message(room, id)?;
        let (author, seq, revoked): (String, Option<i64>, bool) = db.0.query_row(
            "SELECT author,seq,revoked FROM room_posts WHERE token=?",
            [&m.token],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        ensure!(m.file.is_some() && !revoked, "Fichier indisponible.");
        if info.kind == "owner" {
            let seq = seq.context("Fichier en préparation.")?;
            for peer in requester
                .into_iter()
                .chain((!m.mine).then_some(author.as_str()))
            {
                db.friend(peer)?;
                let admission:String = db.0.query_row(
                    "SELECT epoch FROM room_members WHERE room=? AND peer=? AND kind='joined' AND since<?",
                    params![room, peer, seq], |r| r.get(0)
                ).context("Ce fichier n’est pas accessible à ce membre.")?;
                ensure!(
                    mesh::audience(&db.0, room, id)?.is_none_or(|a| a.contains(&admission)),
                    "Ce partage est antérieur à votre admission."
                );
            }
            ensure!(
                requester != Some(author.as_str()),
                "L’auteur possède déjà le fichier."
            );
            let next = (!m.mine).then_some(author);
            Ok((m, next))
        } else {
            db.friend(&info.owner)?;
            if let Some(peer) = requester {
                ensure!(
                    m.mine
                        && author == self.id()
                        && (peer == info.owner
                            || self.can_fetch_member(&db.0, room, peer, &m.token, seq)?),
                    "Demande de fichier incorrecte."
                );
                Ok((m, None))
            } else {
                ensure!(!m.mine, "Vous êtes l’auteur du fichier.");
                if author != info.owner
                    && self
                        .0
                        .network
                        .lock()
                        .as_ref()
                        .is_some_and(|net| net.mesh_connection(&author).is_some())
                    && self.can_download_from(&db.0, room, &author)?
                {
                    return Ok((m, Some(author)));
                }
                Ok((m, Some(info.owner)))
            }
        }
    }
}
