//! Projection de la base pour l'interface. La révision décrit ce qu'affiche la
//! fenêtre sans garder une deuxième copie des messages ou de leurs pièces jointes.
use super::*;
use crate::{
    db::{Contact, Message},
    groups::{Broadcast, Group},
};
use serde::Serialize;
use std::hash::{BuildHasher, RandomState};
use std::{collections::HashSet, sync::atomic::Ordering::Relaxed, time::Instant};

type Routes = Vec<(String, &'static str)>;
#[derive(Default, PartialEq)]
struct Links {
    info: (bool, bool, String, Vec<String>),
    contacts: Routes,
    members: Routes,
}
fn route(links: &Routes, id: &str) -> &'static str {
    links
        .binary_search_by(|(peer, _)| peer.as_str().cmp(id))
        .map_or("offline", |i| links[i].1)
}

#[derive(Default, PartialEq)]
struct Streams {
    count: u32,
    progress: u64,
    rate: Option<u64>,
}

#[derive(Default, PartialEq)]
pub(crate) struct Transfers {
    direct: HashMap<String, (u64, bool, Option<u64>)>,
    outgoing: HashMap<String, Streams>,
}

impl Transfers {
    pub(crate) fn active(&self, token: &str) -> bool {
        self.direct.contains_key(token)
    }
    fn capture(jobs: &HashMap<String, transfer::Job>, room: &str, now: Instant) -> Self {
        let mut result = Self::default();
        if jobs.is_empty() {
            return result;
        }
        let prefix = format!("room:{room}:");
        for (token, job) in jobs {
            let done = job.bytes.load(Relaxed);
            if token.len() == 32 {
                let rate = job.rate.lock().bytes_per_second(now);
                result
                    .direct
                    .insert(token.clone(), (done, job.serving, rate));
            } else if let Some((id, _)) = token
                .strip_prefix(&prefix)
                .and_then(|key| key.split_once(':'))
            {
                // Les flux de discussion utilisent une clé par lecteur. Afficher
                // la progression moyenne et la somme des débits de ces flux.
                let streams = result.outgoing.entry(id.to_owned()).or_default();
                streams.count += 1;
                streams.progress = streams.progress.saturating_add(done);
                if let Some(rate) = job.rate.lock().bytes_per_second(now) {
                    streams.rate = Some(streams.rate.unwrap_or(0).saturating_add(rate));
                }
            }
        }
        result
    }

    pub(crate) fn progress(
        &self,
        token: &str,
        status: &mut String,
        size: u64,
    ) -> (u64, Option<u64>) {
        if let Some(&(done, serving, rate)) = self.direct.get(token) {
            if serving && matches!(status.as_str(), "queued" | "offered") {
                *status = "transferring".into();
            }
            // Pendant la vérification finale du fichier, le compteur reste à
            // 100 % sans afficher le débit de la dernière lecture réseau.
            (
                done,
                if status == "transferring" && done < size {
                    rate
                } else {
                    None
                },
            )
        } else if status == "done" {
            (size, None)
        } else {
            (0, None)
        }
    }

    fn decorate(&self, m: &mut Message, size: u64) {
        (m.progress, m.bytes_per_second) = self.progress(&m.token, &mut m.status, size);
        if let Some(streams) = self.outgoing.get(&m.id) {
            if m.mine && matches!(m.status.as_str(), "queued" | "offered") {
                m.status = "transferring".into();
                m.streams = Some(streams.count);
                m.progress = streams.progress / u64::from(streams.count);
                m.bytes_per_second = streams.rate;
            } else if !m.mine {
                // Le créateur peut à la fois recevoir le fichier pour lui-même
                // et relayer une autre copie entre deux membres.
                m.relay_bytes_per_second = streams.rate;
            }
        }
    }

    // Changer le nombre de flux, le sens ou les identifiants peut modifier
    // les boutons disponibles. Dans ce cas reconstruire la vue complète.
    fn same_jobs(&self, other: &Self) -> bool {
        self.direct.len() == other.direct.len()
            && self.outgoing.len() == other.outgoing.len()
            && self.direct.iter().all(|(key, (_, serving, _))| {
                other.direct.get(key).is_some_and(|job| job.1 == *serving)
            })
            && self.outgoing.iter().all(|(key, streams)| {
                other
                    .outgoing
                    .get(key)
                    .is_some_and(|s| s.count == streams.count)
            })
    }
}

// Conserver seulement les coordonnées des transferts actifs de la dernière
// vue. Le jeton local reste dans le moteur, même lors d'une mise à jour.
struct Watch {
    index: usize,
    delivery: Option<usize>,
    token: String,
    room_post: Option<(String, bool)>,
    size: u64,
    show_rate: bool,
    progress: u64,
}

#[derive(Default)]
pub(crate) struct Watches(Vec<Watch>);

impl Watches {
    pub(crate) fn delivery(
        &mut self,
        index: usize,
        delivery: usize,
        token: &str,
        size: u64,
        status: &str,
    ) {
        self.0.push(Watch {
            index,
            delivery: Some(delivery),
            token: token.into(),
            room_post: None,
            size,
            show_rate: status == "transferring",
            progress: 0,
        });
    }

    fn message(&mut self, index: usize, m: &Message, size: u64, transfers: &Transfers) {
        let room_post = ((!m.mine || m.streams.is_some())
            && transfers.outgoing.contains_key(&m.id))
        .then(|| (m.id.clone(), m.mine));
        if room_post.is_some() || transfers.direct.contains_key(&m.token) {
            self.0.push(Watch {
                index,
                delivery: None,
                token: m.token.clone(),
                room_post,
                size,
                show_rate: m.status == "transferring",
                progress: m.progress,
            });
        }
    }
}

#[derive(Serialize, PartialEq)]
pub(super) struct Reading {
    index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    delivery: Option<usize>,
    progress: u64,
    bytes_per_second: Option<u64>,
    relay_bytes_per_second: Option<u64>,
}

impl Watch {
    fn reading(&self, t: &Transfers) -> Reading {
        let mut r = Reading {
            index: self.index,
            delivery: self.delivery,
            progress: self.progress,
            bytes_per_second: None,
            relay_bytes_per_second: None,
        };
        if let Some(&(done, _, rate)) = t.direct.get(&self.token) {
            r.progress = done;
            if self.show_rate && done < self.size {
                r.bytes_per_second = rate;
            }
        }
        if let Some((id, mine)) = &self.room_post
            && let Some(s) = t.outgoing.get(id)
        {
            if *mine {
                r.progress = s.progress / u64::from(s.count);
                r.bytes_per_second = s.rate;
            } else {
                r.relay_bytes_per_second = s.rate;
            }
        }
        r
    }
}
#[derive(PartialEq)]
struct Stamp {
    peer: String,
    group: String,
    room: String,
    limit: usize,
    changes: u64,
    external: i64,
    links: Links,
    progress_only: bool,
    history_delta: bool,
    roster_delta: bool,
}

impl Stamp {
    fn same_history(&self, other: &Self) -> bool {
        self.peer == other.peer
            && self.room == other.room
            && self.group == other.group
            && self.limit == other.limit
            && self.history_delta
            && other.history_delta
    }
}

#[derive(Serialize)]
struct Reuse {
    from: usize,
    count: usize,
}

// Une seule empreinte par ligne, sans conserver les textes, les noms ou les
// chemins. Si la fenêtre de lecture a glissé, retrouver sa première ligne.
#[derive(Default)]
struct History {
    hashes: Vec<u64>,
    seed: RandomState,
}

impl History {
    fn update(&mut self, messages: &[Message], compatible: bool) -> Option<Reuse> {
        let hashes: Vec<_> = messages.iter().map(|m| self.seed.hash_one(m)).collect();
        let previous = std::mem::replace(&mut self.hashes, hashes);
        if !compatible {
            return None;
        }
        let first = self.hashes.first()?;
        let from = previous.iter().position(|v| v == first)?;
        let count = previous[from..]
            .iter()
            .zip(&self.hashes)
            .take_while(|(a, b)| a == b)
            .count();
        Some(Reuse { from, count })
    }
}
#[derive(Default)]
pub(super) struct ViewCache {
    version: u64,
    last: Option<Stamp>,
    transfers: Transfers,
    watches: Watches,
    history: History,
    rosters: HashMap<String, u64>,
}
#[derive(Serialize)]
struct Profile {
    version: &'static str,
    id: String,
    name: String,
    internet: bool,
    relay: bool,
    mdns: bool,
    lan: String,
    downloads: PathBuf,
    downloads_custom: bool,
}
#[derive(Serialize, Hash)]
struct Participant {
    id: String,
    name: String,
    kind: String,
    route: &'static str,
    #[serde(skip)]
    admitted: bool,
}
#[derive(Serialize)]
struct RoomView {
    id: String,
    owner: String,
    name: String,
    kind: String,
    mesh: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    members: Option<Vec<Participant>>,
    ts: i64,
    preview: String,
    unread: i64,
}

#[derive(Serialize)]
pub(super) struct Screen {
    me: Profile,
    photos: HashMap<String, String>,
    destination: destinations::Destination,
    nearby: Vec<String>,
    contacts: Vec<Contact>,
    peer: String,
    messages: Vec<Message>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reuse: Option<Reuse>,
    more: bool,
    groups: Vec<Group>,
    group: String,
    broadcasts: Vec<Broadcast>,
    rooms: Vec<RoomView>,
    room: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
}
#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum Response {
    Full(Box<Screen>),
    Stable {
        unchanged: bool,
        revision: String,
    },
    Progress {
        transfers: Vec<Reading>,
        revision: String,
    },
}

impl Db {
    fn room_list(&self, me: &str, links: &Links) -> Result<Vec<RoomView>> {
        // Charger les participants une seule fois, même si plusieurs discussions
        // réunissent les mêmes contacts. Aucun appel réseau sous le verrou SQLite.
        let mut people: HashMap<String, Vec<Participant>> = HashMap::new();
        let mut stmt = self.0.prepare_cached(
            "SELECT room,peer,name,kind,epoch!='' FROM room_members
             ORDER BY room,kind='owner' DESC,kind='joined' DESC,name COLLATE NOCASE,peer",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            people.entry(r.get(0)?).or_default().push(Participant {
                id: r.get(1)?,
                name: r.get(2)?,
                kind: r.get(3)?,
                admitted: r.get(4)?,
                route: "offline",
            });
        }
        let mut stmt = self.0.prepare_cached(
            "SELECT r.id,r.owner,r.name,r.kind,coalesce(m.ts,r.ts),
             coalesce(m.filename,substr(m.text,1,160),''),
             (SELECT count(*) FROM room_posts WHERE room=r.id AND unread=1)
             FROM rooms r LEFT JOIN room_posts m ON m.rowid=(SELECT rowid FROM room_posts
                WHERE room=r.id AND r.kind!='invited' ORDER BY ts DESC,id DESC LIMIT 1)
             ORDER BY r.kind='invited' DESC,5 DESC,r.id",
        )?;
        let mut list = Vec::with_capacity(people.len());
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let owner: String = row.get(1)?;
            let kind: String = row.get(3)?;
            let mut members = people.remove(&id).unwrap_or_default();
            let mesh = kind == "owner"
                || (kind == "joined" && members.iter().any(|m| m.id == me && m.admitted));
            for m in &mut members {
                m.route = if m.id == me {
                    "self"
                } else if kind == "owner" || m.id == owner {
                    route(&links.contacts, &m.id)
                } else if mesh && m.admitted {
                    route(&links.members, &m.id)
                } else {
                    "offline"
                };
            }
            let unread = row.get::<_, i64>(6)? + i64::from(kind == "invited");
            list.push(RoomView {
                id,
                owner,
                kind,
                mesh,
                members: Some(members),
                unread,
                name: row.get(2)?,
                ts: row.get(4)?,
                preview: row.get(5)?,
            });
        }
        Ok(list)
    }

    fn room_history(&self, id: &str, limit: usize) -> Result<Vec<Message>> {
        let mut stmt = self.0.prepare_cached(&format!(
            "SELECT {},{},author,name
            FROM room_posts WHERE room=? ORDER BY ts DESC,id DESC LIMIT ?",
            Message::FIELDS,
            Message::HISTORY_PATH
        ))?;
        Ok(stmt
            .query_map(params![id, limit as i64], |r| {
                let mut item = Message::from_row(r)?;
                item.author = Some(r.get(11)?);
                item.name = Some(r.get(12)?);
                Ok(item)
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}

impl App {
    /// Données sérialisées pour WebView2 et nombre de non-lus si actualisé.
    /// La sérialisation se fait sur le thread du moteur, avant l'envoi à la fenêtre.
    pub fn state_json(&self, request: &Value) -> Result<(String, Option<u64>)> {
        if request["unreadOnly"] == true {
            // Fenêtre Windows masquée. Les index (peer, unread) et (room,
            // unread) suffisent, sans relire les textes, les contacts ou les
            // transferts ni invalider la révision de la vue visible.
            let db = self.0.db.lock();
            let count =
                db.0.prepare_cached(
                    "SELECT coalesce((SELECT sum((SELECT count(*) FROM messages
                    WHERE peer=c.id AND unread=1)) FROM contacts c),0) +
                  coalesce((SELECT sum((r.kind='invited') +
                    (SELECT count(*) FROM room_posts WHERE room=r.id AND unread=1))
                    FROM rooms r),0)",
                )?
                .query_row([], |row| row.get::<_, i64>(0))?;
            return Ok((r#"{"unchanged":true}"#.into(), Some(count as u64)));
        }
        let response = self.screen(request)?;
        let unread = match &response {
            Response::Full(view) => Some(
                view.contacts
                    .iter()
                    .map(|c| c.unread as u64)
                    .chain(view.rooms.iter().map(|r| r.unread as u64))
                    .sum(),
            ),
            Response::Stable { .. } | Response::Progress { .. } => None,
        };
        Ok((serde_json::to_string(&response)?, unread))
    }

    #[cfg(test)]
    pub(crate) fn state(&self, peer: &str, limit: usize, group: &str) -> Result<Value> {
        self.view(peer, limit, group, "")
    }
    #[cfg(test)]
    pub(crate) fn view(&self, peer: &str, limit: usize, group: &str, room: &str) -> Result<Value> {
        let response =
            self.screen(&json!({"peer":peer,"limit":limit,"group":group,"room":room}))?;
        Ok(serde_json::to_value(response)?)
    }

    pub(super) fn screen(&self, request: &Value) -> Result<Response> {
        let room = request["room"].as_str().unwrap_or_default();
        let key = |field: &str| {
            if room.is_empty() {
                request[field].as_str().unwrap_or_default()
            } else {
                ""
            }
        };
        let (peer, group) = (key("peer"), key("group"));
        let limit = request["limit"].as_u64().unwrap_or(100).clamp(1, 2000) as usize;
        let since = request["since"].as_str();
        let net = self.0.network.lock().clone();
        let links = if let Some(net) = net {
            let (contacts, members) = net.view_links();
            Links {
                contacts,
                members,
                info: net.info(),
            }
        } else {
            Links::default()
        };
        let db = self.0.db.lock();
        let transfers = Transfers::capture(&self.0.jobs.lock(), room, Instant::now());
        let stamp = Stamp {
            peer: peer.into(),
            group: group.into(),
            room: room.into(),
            limit,
            links,
            progress_only: request["progressOnly"] == true,
            history_delta: request["historyDelta"] == true,
            roster_delta: request["rosterDelta"] == true,
            changes: db.0.total_changes(),
            external: db
                .0
                .prepare_cached("PRAGMA data_version")?
                .query_row([], |r| r.get(0))?,
        };
        if let Some(revision) = since.filter(|x| !x.is_empty()) {
            let mut cache = self.0.view_cache.lock();
            if revision.parse::<u64>().ok() == Some(cache.version)
                && cache.last.as_ref() == Some(&stamp)
            {
                if cache.transfers == transfers {
                    return Ok(Response::Stable {
                        unchanged: true,
                        revision: revision.into(),
                    });
                }
                if stamp.progress_only && cache.transfers.same_jobs(&transfers) {
                    let updates = cache
                        .watches
                        .0
                        .iter()
                        .filter_map(|watch| {
                            let new = watch.reading(&transfers);
                            (new != watch.reading(&cache.transfers)).then_some(new)
                        })
                        .collect();
                    // Les lignes modifiées dans la WebView ne correspondent
                    // plus aux empreintes de la dernière vue complète.
                    cache.history.hashes.clear();
                    cache.transfers = transfers;
                    cache.version = cache.version.wrapping_add(1);
                    return Ok(Response::Progress {
                        transfers: updates,
                        revision: cache.version.to_string(),
                    });
                }
            }
        }
        let (name, internet) = db.profile()?;
        let default = db.destination("", "", &self.0.downloads)?;
        let destination = db.destination(peer, room, &default.path)?;
        let mut contacts = db.contacts()?;
        let groups = db.groups()?;
        let mut watches = Watches::default();
        let broadcasts = self.broadcasts(&db, group, &transfers, &mut watches)?;
        let id = self.id();
        let mut rooms = db.room_list(&id, &stamp.links)?;
        let photos = self.visible_photos(&db, &id)?;
        let mut messages =
            if !room.is_empty() && rooms.iter().any(|r| r.id == room && r.kind != "invited") {
                db.room_history(room, limit + 1)?
            } else {
                db.messages(peer, limit + 1)?
            };
        #[cfg(target_os = "android")]
        crate::android_saves::annotate(&db, &mut messages)?;
        drop(db);
        let more = messages.len() > limit;
        messages.truncate(limit);
        messages.reverse();
        for (index, m) in messages.iter_mut().enumerate() {
            if let Some(size) = m.file.as_ref().map(|meta| meta.size) {
                transfers.decorate(m, size);
                if m.status == "paused" && !transfers.direct.contains_key(&m.token) {
                    m.progress = self.partial_progress(&m.token);
                }
                if stamp.progress_only {
                    watches.message(index, m, size, &transfers);
                }
            }
        }
        for c in &mut contacts {
            c.route = route(&stamp.links.contacts, &c.id);
        }
        let (relay, mdns, lan, mut nearby) = stamp.links.info.clone();
        if !nearby.is_empty() {
            let ids: HashSet<_> = contacts.iter().map(|c| c.id.as_str()).collect();
            nearby.retain(|p| !ids.contains(p.as_str()));
        }
        let mut reuse = None;
        let revision = since.map(|since| {
            let mut cache = self.0.view_cache.lock();
            let current = since.parse::<u64>().ok() == Some(cache.version);
            // Les salons peuvent changer d’ordre. Identifier chaque liste par son
            // salon et inclure les routes dans son empreinte, même hors discussion.
            if stamp.roster_delta {
                let mut next = HashMap::with_capacity(rooms.len());
                for room in &mut rooms {
                    let hash = cache.history.seed.hash_one(&room.members);
                    if current && cache.rosters.get(&room.id) == Some(&hash) {
                        room.members = None;
                    }
                    next.insert(room.id.clone(), hash);
                }
                cache.rosters = next;
            } else {
                cache.rosters.clear();
            }
            if stamp.history_delta {
                let compatible = current
                    && cache
                        .last
                        .as_ref()
                        .is_some_and(|last| stamp.same_history(last));
                reuse = cache.history.update(&messages, compatible);
                if let Some(prefix) = &reuse {
                    messages.drain(..prefix.count);
                }
            } else {
                cache.history.hashes.clear();
            }
            cache.version = cache.version.wrapping_add(1);
            cache.last = Some(stamp);
            cache.transfers = transfers;
            cache.watches = watches;
            cache.version.to_string()
        });
        Ok(Response::Full(Box::new(Screen {
            photos,
            me: Profile {
                version: env!("CARGO_PKG_VERSION"),
                id,
                name,
                internet,
                relay,
                mdns,
                lan,
                downloads: default.path,
                downloads_custom: default.custom,
            },
            destination,
            contacts,
            messages,
            reuse,
            groups,
            broadcasts,
            rooms,
            more,
            nearby,
            room: room.into(),
            group: group.into(),
            peer: peer.into(),
            revision,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    async fn fixture() -> Result<(tempfile::TempDir, App)> {
        let dir = tempfile::tempdir()?;
        let app = App::open(dir.path().into(), dir.path().join("test")).await?;
        app.0.db.lock().0.execute(
            "INSERT INTO contacts(id,name,kind,ts) VALUES('alice','Alice','friend',0)",
            [],
        )?;
        Ok((dir, app))
    }

    fn poll(app: &App, request: &mut Value, expected: Option<u64>) -> Result<Value> {
        let (encoded, count) = app.state_json(request)?;
        assert_eq!(count, expected);
        let value: Value = serde_json::from_str(&encoded)?;
        assert_eq!(value["unchanged"] == true, count.is_none());
        assert!(value["revision"].is_string());
        if count.is_none() {
            assert_eq!(value["revision"], request["since"]);
            assert!(encoded.len() < 64);
        }
        request["since"] = value["revision"].clone();
        Ok(value)
    }

    #[tokio::test]
    async fn refresh_tracks_view_identity_and_forced_reload() -> Result<()> {
        let (_dir, app) = fixture().await?;
        let mut req = json!({"cmd":"state","peer":"alice"});
        let normal = app.command(req.clone()).await?;
        assert_eq!(app.state_json(&req)?.0.parse::<Value>()?, normal);
        req["since"] = json!("");
        let mut first = poll(&app, &mut req, Some(0))?;
        first.as_object_mut().unwrap().remove("revision");
        assert_eq!(first, normal);
        poll(&app, &mut req, None)?;
        for (field, val) in [
            ("since", json!("")),
            ("limit", json!(200)),
            ("peer", json!("")),
            ("group", json!("travail")),
            ("room", json!("bureau")),
            ("room", json!("amis")),
        ] {
            req[field] = val;
            poll(&app, &mut req, Some(0))?;
            poll(&app, &mut req, None)?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn roster_delta_tracks_room_identity_changes_and_revision() -> Result<()> {
        let (_dir, app) = fixture().await?;
        app.0.db.lock().0.execute_batch(
            "INSERT INTO rooms VALUES ('a','moi','Amis','owner','epoch',1),
                                      ('b','moi','Travail','owner','epoch',2);
             INSERT INTO room_members VALUES ('a','alice','Alice','joined','epoch',0),
                                             ('b','moi','Moi','owner','',0);",
        )?;
        let mut req = json!({"cmd":"state","since":"","rosterDelta":true});
        let first = poll(&app, &mut req, Some(0))?;
        assert_eq!(first["rooms"][1]["members"][0]["id"], "alice");
        let mut stale = req.clone();
        app.0.db.lock().0.execute_batch(
            "UPDATE rooms SET ts=3 WHERE id='a';
             UPDATE room_members SET name='Alicia' WHERE room='a';",
        )?;
        let changed = poll(&app, &mut req, Some(0))?;
        assert_eq!(changed["rooms"][0]["members"][0]["name"], "Alicia");
        assert!(changed["rooms"][1].get("members").is_none());
        app.0
            .db
            .lock()
            .0
            .execute("DELETE FROM room_members WHERE room='a'", [])?;
        let empty = poll(&app, &mut req, Some(0))?;
        assert_eq!(empty["rooms"][0]["members"], json!([]));
        assert!(empty["rooms"][1].get("members").is_none());
        let reload = poll(&app, &mut stale, Some(0))?;
        assert_eq!(reload["rooms"][1]["members"], first["rooms"][0]["members"]);
        stale["rosterDelta"] = json!(false);
        let full = poll(&app, &mut stale, Some(0))?;
        assert_eq!(full["rooms"], reload["rooms"]);
        app.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn hidden_window_keeps_unread_count_and_visible_revision() -> Result<()> {
        let (_dir, app) = fixture().await?;
        let hidden = json!({"cmd":"state","unreadOnly":true});
        assert_eq!(app.state_json(&hidden)?.1, Some(0));
        {
            let db = app.0.db.lock();
            db.insert("alice", &uid(), false, "coucou", None, None)?;
            db.0.execute_batch(
                "
                INSERT INTO rooms VALUES('a','c','Invitation','invited','e',1);
                INSERT INTO rooms VALUES('b','c','Groupe','joined','e',1);
                INSERT INTO room_posts(room,id,token,mine,author,name,ts,text,status,unread)
                VALUES('b','m','k',0,'c','C',1,'Salut','received',1);",
            )?;
        }
        let mut req = json!({"cmd":"state","peer":"alice","since":"","historyDelta":true});
        poll(&app, &mut req, Some(3))?;
        let (data, count) = app.state_json(&hidden)?;
        assert_eq!(count, Some(3));
        assert_eq!(data, r#"{"unchanged":true}"#);
        poll(&app, &mut req, None)?;
        Ok(())
    }

    #[tokio::test]
    async fn history_delta_only_reuses_exact_visible_rows_at_the_requested_revision() -> Result<()>
    {
        let (dir, app) = fixture().await?;
        let mut req = json!({"cmd":"state","peer":"alice","since":"","limit":3,
            "historyDelta":true,"progressOnly":true});
        let insert = |text| {
            app.0
                .db
                .lock()
                .insert("alice", &uid(), true, text, None, None)
        };
        insert("premier")?;
        insert("deuxième")?;
        let first = poll(&app, &mut req, Some(0))?;
        assert!(first.get("reuse").is_none());
        let stale = req.clone();
        insert("voici le troisième")?;
        let append = poll(&app, &mut req, Some(0))?;
        assert_eq!(append["reuse"], json!({"from":0,"count":2}));
        assert_eq!(append["messages"].as_array().unwrap().len(), 1);
        assert_eq!(append["messages"][0]["text"], "voici le troisième");
        insert("quatrième")?;
        let shift = poll(&app, &mut req, Some(0))?;
        assert_eq!(shift["reuse"], json!({"from":1,"count":2}));
        assert_eq!(shift["messages"][0]["text"], "quatrième");
        // Une correction d'une ligne de même identifiant invalide tout le suffixe.
        let db = Connection::open(dir.path().join("filiroh.sqlite3"))?;
        db.execute(
            "UPDATE messages SET status='failed' WHERE text='voici le troisième'",
            [],
        )?;
        let edit = poll(&app, &mut req, Some(0))?;
        assert_eq!(edit["reuse"], json!({"from":0,"count":1}));
        assert_eq!(edit["messages"][0]["status"], "failed");
        assert_eq!(edit["messages"].as_array().unwrap().len(), 2);
        let full = app.command(stale).await?;
        assert!(full.get("reuse").is_none());
        assert_eq!(full["messages"].as_array().unwrap().len(), 3);
        req["since"] = full["revision"].clone();
        req["historyDelta"] = json!(false);
        let old_client = app.command(req).await?;
        assert!(old_client.get("reuse").is_none());
        assert_eq!(old_client["messages"], full["messages"]);
        Ok(())
    }

    #[tokio::test]
    async fn refresh_tracks_sends_read_receipts_and_external_writes() -> Result<()> {
        let (dir, app) = fixture().await?;
        let mut req = json!({"cmd":"state","peer":"alice","since":"","limit":1});
        poll(&app, &mut req, Some(0))?;
        app.0
            .db
            .lock()
            .insert("alice", &uid(), false, "coucou", None, None)?;
        let inbox = poll(&app, &mut req, Some(1))?;
        assert_eq!(inbox["messages"][0]["text"], "coucou");
        poll(&app, &mut req, None)?;
        app.command(json!({"cmd":"read","peer":"alice"})).await?;
        poll(&app, &mut req, Some(0))?;
        app.command(json!({"cmd":"send","peer":"alice","text":"salut"}))
            .await?;
        let replied = poll(&app, &mut req, Some(0))?;
        assert_eq!(replied["more"], true);
        assert_eq!(replied["messages"][0]["text"], "salut");
        poll(&app, &mut req, None)?;
        let db = Connection::open(dir.path().join("filiroh.sqlite3"))?;
        db.execute("UPDATE contacts SET name='Lise'", [])?;
        assert_eq!(
            poll(&app, &mut req, Some(0))?["contacts"][0]["name"],
            "Lise"
        );
        poll(&app, &mut req, None)?;
        Ok(())
    }

    #[tokio::test]
    async fn simultaneous_downloads_room_uploads_and_relays_have_separate_rates() -> Result<()> {
        let (_dir, app) = fixture().await?;
        let file = files::Meta {
            name: "test.txt".into(),
            size: 4096,
            hash: "0".repeat(64),
        };
        let id = uid();
        let room = uid();
        let token = app
            .0
            .db
            .lock()
            .insert("alice", &id, false, "", Some(&file), None)?;
        let mut message = app.0.db.lock().message("alice", &id)?;
        let now = Instant::now();
        let sample = |job: transfer::Job, n: u64| {
            job.rate.lock().record(now - Duration::from_secs(1), 100);
            job.rate.lock().record(now, n);
            job.bytes.store(n, Relaxed);
        };
        sample(app.job("alice", &token, false)?, 600);
        for (peer, n) in [("a", 400), ("b", 800)] {
            let key = format!("room:{room}:{id}:{peer}:{}", uid());
            sample(app.job(peer, &key, true)?, n);
        }
        let transfers = Transfers::capture(&app.0.jobs.lock(), &room, now);
        message.status = "transferring".into();
        transfers.decorate(&mut message, file.size);
        assert_eq!(message.progress, 600);
        assert_eq!(message.bytes_per_second, Some(500));
        assert_eq!(message.relay_bytes_per_second, Some(1000));

        app.finish_job(&token);
        let outgoing = Transfers::capture(&app.0.jobs.lock(), &room, now);
        let mut sender = app.0.db.lock().message("alice", &id)?;
        sender.mine = true;
        sender.status = "offered".into();
        outgoing.decorate(&mut sender, file.size);
        assert_eq!(sender.status, "transferring");
        assert_eq!(sender.streams, Some(2));
        assert_eq!(sender.progress, 600);
        assert_eq!(sender.bytes_per_second, Some(1000));
        assert_eq!(sender.relay_bytes_per_second, None);

        sample(app.job("alice", &token, true)?, 1024);
        let direct = Transfers::capture(&app.0.jobs.lock(), "other", now);
        assert!(direct.outgoing.is_empty());
        let mut status = String::from("offered");
        assert_eq!(
            direct.progress(&token, &mut status, file.size),
            (1024, Some(924))
        );
        assert_eq!(status, "transferring");
        assert_eq!(direct.progress(&token, &mut status, 1024), (1024, None));
        Ok(())
    }

    #[tokio::test]
    async fn progress_patches_track_private_rows_and_broadcast_recipients() -> Result<()> {
        let (_dir, app) = fixture().await?;
        let token = uid();
        {
            let db = app.0.db.lock();
            db.0.execute(
                "INSERT INTO messages(peer,id,token,mine,ts,filename,size,hash,status)
                VALUES ('alice','1',?,1,1,'Photos.zip',4096,'test','offered')",
                [&token],
            )?;
            db.0.execute(
                "INSERT INTO contact_groups VALUES('g',NULL,'Amis','amis')",
                [],
            )?;
            db.0.execute(
                "INSERT INTO group_deliveries VALUES(?,'g','batch')",
                [&token],
            )?;
        }
        let job = app.job("alice", &token, true)?;
        let mut req = json!({"cmd":"state","peer":"alice","since":"","progressOnly":true});
        let first = poll(&app, &mut req, Some(0))?;
        assert_eq!(first["messages"][0]["status"], "transferring");
        let old = req.clone();
        job.transferred(0);
        job.transferred(1024);
        let (encoded, count) = app.state_json(&req)?;
        assert_eq!(count, None);
        assert!(!encoded.contains(&token));
        let patch: Value = serde_json::from_str(&encoded)?;
        assert_eq!(patch["transfers"][0]["index"], 0);
        assert_eq!(patch["transfers"][0]["progress"], 1024);
        assert!(patch["transfers"][0].get("delivery").is_none());
        assert!(
            app.state_json(&old)?.1.is_some(),
            "une révision périmée impose une vue complète"
        );
        req["group"] = json!("g");
        req["peer"] = json!("");
        let full = poll(&app, &mut req, Some(0))?;
        assert_eq!(full["broadcasts"][0]["deliveries"][0]["progress"], 1024);
        job.transferred(2024);
        let patch = app.command(req.clone()).await?;
        assert_eq!(patch["transfers"][0]["delivery"], 0);
        assert_eq!(patch["transfers"][0]["progress"], 2024);
        req["since"] = patch["revision"].clone();
        app.finish_job(&token);
        let stopped = poll(&app, &mut req, Some(0))?;
        assert_eq!(
            stopped["broadcasts"][0]["deliveries"][0]["status"],
            "offered"
        );
        Ok(())
    }

    #[tokio::test]
    async fn room_progress_does_not_reload_history_or_hide_new_posts() -> Result<()> {
        let (_dir, app) = fixture().await?;
        let post = uid();
        let room = uid();
        let key = format!("room:{room}:{post}:alice:{}", uid());
        {
            let db = app.0.db.lock();
            db.0.execute(
                "INSERT INTO rooms VALUES(?,'moi','Amis','owner','epoch',0)",
                [&room],
            )?;
            db.0.execute(
                "WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<1999)
                INSERT INTO room_posts(room,id,token,mine,author,name,seq,ts,text,status)
                SELECT ?,printf('%032x',i),printf('%032x',i),0,'alice','Alice',i,i,
                printf('Message %d %0256d',i,0),'received' FROM seq",
                [&room],
            )?;
            db.0.execute("INSERT INTO room_posts(room,id,token,mine,author,name,seq,ts,text,filename,size,hash,status)
                VALUES(?,?,?,1,'moi','Moi',2000,2000,'','Été.zip',1000000,'test','offered')",params![room,post,uid()])?;
        }
        let job = app.job("alice", &key, true)?;
        let mut req =
            json!({"cmd":"state","room":room,"since":"","limit":2000,"progressOnly":true});
        let (encoded, _) = app.state_json(&req)?;
        let full: Value = serde_json::from_str(&encoded)?;
        assert_eq!(full["messages"][1999]["streams"], 1);
        req["since"] = full["revision"].clone();
        for done in 1..=4 {
            job.bytes.store(done, Relaxed);
            let (reply, unread) = app.state_json(&req)?;
            assert!(unread.is_none() && reply.len() < 256 && !reply.contains("Été.zip"));
            let patch: Value = serde_json::from_str(&reply)?;
            assert_eq!(patch["transfers"][0]["index"], 1999);
            assert_eq!(patch["transfers"][0]["progress"], done);
            req["since"] = patch["revision"].clone();
        }
        let second = format!("room:{room}:{post}:bob:{}", uid());
        let other = app.job("bob", &second, true)?;
        other.bytes.store(10, Relaxed);
        let two = poll(&app, &mut req, Some(0))?;
        assert_eq!(two["messages"][1999]["streams"], 2);
        assert_eq!(two["messages"][1999]["progress"], 7);
        app.0.db.lock().0.execute(
            "INSERT INTO room_posts(room,id,token,mine,author,name,seq,ts,text,status)
            VALUES(?,?,?,0,'alice','Alice',2001,2001,'Bien reçu','received')",
            params![room, uid(), uid()],
        )?;
        job.bytes.store(200, Relaxed);
        let changed = poll(&app, &mut req, Some(0))?;
        assert_eq!(changed["messages"][1999]["text"], "Bien reçu");
        assert_eq!(changed["messages"][1998]["progress"], 105);
        Ok(())
    }

    #[tokio::test]
    async fn transfer_updates_without_sql_writes() -> Result<()> {
        let (_dir, app) = fixture().await?;
        let file = files::Meta {
            name: "test.txt".into(),
            size: 78,
            hash: "0".repeat(64),
        };
        let token = app
            .0
            .db
            .lock()
            .insert("alice", &uid(), false, "", Some(&file), None)?;
        let mut req = json!({"cmd":"state","peer":"alice","since":""});
        poll(&app, &mut req, Some(1))?;
        let job = app.job("alice", &token, false)?;
        job.bytes.store(15, Relaxed);
        let snap = poll(&app, &mut req, Some(1))?;
        assert_eq!(snap["messages"][0]["progress"], 15);
        assert_eq!(snap["messages"][0]["file"]["size"], 78);
        poll(&app, &mut req, None)?;
        job.bytes.store(77, Relaxed);
        assert_eq!(
            poll(&app, &mut req, Some(1))?["messages"][0]["progress"],
            77
        );
        app.finish_job(&token);
        assert_eq!(poll(&app, &mut req, Some(1))?["messages"][0]["progress"], 0);
        poll(&app, &mut req, None)?;
        Ok(())
    }
}
