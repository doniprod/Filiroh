//! Les communications entre membres n'accordent aucun droit sur la messagerie
//! privée. Chaque publication est liée à la discussion et aux admissions de ses
//! destinataires. Une copie peut être retransmise sans se faire passer pour l'auteur.
use super::*;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Direct {
    body: Box<Body>,
    signature: iroh::Signature,
}
impl Direct {
    pub(super) fn refused(&self, db: &Connection) -> Result<()> {
        db.execute(
            "UPDATE room_posts SET status='failed',error='Publication refusée par le créateur.'
            WHERE room=? AND id=? AND mine=1 AND status='queued'",
            [&self.body.room, &self.body.id],
        )?;
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Body {
    owner: String,
    room: String,
    author: String,
    epoch: String,
    targets: Vec<String>,
    id: String,
    ts: i64,
    text: String,
    file: Option<Meta>,
    revoked: bool,
}
impl Body {
    fn bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&("filiroh/mesh/post/1", self))?)
    }
}

pub(super) fn install(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let migrate: bool = tx.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_master
        WHERE type='table' AND name='mesh_posts')",
        [],
        |r| r.get(0),
    )?;
    tx.execute_batch(
        "
        CREATE INDEX IF NOT EXISTS room_timeline ON room_posts(room,ts,id);
        CREATE TABLE IF NOT EXISTS mesh_invitations(
            room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            epoch TEXT NOT NULL, PRIMARY KEY(room,epoch)
        );
        CREATE TABLE IF NOT EXISTS mesh_posts(
            token TEXT PRIMARY KEY REFERENCES room_posts(token) ON DELETE CASCADE,
            room TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
            packet TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS mesh_rooms ON mesh_posts(room);
        CREATE TABLE IF NOT EXISTS mesh_queue(
            n INTEGER PRIMARY KEY AUTOINCREMENT, peer TEXT NOT NULL, epoch TEXT NOT NULL,
            token TEXT NOT NULL REFERENCES mesh_posts(token) ON DELETE CASCADE,
            retry INTEGER NOT NULL DEFAULT 0, UNIQUE(peer,token)
        );
        CREATE INDEX IF NOT EXISTS mesh_next ON mesh_queue(peer,n);
        CREATE INDEX IF NOT EXISTS mesh_items ON mesh_queue(token);
        CREATE INDEX IF NOT EXISTS mesh_admissions ON room_members(peer,room) WHERE kind='joined' AND epoch!='';
        CREATE INDEX IF NOT EXISTS mesh_deadlines ON mesh_queue(peer,retry);
    ",
    )?;
    if migrate {
        // Les anciens membres n'ont pas encore reçu les identifiants
        // d'admission. Échanger une liste à jour, dans les deux ordres de mise à jour.
        let old = tx
            .prepare("SELECT id,owner,kind,epoch FROM rooms WHERE kind IN ('owner','joined')")?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (room, owner, kind, epoch) in old {
            if kind == "owner" {
                sync::roster(&tx, &room)?;
            } else if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM contacts WHERE id=? AND kind='friend')",
                [&owner],
                |r| r.get::<_, bool>(0),
            )? {
                sync::queue(&tx, &owner, &room, &epoch, &Event::Join)?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

// Les horodatages du fil sont indépendants de l'ordre des reconnexions.
// Une réponse est postérieure aux publications déjà reçues sur ce poste.
pub(super) fn timestamp(db: &Connection, room: &str) -> Result<i64> {
    let t = now();
    let last: i64 = db.query_row(
        "SELECT coalesce(max(ts),0) FROM room_posts
        WHERE room=? AND ts<?",
        params![room, t + 86_400_000],
        |r| r.get(0),
    )?;
    Ok(t.max(last + 1))
}

fn admitted(db: &Connection, room: &str, peer: &str) -> Result<Option<(String, i64)>> {
    Ok(db.query_row("SELECT epoch,since FROM room_members WHERE room=?1 AND peer=?2
        AND kind='joined' AND epoch!='' AND NOT EXISTS(SELECT 1 FROM contacts WHERE id=?2 AND kind='blocked')",
        [room,peer],|r|Ok((r.get(0)?,r.get(1)?))).optional()?)
}

fn stored(db: &Connection, token: &str) -> Result<Option<Direct>> {
    db.query_row(
        "SELECT packet FROM mesh_posts WHERE token=?",
        [token],
        |r| r.get::<_, String>(0),
    )
    .optional()?
    .map(|s| Ok(serde_json::from_str(&s)?))
    .transpose()
}

// Une publication différée doit rester limitée aux admissions connues lors
// de l'envoi, même si l'effectif a changé avant son arrivée chez le créateur.
pub(super) fn audience(db: &Connection, room: &str, id: &str) -> Result<Option<Vec<String>>> {
    let packet: Option<String> = db
        .query_row(
            "SELECT s.packet FROM room_posts p
        JOIN mesh_posts s ON s.token=p.token WHERE p.room=? AND p.id=?",
            [room, id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(packet) = packet else {
        return Ok(None);
    };
    let Direct { body, .. } = serde_json::from_str(&packet)?;
    let mut ids = body.targets;
    ids.push(body.epoch);
    Ok(Some(ids))
}

impl App {
    // Horodatage minimal plutôt qu'un booléen périssable : une échéance peut
    // devenir exigible sans qu'une nouvelle écriture ait eu lieu.
    pub(crate) fn mesh_peers(&self) -> Result<Vec<(String, Option<i64>)>> {
        let db = self.0.db.lock();
        // Partir de nos admissions évite de relire tous les membres des
        // discussions que nous hébergeons ou qui sont archivées.
        let mut stmt = db.0.prepare_cached(
            "WITH active(room) AS (
                SELECT r.id FROM room_members me JOIN rooms r ON r.id=me.room AND r.epoch=me.epoch
                JOIN contacts admin ON admin.id=r.owner AND admin.kind='friend'
                WHERE me.peer=?1 AND me.kind='joined' AND me.epoch!='' AND r.kind='joined'
             )
             SELECT m.peer, (SELECT min(q.retry) FROM mesh_queue q WHERE q.peer=m.peer)
             FROM active a CROSS JOIN room_members m ON m.room=a.room
             WHERE m.kind='joined' AND m.epoch!='' AND m.peer!=?1
             GROUP BY m.peer
             HAVING NOT EXISTS(SELECT 1 FROM contacts c WHERE c.id=m.peer AND c.kind='blocked')
             ORDER BY m.peer",
        )?;
        Ok(stmt
            .query_map([self.id()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn mesh_allowed(&self, peer: &str) -> bool {
        self.mesh_allowed_db(&self.0.db.lock().0, peer)
    }

    pub(crate) fn mesh_allowed_db(&self, db: &Connection, peer: &str) -> bool {
        // Le cache de l'ordonnanceur n'autorise jamais une trame. Chercher
        // directement la première admission commune toujours valable.
        db.prepare_cached(
            "SELECT ?1!=?2 AND NOT EXISTS(SELECT 1 FROM contacts WHERE id=?1 AND kind='blocked')
             AND EXISTS(SELECT 1 FROM room_members m JOIN rooms r ON r.id=m.room
             JOIN room_members me ON me.room=r.id AND me.peer=?2 AND me.epoch=r.epoch
             JOIN contacts admin ON admin.id=r.owner AND admin.kind='friend'
             WHERE m.peer=?1 AND m.kind='joined' AND m.epoch!=''
             AND r.kind='joined' AND me.kind='joined' AND me.epoch!='')",
        )
        .and_then(|mut stmt| stmt.query_row(params![peer, self.id()], |r| r.get(0)))
        .unwrap_or(false)
    }

    pub(crate) fn next_mesh(&self, peer: &str) -> Result<Option<(i64, Direct)>> {
        let db = self.0.db.lock();
        // L'index de reprise sert au calendrier, pas à l'ordre de livraison.
        // Utiliser (peer,n) évite de trier toutes les annonces en attente.
        let mut stmt = db.0.prepare_cached(
            "SELECT q.n,p.packet FROM mesh_queue q INDEXED BY mesh_next JOIN mesh_posts p ON p.token=q.token
             JOIN rooms r ON p.room=r.id AND r.kind='joined'
             JOIN contacts admin ON admin.id=r.owner AND admin.kind='friend'
             JOIN room_members me ON me.room=r.id AND me.peer=?2 AND me.epoch=r.epoch AND me.kind='joined' AND me.epoch!=''
             JOIN room_members m ON m.room=r.id AND m.peer=q.peer AND m.epoch=q.epoch AND m.kind='joined' AND m.epoch!=''
             WHERE q.peer=?1 AND ?1!=?2 AND q.retry<=?3
             AND NOT EXISTS(SELECT 1 FROM contacts WHERE id=?1 AND kind='blocked')
             ORDER BY q.n LIMIT 1",
        )?;
        let row = stmt
            .query_row(params![peer, self.id(), now()], |r| {
                Ok((r.get(0)?, r.get::<_, String>(1)?))
            })
            .optional()?;
        drop(stmt);
        drop(db);
        row.map(|(n, s)| Ok((n, serde_json::from_str(&s)?)))
            .transpose()
    }

    pub(crate) fn mesh_ack(&self, n: i64, ok: bool) -> Result<()> {
        let db = self.0.db.lock();
        if !ok {
            // Le destinataire peut encore attendre la confirmation de notre admission.
            db.0.execute(
                "UPDATE mesh_queue SET retry=? WHERE n=?",
                params![now() + 15_000, n],
            )?;
            return Ok(());
        }
        let tx = db.0.unchecked_transaction()?;
        tx.execute(
            "UPDATE room_posts SET status=CASE WHEN filename IS NULL THEN 'sent' ELSE 'offered' END
            WHERE token=(SELECT token FROM mesh_queue WHERE n=?) AND mine=1 AND status='queued'",
            [n],
        )?;
        tx.execute("DELETE FROM mesh_queue WHERE n=?", [n])?;
        tx.commit()?;
        Ok(())
    }

    // Conserver une seule copie du contenu signé par publication. Les envois
    // vers les différents destinataires ne contiennent que des références.
    fn stage_mesh(
        &self,
        db: &Connection,
        info: &Room,
        token: &str,
        packet: &Direct,
        from: Option<&str>,
    ) -> Result<()> {
        let p = &packet.body;
        let encoded = serde_json::to_string(packet)?;
        db.execute(
            "INSERT INTO mesh_posts(token,room,packet) VALUES(?,?,?)
            ON CONFLICT(token) DO UPDATE SET packet=excluded.packet",
            params![token, p.room, encoded],
        )?;
        // Les ACK d'une ancienne offre ne peuvent pas effacer son retrait.
        db.execute("DELETE FROM mesh_queue WHERE token=?", [token])?;
        let me = self.id();
        let net = self.0.network.lock().clone();
        for m in members(db, &p.room)? {
            if m.kind != "joined"
                || m.id == me
                || m.id == p.author
                || from == Some(&m.id)
                || !p.targets.contains(&m.epoch)
            {
                continue;
            }
            if from.is_some()
                && net
                    .as_ref()
                    .is_some_and(|n| n.mesh_connection(&m.id).is_some())
            {
                // L'auteur dessert lui-même les membres présents. Conserver
                // une copie de rattrapage pour les autres.
                continue;
            }
            db.execute("INSERT INTO mesh_queue(peer,epoch,token)
                SELECT ?1,?2,?3 WHERE NOT EXISTS(SELECT 1 FROM contacts WHERE id=?1 AND kind='blocked')",
                params![m.id,m.epoch,token])?;
        }
        // Le créateur peut revenir après le départ de l'auteur. La signature
        // lui permet alors de vérifier la copie transmise par un autre membre.
        sync::queue(
            db,
            &info.owner,
            &p.room,
            &info.epoch,
            &Event::Signed(packet.clone()),
        )
    }

    pub(super) fn send_mesh(
        &self,
        db: &Connection,
        room: &str,
        info: &Room,
        m: &Message,
        revoked: bool,
    ) -> Result<bool> {
        let me = self.id();
        if admitted(db, room, &me)?.is_none_or(|(epoch, _)| epoch != info.epoch) {
            return Ok(false);
        }
        let targets = if revoked {
            if let Some(previous) = stored(db, &m.token)? {
                previous.body.targets
            } else {
                self.mesh_targets(db, room, &me, &m.token)?
            }
        } else {
            self.mesh_targets(db, room, &me, &m.token)?
        };
        let body = Box::new(Body {
            owner: info.owner.clone(),
            room: room.into(),
            author: me,
            epoch: info.epoch.clone(),
            targets,
            id: m.id.clone(),
            ts: m.ts,
            text: m.text.clone(),
            file: m.file.clone(),
            revoked,
        });
        let signature = self.0.key.sign(&body.bytes()?);
        self.stage_mesh(db, info, &m.token, &Direct { body, signature }, None)?;
        Ok(true)
    }

    fn mesh_targets(
        &self,
        db: &Connection,
        room: &str,
        me: &str,
        token: &str,
    ) -> Result<Vec<String>> {
        let mut stmt=db.prepare("SELECT m.epoch FROM room_members m JOIN room_posts p ON p.token=?3
          WHERE m.room=?1 AND m.peer!=?2 AND m.kind='joined' AND m.epoch!='' AND (p.seq IS NULL OR p.seq>m.since)
          AND NOT EXISTS(SELECT 1 FROM contacts c WHERE c.id=m.peer AND c.kind='blocked')
          UNION SELECT epoch FROM mesh_invitations WHERE room=?1 ORDER BY 1")?;
        Ok(stmt
            .query_map(params![room, me, token], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn receive_mesh(&self, peer: &str, packet: Direct) -> Result<()> {
        let db = self.0.db.lock();
        let tx = db.0.unchecked_transaction()?;
        let room = packet.body.room.clone();
        let (epoch, _) = admitted(&tx, &room, peer)?.context("Participation inactive.")?;
        self.receive_signed(&db, peer, &room, &epoch, packet, false)?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn receive_signed(
        &self,
        db: &Db,
        peer: &str,
        room: &str,
        epoch: &str,
        packet: Direct,
        owner: bool,
    ) -> Result<()> {
        let p = &packet.body;
        let info = room_info(&db.0, room)?;
        let me = self.id();
        ensure!(
            p.room == room
                && info.owner == p.owner
                && p.author != me
                && p.author != info.owner
                && peer != me
                && p.targets.len() <= 63
                && (1..=8_640_000_000_000_000).contains(&p.ts)
                && (!p.revoked || p.file.is_some()),
            "Publication incorrecte."
        );
        posts::validate(&p.id, &p.text, p.file.as_ref())?;
        ensure!(
            owner && info.kind == "owner" && info.owner == me
                || !owner
                    && info.kind == "joined"
                    && p.targets.contains(&info.epoch)
                    && admitted(&db.0, room, &me)?.is_some_and(|(e, _)| e == info.epoch),
            "Vous ne participez pas à cette discussion."
        );
        ensure!(
            (peer == p.author || p.targets.iter().any(|e| e == epoch))
                && admitted(&db.0, room, &p.author)?.is_some_and(|(e, _)| e == p.epoch),
            "Admission de l’auteur ou du transmetteur périmée."
        );
        let key = p
            .author
            .parse::<iroh::EndpointId>()
            .map_err(|_| anyhow::anyhow!("Auteur incorrect."))?;
        key.verify(&p.bytes()?, &packet.signature)
            .context("Signature de publication incorrecte.")?;
        let name = db.0.query_row(
            "SELECT name FROM room_members WHERE room=? AND peer=?",
            [room, &p.author],
            |r| r.get(0),
        )?;
        let post = Post {
            id: p.id.clone(),
            author: p.author.clone(),
            name,
            seq: if owner {
                current_seq(&db.0, room)? + 1
            } else {
                0
            },
            ts: p.ts,
            text: p.text.clone(),
            file: p.file.clone(),
            revoked: p.revoked,
        };
        if let Ok(existing) = db.room_message(room, &p.id) {
            let (author, revoked): (String, bool) = db.0.query_row(
                "SELECT author,revoked FROM room_posts WHERE token=?",
                [&existing.token],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            ensure!(
                author == p.author && posts::same_content(&existing, &p.text, p.file.as_ref()),
                "Publication modifiée."
            );
            if revoked || !p.revoked {
                return Ok(());
            }
            self.revoke_file(&db.0, room, &p.id)?;
            if owner {
                sync::broadcast(&db.0, room, &Event::Revoke { id: p.id.clone() }, false)?;
            } else {
                self.stage_mesh(&db.0, &info, &existing.token, &packet, Some(peer))?;
            }
            return Ok(());
        }
        posts::store_post(&db.0, room, &post)?;
        if owner {
            db.0.execute(
                "INSERT INTO mesh_posts(token,room,packet)
                SELECT token,room,? FROM room_posts WHERE room=? AND id=?",
                params![serde_json::to_string(&packet)?, room, p.id],
            )?;
            sync::broadcast(&db.0, room, &Event::Publish(post), false)?;
        } else {
            let m = db.room_message(room, &p.id)?;
            self.stage_mesh(&db.0, &info, &m.token, &packet, Some(peer))?;
        }
        Ok(())
    }

    pub(super) fn can_download_from(
        &self,
        db: &Connection,
        room: &str,
        peer: &str,
    ) -> Result<bool> {
        Ok(admitted(db, room, peer)?.is_some() && admitted(db, room, &self.id())?.is_some())
    }

    pub(super) fn can_fetch_member(
        &self,
        db: &Connection,
        room: &str,
        peer: &str,
        token: &str,
        seq: Option<i64>,
    ) -> Result<bool> {
        let Some((epoch, since)) = admitted(db, room, peer)? else {
            return Ok(false);
        };
        if admitted(db, room, &self.id())?.is_none() {
            return Ok(false);
        }
        if let Some(packet) = stored(db, token)? {
            return Ok(!packet.body.revoked && packet.body.targets.contains(&epoch));
        }
        Ok(seq.is_some_and(|n| n > since))
    }

    pub(super) fn remove_mesh_member(&self, db: &Connection, room: &str, peer: &str) -> Result<()> {
        self.stop_room_streams(room, None, Some(peer));
        db.execute("DELETE FROM mesh_queue WHERE peer=? AND token IN (SELECT token FROM mesh_posts WHERE room=?)",[peer,room])?;
        // Supprimer aussi les copies de rattrapage reçues de cet ancien membre.
        db.execute("DELETE FROM mesh_posts WHERE room=? AND token IN (SELECT token FROM room_posts WHERE author=?)",[room,peer])?;
        let mut stmt=db.prepare("SELECT id FROM room_posts WHERE room=? AND author=? AND filename IS NOT NULL AND revoked=0")?;
        for row in stmt.query_map([room, peer], |r| r.get::<_, String>(0))? {
            self.revoke_file(db, room, &row?)?;
        }
        Ok(())
    }
}
