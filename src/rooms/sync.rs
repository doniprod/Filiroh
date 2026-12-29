//! Un seul échange en vol par destinataire. Une reconnexion peut rejouer la
//! dernière trame, mais chaque publication conserve son identifiant et son rang.
use super::*;

pub(super) fn queue(
    db: &Connection,
    peer: &str,
    room: &str,
    epoch: &str,
    event: &Event,
) -> Result<()> {
    let packet = serde_json::to_string(&Envelope {
        room: room.into(),
        epoch: epoch.into(),
        event: event.clone(),
    })?;
    ensure!(packet.len() < 65_500, "Contenu trop volumineux.");
    db.execute(
        "INSERT INTO room_queue(peer,room,packet) VALUES(?,?,?)",
        params![peer, room, packet],
    )?;
    Ok(())
}
pub(super) fn broadcast(
    db: &Connection,
    room: &str,
    event: &Event,
    include_invited: bool,
) -> Result<()> {
    let audience = if let Event::Publish(post) = event {
        mesh::audience(db, room, &post.id)?
    } else {
        None
    };
    let mut stmt = db.prepare(
        "SELECT peer,epoch FROM room_members WHERE room=? AND
        (kind='joined' OR (? AND kind='invited'))",
    )?;
    let mut rows = stmt.query(params![room, include_invited])?;
    while let Some(r) = rows.next()? {
        let epoch: String = r.get(1)?;
        if audience.as_ref().is_none_or(|a| a.contains(&epoch)) {
            queue(db, &r.get::<_, String>(0)?, room, &epoch, event)?;
        }
    }
    Ok(())
}
pub(super) fn roster(db: &Connection, room: &str) -> Result<()> {
    let info = room_info(db, room)?;
    db.execute(
        "UPDATE room_members SET name=CASE WHEN kind='owner' THEN (SELECT name FROM profile)
        ELSE coalesce((SELECT name FROM contacts WHERE id=peer),name) END WHERE room=?",
        [room],
    )?;
    // Tant qu'un invité n'a pas accepté, seul l'hôte connaît son identité.
    let people = members(db, room)?;
    let mut stmt =
        db.prepare("SELECT peer,epoch,kind FROM room_members WHERE room=? AND kind!='owner'")?;
    let mut rows = stmt.query([room])?;
    while let Some(row) = rows.next()? {
        let peer: String = row.get(0)?;
        let epoch: String = row.get(1)?;
        let event = Event::Roster {
            name: info.name.clone(),
            // Jetons opaques pour l'historique depuis l'invitation. Aucun
            // identifiant ou pseudo d'une autre personne en attente.
            invitations: if row.get::<_, String>(2)? == "joined" {
                people
                    .iter()
                    .filter(|m| m.kind == "invited")
                    .map(|m| m.epoch.clone())
                    .collect()
            } else {
                Vec::new()
            },
            members: people
                .iter()
                .filter(|m| m.kind != "invited" || m.id == peer)
                .cloned()
                .map(|mut m| {
                    if m.kind != "joined" {
                        m.epoch.clear();
                    }
                    m
                })
                .collect(),
        };
        queue(db, &peer, room, &epoch, &event)?;
    }
    Ok(())
}

impl App {
    pub(crate) fn next_room(&self, peer: &str) -> Result<Option<(i64, Envelope)>> {
        let db = self.0.db.lock();
        db.friend(peer)?;
        let outgoing =
            db.0.query_row(
                "SELECT n,packet FROM room_queue WHERE peer=? ORDER BY n LIMIT 1",
                [peer],
                |r| Ok((r.get(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        outgoing
            .map(|(n, packet)| Ok((n, serde_json::from_str(&packet)?)))
            .transpose()
    }

    pub(crate) fn room_ack(&self, n: i64, ok: bool) -> Result<()> {
        let db = self.0.db.lock();
        let tx = db.0.unchecked_transaction()?;
        let packet = tx
            .query_row(
                "DELETE FROM room_queue WHERE n=? RETURNING packet",
                [n],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        if !ok && let Some(s) = packet {
            let Envelope { room, event, .. } = serde_json::from_str(&s)?;
            match event {
                Event::Submit { id, .. } => {
                    tx.execute("UPDATE room_posts SET status='failed',error='Publication refusée par le créateur.'
                        WHERE room=? AND id=? AND status='queued'",[&room,&id])?;
                }
                Event::Join => self.archive_room(&tx, &room, "closed")?,
                Event::Signed(signed) => signed.refused(&tx)?,
                _ => {}
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn receive_room(&self, peer: &str, packet: Envelope) -> Result<()> {
        let Envelope { room, epoch, event } = packet;
        check_id(&room)?;
        check_id(&epoch)?;
        let db = self.0.db.lock();
        db.friend(peer)?;
        let tx = db.0.unchecked_transaction()?;
        if let Event::Roster {
            name,
            members,
            invitations,
        } = event
        {
            self.receive_roster(&tx, peer, &room, &epoch, name, &members)?;
            ensure!(
                invitations.len() + members.len() <= 64,
                "Trop d'invitations."
            );
            tx.execute("DELETE FROM mesh_invitations WHERE room=?", [&room])?;
            for ticket in invitations {
                check_id(&ticket)?;
                tx.execute("INSERT INTO mesh_invitations VALUES(?,?)", [&room, &ticket])?;
            }
        } else {
            let info = room_info(&tx, &room)?;
            if info.owner == peer {
                ensure!(
                    info.epoch == epoch && matches!(info.kind.as_str(), "joined" | "invited"),
                    "Invitation expirée."
                );
                match event {
                    Event::End => self.archive_room(&tx, &room, "closed")?,
                    Event::Publish(post) if info.kind == "joined" => {
                        self.receive_post(&db, &room, post)?
                    }
                    Event::Revoke { id } if info.kind == "joined" => {
                        self.revoke_file(&tx, &room, &id)?
                    }
                    _ => bail!("Événement du créateur incorrect."),
                }
            } else {
                ensure!(
                    info.kind == "owner",
                    "Le créateur est seul responsable des admissions."
                );
                let (kind, since): (String, i64) = tx.query_row(
                    "SELECT kind,since FROM room_members WHERE room=? AND peer=? AND epoch=?",
                    params![room, peer, epoch],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                match event {
                    Event::Join if kind == "invited" => {
                        tx.execute(
                            "UPDATE room_members SET kind='joined' WHERE room=? AND peer=?",
                            [&room, peer],
                        )?;
                        roster(&tx, &room)?;
                        posts::catch_up(&tx, peer, &room, &epoch, since)?;
                    }
                    Event::Join if kind == "joined" => {
                        // Mise à niveau d'un membre 0.3 déjà admis.
                        roster(&tx, &room)?;
                    }
                    Event::Leave => {
                        self.detach_member(&tx, &room, peer, false)?;
                        roster(&tx, &room)?;
                    }
                    Event::Submit { id, text, file } if kind == "joined" => {
                        self.accept_post(&db, &room, peer, id, text, file)?;
                    }
                    Event::Signed(signed) if kind == "joined" => {
                        self.receive_signed(&db, peer, &room, &epoch, signed, true)?;
                    }
                    Event::Revoke { id } if kind == "joined" => {
                        let allowed: bool = tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM room_posts WHERE
                            room=? AND id=? AND author=? AND filename IS NOT NULL AND seq>?)",
                            params![room, id, peer, since],
                            |r| r.get(0),
                        )?;
                        ensure!(allowed, "Seul l’auteur peut arrêter un partage.");
                        self.revoke_file(&tx, &room, &id)?;
                        broadcast(&tx, &room, &Event::Revoke { id }, false)?;
                    }
                    _ => bail!("Événement de membre incorrect."),
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn receive_roster(
        &self,
        db: &Connection,
        peer: &str,
        room: &str,
        epoch: &str,
        name: String,
        people: &[Member],
    ) -> Result<()> {
        check_name(&name)?;
        ensure!(
            (2..=64).contains(&people.len()),
            "Liste de participants incorrecte."
        );
        let mut ids = BTreeSet::new();
        for m in people {
            valid_name(&m.name)?;
            if !m.epoch.is_empty() {
                check_id(&m.epoch)?;
                ensure!(
                    m.kind == "joined" && m.since >= 0,
                    "Admission de membre incorrecte."
                );
            }
            let id =
                m.id.parse::<iroh::EndpointId>()
                    .map_err(|_| anyhow::anyhow!("Membre incorrect."))?;
            ensure!(
                id.to_string() == m.id && ids.insert(&m.id),
                "Membre incorrect ou dupliqué."
            );
            ensure!(
                if m.id == peer {
                    m.kind == "owner"
                } else {
                    matches!(m.kind.as_str(), "invited" | "joined")
                },
                "Rôle incorrect."
            );
        }
        ensure!(people.iter().any(|m| m.id == peer), "Créateur absent.");
        let me = self.id();
        let own = people
            .iter()
            .find(|m| m.id == me)
            .context("Invitation absente.")?;
        ensure!(
            own.epoch.is_empty() || own.epoch == epoch,
            "Admission périmée."
        );
        let exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM rooms WHERE id=?)",
            [room],
            |r| r.get(0),
        )?;
        let active = if exists {
            let info = room_info(db, room)?;
            ensure!(
                info.owner == peer,
                "Cette discussion appartient à un autre créateur."
            );
            if info.epoch == epoch {
                ensure!(
                    matches!(info.kind.as_str(), "joined" | "invited"),
                    "Vous avez quitté la discussion."
                );
                info.kind == "joined"
            } else {
                ensure!(
                    matches!(info.kind.as_str(), "left" | "closed"),
                    "Admission incorrecte."
                );
                false
            }
        } else {
            false
        };
        ensure!(
            active || own.kind == "invited",
            "Nouvelle invitation requise."
        );
        if !exists {
            let invitations: i64 =
                db.query_row("SELECT count(*) FROM rooms WHERE kind='invited'", [], |r| {
                    r.get(0)
                })?;
            ensure!(invitations < 128, "Trop d’invitations.");
        }
        let status = if active { "joined" } else { "invited" };
        db.execute("INSERT INTO rooms(id,owner,name,kind,epoch,ts) VALUES(?,?,?,?,?,?)
            ON CONFLICT(id) DO UPDATE SET name=excluded.name,epoch=excluded.epoch,kind=excluded.kind",
            params![room,peer,name,status,epoch,now()])?;
        let previous = members(db, room)?;
        db.execute("DELETE FROM room_members WHERE room=?", [room])?;
        for m in people {
            let kind = if m.id == me { status } else { &m.kind };
            db.execute(
                "INSERT INTO room_members VALUES(?,?,?,?,?,?)",
                params![room, m.id, m.name, kind, m.epoch, m.since],
            )?;
        }
        for old in previous {
            if old.kind == "joined"
                && old.id != me
                && !people
                    .iter()
                    .any(|m| m.id == old.id && (old.epoch.is_empty() || m.epoch == old.epoch))
            {
                self.remove_mesh_member(db, room, &old.id)?;
            }
        }
        Ok(())
    }

    pub(super) fn detach_member(
        &self,
        db: &Connection,
        room: &str,
        peer: &str,
        notify: bool,
    ) -> Result<()> {
        let epoch: String = db.query_row(
            "DELETE FROM room_members WHERE room=? AND peer=? AND kind!='owner'
            RETURNING epoch",
            [room, peer],
            |r| r.get(0),
        )?;
        db.execute("DELETE FROM room_queue WHERE peer=? AND room=? AND json_extract(packet,'$.event') IS NOT 'End'",[peer,room])?;
        self.stop_room_streams(room, None, Some(peer));
        if notify {
            queue(db, peer, room, &epoch, &Event::End)?;
        }
        let files=db.prepare("SELECT id FROM room_posts WHERE room=? AND author=? AND filename IS NOT NULL AND revoked=0")?
            .query_map([room,peer],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for id in files {
            self.revoke_file(db, room, &id)?;
            broadcast(db, room, &Event::Revoke { id }, false)?;
        }
        Ok(())
    }

    pub(super) fn archive_room(&self, db: &Connection, room: &str, kind: &str) -> Result<()> {
        db.execute("DELETE FROM mesh_posts WHERE room=?", [room])?;
        db.execute("DELETE FROM mesh_invitations WHERE room=?", [room])?;
        db.execute("UPDATE rooms SET kind=? WHERE id=?", [kind, room])?;
        db.execute("DELETE FROM room_queue WHERE room=? AND coalesce(json_extract(packet,'$.event'),'') NOT IN ('End','Leave')",[room])?;
        let tokens=db.prepare("SELECT token FROM room_posts WHERE room=? AND filename IS NOT NULL AND status NOT IN ('done','cancelled')")?
            .query_map([room],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        self.stop_room_streams(room, None, None);
        self.stop_peer("", &tokens);
        db.execute(
            "UPDATE room_posts SET unread=0,revoked=1,status=CASE
            WHEN filename IS NOT NULL AND status!='done' THEN 'cancelled'
            WHEN status='queued' THEN 'failed' ELSE status END WHERE room=?",
            [room],
        )?;
        Ok(())
    }

    pub(crate) fn forget_in_rooms(&self, db: &Connection, peer: &str) -> Result<()> {
        db.execute("DELETE FROM mesh_queue WHERE peer=?", [peer])?;
        let affected=db.prepare("SELECT r.id,r.kind FROM rooms r JOIN room_members m ON m.room=r.id
            WHERE m.peer=?1 AND (r.kind='owner' OR (r.owner=?1 AND r.kind IN ('joined','invited')))")?
            .query_map([peer],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (room, kind) in affected {
            if kind == "owner" {
                self.detach_member(db, &room, peer, false)?;
                roster(db, &room)?;
            } else {
                self.archive_room(db, &room, "closed")?;
            }
        }
        db.execute("DELETE FROM room_queue WHERE peer=?", [peer])?;
        Ok(())
    }
}
