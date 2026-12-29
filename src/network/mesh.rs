//! Connexions entre membres admis. Le protocole négocié par Iroh sépare
//! ces connexions des liens privés, y compris entre deux amis.
use super::*;

pub(super) const ALPN: &[u8] = b"filiroh/mesh/1";
const PARALLEL_DIALS: usize = 12;

pub(super) struct Mesh {
    pub(super) links: Mutex<HashMap<String, Link>>,
    schedule: Mutex<HashMap<String, Probe>>,
    dials: Arc<Semaphore>,
}

struct Probe {
    next: Instant,
    busy: bool,
    online: bool,
    failures: u8,
}

impl Mesh {
    pub(super) fn new() -> Self {
        Self {
            links: Mutex::default(),
            schedule: Mutex::default(),
            dials: Arc::new(Semaphore::new(PARALLEL_DIALS)),
        }
    }

    pub(super) fn discovered(&self, peer: &str) {
        if let Some(probe) = self.schedule.lock().get_mut(peer)
            && !probe.online
            && probe.failures > 0
        {
            // Une adresse mDNS actualisée permet de réessayer après redémarrage.
            probe.next = Instant::now();
        }
    }
}

impl Network {
    pub(crate) fn mesh_connection(&self, peer: &str) -> Option<Connection> {
        Self::live(&self.0.mesh.links, peer)
    }

    #[cfg(test)]
    pub(crate) fn mesh_route(&self, peer: &str) -> &'static str {
        self.mesh_connection(peer)
            .as_ref()
            .map_or("offline", Self::selected_path)
    }

    pub(super) async fn accept_mesh(
        &self,
        app: App,
        conn: Connection,
        mut tx: SendStream,
        mut rx: RecvStream,
    ) {
        let peer = conn.remote_id().to_string();
        if !matches!(wire::receive(&mut rx).await, Ok(Request::MeshHello))
            || self.0.stop.is_cancelled()
            || !app.mesh_allowed(&peer)
        {
            conn.close(0u8.into(), b"no membership");
            return;
        }
        if wire::reply(&mut tx, Reply::Ok).await.is_ok() && tx.finish().is_ok() {
            self.attach(app, conn, false, false);
        }
    }

    pub(super) async fn handle_mesh(
        app: &App,
        peer: &str,
        req: Request,
        mut tx: SendStream,
        rx: RecvStream,
    ) -> Result<()> {
        // L'admission et l'autorisation propre au salon sont toutes les deux
        // vérifiées à chaque demande, même sur une connexion déjà ouverte.
        let reply = if !app.mesh_allowed(peer) {
            Reply::Denied
        } else {
            match req {
                Request::MeshHello => Reply::Ok,
                Request::MeshPhoto { photo_hash } => app
                    .photo_update(peer, &photo_hash)
                    .map_or(Reply::Ok, Reply::Photo),
                Request::Mesh(packet) => app
                    .receive_mesh(peer, packet)
                    .map(|()| Reply::Ok)
                    .unwrap_or(Reply::Denied),
                Request::RoomFetch { room, id } => {
                    return app.serve_room(peer, &room, &id, tx, rx).await;
                }
                _ => Reply::Denied,
            }
        };
        wire::reply(&mut tx, reply).await?;
        tx.finish()?;
        Ok(())
    }

    pub(super) async fn sync_mesh(&self, app: App) {
        let mut plan = Plan::new();
        loop {
            if plan.ready(self, &app, App::mesh_peers) {
                plan.next = self.schedule_members(&app, &plan.rows);
            }
            tokio::select! {
                _ = self.0.rooms_ready.notified() => (),
                _ = sleep(TICK) => (),
            }
        }
    }

    fn schedule_members(&self, app: &App, peers: &[(String, Option<i64>)]) -> Instant {
        let mesh = &self.0.mesh;
        // mesh_peers est déjà ordonné par identifiant.
        let active = |id: &str| peers.binary_search_by(|(p, _)| p.as_str().cmp(id)).is_ok();
        let mut links = mesh.links.lock();
        links.retain(|id, link| {
            if active(id) {
                return true;
            }
            link.conn.close(0u8.into(), b"left");
            false
        });
        let now = Instant::now();
        let wall_time = crate::now();
        let mut check = now + HEARTBEAT;
        let me = self.0.ep.id().to_string();
        let mut schedule = mesh.schedule.lock();
        schedule.retain(|id, probe| probe.busy || active(id));
        let mut ready = Vec::new();
        for (peer, retry) in peers {
            let connected = links
                .get(peer)
                .is_some_and(|l| l.conn.close_reason().is_none());
            let probe = if let Some(p) = schedule.get(peer) {
                p
            } else {
                schedule.entry(peer.clone()).or_insert_with(|| Probe {
                    // L'identifiant le plus petit initie normalement la connexion.
                    // L'autre pair peut tout de même la rétablir si nécessaire.
                    next: now
                        + if peer < &me {
                            Duration::from_millis(950)
                        } else {
                            Duration::ZERO
                        },
                    busy: false,
                    online: false,
                    failures: 0,
                })
            };
            if probe.busy {
                continue;
            }
            let pending = retry.is_some_and(|t| t <= wall_time);
            let due = now >= probe.next || connected != probe.online;
            if due || (connected && pending && probe.failures == 0) {
                ready.push((probe.next, peer, connected, due, pending));
            } else {
                check = check.min(probe.next);
                if connected
                    && probe.failures == 0
                    && let Some(t) = retry
                    && *t > wall_time
                {
                    let delay = t.saturating_sub(wall_time) as u64;
                    check = check.min(now + Duration::from_millis(delay).min(HEARTBEAT));
                }
            }
        }
        drop(links);
        // On traite d'abord les anciennes tentatives pour ne jamais laisser
        // les mêmes membres hors ligne accaparer les connexions disponibles.
        if ready.len() > mesh.dials.available_permits() {
            ready.sort_unstable_by_key(|r| r.0);
        }
        let mut launched = 0;
        for (_, peer, connected, due, pending) in ready {
            let permit = if connected {
                None
            } else {
                if launched >= PARALLEL_DIALS {
                    check = now;
                    continue;
                }
                let Ok(slot) = mesh.dials.clone().try_acquire_owned() else {
                    check = now;
                    continue;
                };
                launched += 1;
                Some(slot)
            };
            schedule.get_mut(peer).unwrap().busy = true;
            let peer = peer.clone();
            let app = app.clone();
            let net = self.clone();
            tokio::spawn(async move {
                let result = tokio::select! {
                    _=net.0.stop.cancelled()=>return,
                    result=net.sync_member(&app,&peer,due,pending,permit)=>result,
                };
                let online = net.mesh_connection(&peer).is_some();
                if let Some(p) = net.0.mesh.schedule.lock().get_mut(&peer) {
                    p.busy = false;
                    p.online = online;
                    if result.is_ok() {
                        p.failures = 0;
                        if due {
                            p.next = Instant::now() + HEARTBEAT;
                        }
                    } else {
                        p.failures = (p.failures + 1).min(5);
                        p.next = Instant::now() + Duration::from_secs(1 << (p.failures - 1));
                    }
                }
                net.0.changes.fetch_add(1, Relaxed);
            });
        }
        check
    }

    async fn mesh_hello(conn: &Connection) -> Result<()> {
        if !matches!(
            wire::call(conn, Request::MeshHello).await,
            Ok((Reply::Ok, _, _))
        ) {
            conn.close(0u8.into(), b"unavailable");
            bail!("Connexion entre membres indisponible.");
        }
        Ok(())
    }

    // Un sondage conditionnel remplace le MeshHello périodique dès que
    // l'admission est faite. Un ancien client ferme uniquement ce flux
    // inconnu. Conserver alors MeshHello, même sur la connexion courante.
    async fn poll_member_photo(&self, app: &App, peer: &str, conn: &Connection) -> bool {
        let retry = self
            .0
            .mesh
            .links
            .lock()
            .get(peer)
            .and_then(|l| l.retry_photo);
        if retry.is_some_and(|t| t > Instant::now())
            || (self.connection(peer).is_some() && app.0.db.lock().friend(peer).is_ok())
        {
            return false;
        }
        let Ok(photo_hash) = app.photo_hash(peer) else {
            return false;
        };
        match wire::call(conn, Request::MeshPhoto { photo_hash }).await {
            Ok((Reply::Ok, _, _)) => true,
            Ok((Reply::Photo(data), _, _)) => {
                let _ = app.save_remote_photo(peer, &data);
                true
            }
            _ => {
                // Ne pas multiplier les tentatives sur un pair 0.5.1. Une
                // reconnexion crée un nouveau lien, sans délai hérité.
                if let Some(link) = self.0.mesh.links.lock().get_mut(peer)
                    && link.conn.stable_id() == conn.stable_id()
                {
                    link.retry_photo = Some(Instant::now() + Duration::from_secs(90));
                }
                false
            }
        }
    }

    async fn sync_member(
        &self,
        app: &App,
        peer: &str,
        due: bool,
        pending: bool,
        permit: Option<tokio::sync::OwnedSemaphorePermit>,
    ) -> Result<()> {
        if !app.mesh_allowed(peer) {
            if let Some(link) = self.0.mesh.links.lock().remove(peer) {
                link.conn.close(0u8.into(), b"left");
            }
            bail!("Aucune discussion commune.");
        }
        let existing = self.mesh_connection(peer);
        let fresh = existing.is_none();
        let conn = if let Some(c) = existing {
            c
        } else {
            ensure!(permit.is_some(), "Connexion fermée.");
            // Une adresse locale saisie manuellement reste utile quand deux
            // participants sont déjà amis et que le Wi-Fi bloque le multicast.
            let addr: Option<String> = {
                let db = app.0.db.lock();
                db.0.prepare_cached("SELECT addr FROM contacts WHERE id=? AND kind='friend'")?
                    .query_row([peer], |r| r.get(0))
                    .ok()
                    .flatten()
            };
            self.dial(peer, addr.as_deref(), ALPN).await?
        };
        if fresh {
            Self::mesh_hello(&conn).await?;
            self.attach(app.clone(), conn.clone(), true, false);
        }
        drop(permit);
        let conn = self.mesh_connection(peer).context("Membre hors ligne.")?;
        if fresh || due {
            let responded = self.poll_member_photo(app, peer, &conn).await;
            if !fresh && !responded {
                Self::mesh_hello(&conn).await?;
            }
        }
        if !pending {
            return Ok(());
        }
        for _ in 0..32 {
            let Some((number, packet)) = app.next_mesh(peer)? else {
                break;
            };
            let (reply, _, _) = wire::call(&conn, Request::Mesh(packet)).await?;
            let accepted = matches!(reply, Reply::Ok);
            app.mesh_ack(number, accepted)?;
            ensure!(accepted, "Envoi entre membres refusé.");
        }
        Ok(())
    }
}
