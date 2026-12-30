use crate::{
    App, local_ip,
    wire::{self, ALPN, Reply, Request},
};
use anyhow::{Context, Result, bail, ensure};
use futures_lite::StreamExt;
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, SecretKey, TransportAddr, Watcher,
    address_lookup::{AddrFilter, AddressLookup},
    endpoint::{
        BindOpts, Connection, IncomingAddr, QuicTransportConfig, RecvStream, SendStream, presets,
    },
};
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use parking_lot::Mutex;
use rusqlite::params;
use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{Notify, Semaphore},
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;

mod mesh;

#[derive(Clone)]
pub struct Network(Arc<Router>);

struct Router {
    ep: Endpoint,
    interfaces: Vec<(IpAddr, u8)>,
    internet: bool,
    mdns: Option<MdnsAddressLookup>,
    nearby: Mutex<HashMap<String, EndpointAddr>>,
    links: Mutex<HashMap<String, Link>>,
    mesh: mesh::Mesh,
    busy: Mutex<HashSet<String>>,
    next: Mutex<HashMap<String, Instant>>,
    changes: AtomicU64,
    contacts_ready: Notify,
    rooms_ready: Notify,
    stop: CancellationToken,
    incoming: Arc<Semaphore>,
    streams: Arc<Semaphore>,
}

struct Link {
    conn: Connection,
    preferred: bool,
    rooms: bool,
    // Sur un lien de discussion ancien, conserver les sondages MeshHello.
    retry_photo: Option<Instant>,
}

type Routes = Vec<(String, &'static str)>;

const TICK: Duration = Duration::from_millis(330);
const HEARTBEAT: Duration = Duration::from_secs(8);

/// Une liste par boucle et par instance réseau. Les écritures SQLite
/// invalident les listes, les mouvements des liens réveillent uniquement
/// l'ordonnanceur. L'authentification est refaite au moment de l'envoi.
struct Plan<T> {
    rows: Vec<T>,
    writes: Option<u64>,
    links: u64,
    expires: Instant,
    next: Instant,
}

impl<T> Plan<T> {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            rows: Vec::new(),
            writes: None,
            links: 0,
            expires: now,
            next: now,
        }
    }

    fn ready(&mut self, net: &Network, app: &App, load: fn(&App) -> Result<Vec<T>>) -> bool {
        let now = Instant::now();
        let links = net.0.changes.load(Relaxed);
        let writes = app.0.db.lock().0.total_changes();
        if self.writes != Some(writes) || now >= self.expires {
            let Ok(rows) = load(app) else {
                return false;
            };
            self.rows = rows;
            self.writes = Some(writes);
            self.expires = now + Duration::from_secs(30);
        } else if self.links == links && now < self.next {
            return false;
        }
        self.links = links;
        true
    }
}

#[derive(Clone)]
struct ContactSync {
    id: String,
    addr: Option<String>,
    direct: bool,
    rooms: bool,
}

// Sur Android, le réseau mobile et le Wi-Fi peuvent annoncer le même
// sous-réseau privé. Deux liaisons identiques rendent le choix de l'adresse
// source ambigu pour Iroh. Garder le Wi-Fi pour ce préfixe et les autres
// réseaux distincts (Ethernet, point d'accès, …).
#[cfg(any(target_os = "android", test))]
fn prioritize_wifi(all: &mut Vec<(IpAddr, u8)>, wifi: &[(IpAddr, u8)]) {
    if wifi.is_empty() {
        return;
    }
    all.retain(|pair| {
        wifi.contains(pair)
            || !wifi.iter().any(|&(address, prefix)| {
                prefix == pair.1
                    && ipnet::IpNet::new(address, prefix).is_ok_and(|net| net.contains(&pair.0))
            })
    });
}

fn changed_interfaces(previous: &[(IpAddr, u8)], new: &[(IpAddr, u8)], busy: bool) -> bool {
    // Une carte ajoutée peut attendre la fin d'un transfert. Si une adresse
    // ou un préfixe disparaît, arrêter immédiatement de l'utiliser.
    previous != new && (!busy || previous.iter().any(|pair| !new.contains(pair)))
}

impl Network {
    fn interfaces() -> Result<Vec<(IpAddr, u8)>> {
        let mut all = Vec::new();
        #[cfg(windows)]
        for nic in ipconfig::get_adapters()? {
            if nic.oper_status() != ipconfig::OperStatus::IfOperStatusUp {
                continue;
            }
            for &ip in nic.ip_addresses() {
                if ip.is_loopback()
                    || !local_ip(ip)
                    || matches!(ip, IpAddr::V6(v) if v.is_unicast_link_local())
                {
                    continue;
                }
                let bits = if ip.is_ipv4() { 32 } else { 128 };
                let prefix = nic
                    .prefixes()
                    .iter()
                    .filter(|(_, n)| *n > 0 && *n < bits)
                    .filter_map(|(base, n)| ipnet::IpNet::new(*base, *n as u8).ok())
                    .filter(|net| net.contains(&ip))
                    .map(|net| net.prefix_len())
                    .max()
                    .unwrap_or(if bits == 32 { 24 } else { 64 });
                all.push((ip, prefix));
            }
        }
        #[cfg(target_os = "android")]
        let mut wifi = Vec::new();
        #[cfg(target_os = "android")]
        for nic in if_addrs::get_if_addrs()? {
            let ip = nic.ip();
            if !nic.is_oper_up()
                || ip.is_loopback()
                || !local_ip(ip)
                || matches!(ip, IpAddr::V6(v) if v.is_unicast_link_local())
            {
                continue;
            }
            let prefix = match nic.addr {
                if_addrs::IfAddr::V4(a) => a.prefixlen,
                if_addrs::IfAddr::V6(a) => a.prefixlen,
            };
            if prefix > 0 {
                if nic.name.starts_with("wlan") || nic.name.starts_with("wifi") {
                    wifi.push((ip, prefix));
                }
                all.push((ip, prefix));
            }
        }
        #[cfg(target_os = "android")]
        prioritize_wifi(&mut all, &wifi);
        if all.is_empty() {
            all.push((IpAddr::from([127, 0, 0, 1]), 8));
        }
        all.sort();
        all.dedup();
        Ok(all)
    }

    pub fn needs_rebind(&self, busy: bool) -> bool {
        !self.internet()
            && Self::interfaces()
                .is_ok_and(|new| changed_interfaces(&self.0.interfaces, &new, busy))
    }
    pub async fn bind(key: SecretKey, internet: bool) -> Result<Self> {
        Self::build(key, internet, false).await
    }

    async fn build(key: SecretKey, internet: bool, relay_test: bool) -> Result<Self> {
        let mut interfaces = Vec::new();
        let builder = if internet {
            Endpoint::builder(presets::N0)
        } else {
            // An unrestricted endpoint can learn public paths during QUIC
            // resumption even without DNS or a relay. Bind only local subnets.
            interfaces = Self::interfaces()?;
            let mut builder = Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Disabled)
                .clear_ip_transports();
            for &(ip, prefix) in &interfaces {
                let opts = BindOpts::default()
                    .set_prefix_len(prefix)
                    .set_is_required(false)
                    .set_is_default_route(false);
                builder = builder
                    .bind_addr_with_opts(SocketAddr::new(ip, 0), opts)
                    .map_err(|e| anyhow::anyhow!("Interface locale non disponible : {e}"))?;
            }
            builder
        };
        let builder = if relay_test {
            builder.clear_ip_transports()
        } else {
            builder
        };
        // Laisser davantage d'octets en vol sur les liaisons rapides et
        // distantes. Plafond commun aux flux d'un même contact.
        let transport = QuicTransportConfig::builder()
            .stream_receive_window((8u32 * 1024 * 1024).into())
            .receive_window((32u32 * 1024 * 1024).into())
            .send_window(16 * 1024 * 1024)
            .build();
        let ep = builder
            .transport_config(transport)
            .secret_key(key)
            .alpns(vec![ALPN.to_vec(), mesh::ALPN.to_vec()])
            .bind()
            .await
            .map_err(|e| anyhow::anyhow!("Connexion Iroh impossible : {e}"))?;
        let mdns = MdnsAddressLookup::builder()
            .service_name("filiroh1")
            .addr_filter(AddrFilter::new(|addrs| {
                std::borrow::Cow::Owned(
                    addrs
                        .iter()
                        .filter(|a| matches!(a,TransportAddr::Ip(s) if local_ip(s.ip())))
                        .cloned()
                        .collect(),
                )
            }))
            .build(ep.id())
            .ok();
        Ok(Self(Arc::new(Router {
            ep,
            interfaces,
            internet,
            mdns: if relay_test { None } else { mdns },
            nearby: Mutex::default(),
            links: Mutex::default(),
            mesh: mesh::Mesh::new(),
            busy: Mutex::default(),
            next: Mutex::default(),
            changes: AtomicU64::new(0),
            contacts_ready: Notify::new(),
            rooms_ready: Notify::new(),
            stop: CancellationToken::new(),
            incoming: Arc::new(Semaphore::new(64)),
            streams: Arc::new(Semaphore::new(96)),
        })))
    }

    pub fn internet(&self) -> bool {
        self.0.internet
    }
    pub fn info(&self) -> (bool, bool, String, Vec<String>) {
        let ep = &self.0.ep;
        let relay = ep
            .home_relay_status()
            .get()
            .iter()
            .any(|r| r.is_connected());
        let addr = ep.addr();
        let mut ips: Vec<_> = addr
            .ip_addrs()
            .filter(|s| local_ip(s.ip()) && !s.ip().is_loopback())
            .collect();
        // A virtual interface (e.g. WSL) may sort before the Wi-Fi card.
        // Include multiple candidates so no choice of network card is required.
        ips.sort_by_key(|s| s.is_ipv6());
        let mut lan = String::new();
        for s in ips.into_iter().take(6) {
            if lan.len() + s.to_string().len() > 245 {
                break;
            }
            if lan.is_empty() {
                lan = format!("{}@{s}", ep.id())
            } else {
                lan.push(',');
                lan.push_str(&s.to_string());
            }
        }
        let mut nearby: Vec<_> = self.0.nearby.lock().keys().cloned().collect();
        nearby.sort();
        (relay, self.0.mdns.is_some(), lan, nearby)
    }

    pub fn connection(&self, peer: &str) -> Option<Connection> {
        Self::live(&self.0.links, peer)
    }

    fn live(links: &Mutex<HashMap<String, Link>>, peer: &str) -> Option<Connection> {
        links
            .lock()
            .get(peer)
            .filter(|l| l.conn.close_reason().is_none())
            .map(|l| l.conn.clone())
    }
    pub(crate) fn view_links(&self) -> (Routes, Routes) {
        fn active(links: &Mutex<HashMap<String, Link>>) -> Routes {
            let mut rows: Routes = links
                .lock()
                .iter()
                .filter(|(_, l)| l.conn.close_reason().is_none())
                .map(|(id, l)| (id.clone(), Network::selected_path(&l.conn)))
                .collect();
            rows.sort_unstable();
            rows
        }
        (active(&self.0.links), active(&self.0.mesh.links))
    }

    fn selected_path(c: &Connection) -> &'static str {
        if c.paths().iter().any(|p| p.is_selected() && p.is_relay()) {
            "relay"
        } else {
            "direct"
        }
    }
    // Réveiller les boucles utiles lorsqu'une offre ou un accusé est prêt,
    // sans attendre TICK ni provoquer de nouveau Hello.
    pub(crate) fn queued(&self, room: bool) {
        self.0.contacts_ready.notify_one();
        if room {
            self.0.rooms_ready.notify_one();
        }
    }

    pub fn refresh(&self) {
        self.0.next.lock().clear();
        self.0.changes.fetch_add(1, Relaxed);
    }
    pub fn wake(&self, peer: &str) {
        self.0.next.lock().remove(peer);
        self.0.changes.fetch_add(1, Relaxed);
    }
    pub fn disconnect(&self, peer: &str, withdraw: bool) {
        if let Some(link) = self.0.links.lock().remove(peer) {
            if withdraw {
                tokio::spawn(async move {
                    let _ = timeout(
                        Duration::from_secs(3),
                        wire::call(&link.conn, Request::Withdraw),
                    )
                    .await;
                    link.conn.close(0u8.into(), b"bye");
                });
            } else {
                link.conn.close(0u8.into(), b"bye");
            }
        }
        self.wake(peer);
    }
    pub async fn close(&self) {
        self.0.stop.cancel();
        let _ = timeout(Duration::from_secs(2), self.0.ep.close()).await;
    }

    pub fn run(&self, app: App) {
        let net = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                _=net.0.stop.cancelled()=>{},
                _=net.listen(app.clone())=>{},
                _=net.sync_mesh(app.clone())=>{},
                _=net.sync(app)=>{},
                _=net.discover()=>{},
            }
        });
    }

    async fn discover(&self) {
        if let Some(mdns) = &self.0.mdns {
            let mut events = mdns.subscribe().await;
            // Only publish via mDNS. Feed filtered private addresses into
            // connect() ourselves instead of trusting arbitrary TXT records.
            let mut local = self.0.ep.watch_addr();
            mdns.publish(&local.get().into());
            loop {
                let event = tokio::select! {
                    next=local.updated()=> {
                        let Ok(addr)=next else {break;};
                        mdns.publish(&addr.into());
                        continue;
                    }
                    event=events.next()=>match event {Some(e)=>e,None=>break}
                };
                match event {
                    DiscoveryEvent::Discovered { endpoint_info, .. }
                        if endpoint_info.endpoint_id != self.0.ep.id() =>
                    {
                        let mut addr = endpoint_info.into_endpoint_addr();
                        addr.addrs
                            .retain(|a| matches!(a,TransportAddr::Ip(s) if local_ip(s.ip())));
                        let id = addr.id.to_string();
                        let mut nearby = self.0.nearby.lock();
                        if !addr.addrs.is_empty()
                            && nearby.len() < 512
                            && nearby.get(&id) != Some(&addr)
                        {
                            nearby.insert(id.clone(), addr);
                            self.0.mesh.discovered(&id);
                            self.wake(&id);
                        }
                    }
                    DiscoveryEvent::Expired { endpoint_id } => {
                        self.0.nearby.lock().remove(&endpoint_id.to_string());
                    }
                    _ => {}
                }
            }
        }
        // A disabled or unavailable discovery service must not stop the rest of the endpoint.
        std::future::pending::<()>().await;
    }

    async fn listen(&self, app: App) {
        while let Some(incoming) = self.0.ep.accept().await {
            if !self.internet()
                && !matches!(incoming.remote_addr(),IncomingAddr::Ip(s) if local_ip(s.ip()))
            {
                // Discard this path without rejecting a parallel LAN handshake.
                incoming.ignore();
                continue;
            }
            let Ok(slot) = self.0.incoming.clone().try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let net = self.clone();
            let app = app.clone();
            tokio::spawn(async move {
                let _slot = slot;
                let Ok(Ok(conn)) = timeout(Duration::from_secs(12), async { incoming.await }).await
                else {
                    return;
                };
                let peer = conn.remote_id().to_string();
                if net.0.stop.is_cancelled() {
                    return;
                }
                let Ok(Ok((mut tx, mut rx))) =
                    timeout(Duration::from_secs(12), conn.accept_bi()).await
                else {
                    return;
                };
                if conn.alpn() == mesh::ALPN {
                    net.accept_mesh(app, conn, tx, rx).await;
                    return;
                }
                if conn.alpn() != ALPN {
                    return;
                }
                let Ok(Request::Hello {
                    name,
                    invite,
                    friend,
                    rooms,
                    photo_hash,
                }) = wire::receive(&mut rx).await
                else {
                    return;
                };
                if net.0.stop.is_cancelled() {
                    return;
                }
                let reply = app
                    .welcome(&peer, name, invite, friend, photo_hash)
                    .unwrap_or(Reply::Denied);
                let accepted = matches!(reply, Reply::Hello { .. });
                if wire::reply(&mut tx, reply).await.is_ok() && tx.finish().is_ok() && accepted {
                    net.attach(app, conn, false, rooms);
                }
            });
        }
    }

    fn attach(&self, app: App, conn: Connection, outgoing: bool, rooms: bool) {
        if self.0.stop.is_cancelled() {
            return;
        }
        let peer = conn.remote_id().to_string();
        let is_mesh = conn.alpn() == mesh::ALPN;
        if is_mesh {
            if !app.mesh_allowed(&peer) {
                return;
            }
        } else if !matches!(
            app.0.db.lock().kind(&peer).ok().flatten().as_deref(),
            Some("friend" | "incoming" | "outgoing")
        ) {
            return;
        }
        // Both machines can dial at once after a reconnection. Keep the same
        // physical connection on each side by preferring the lower ID's dial.
        let preferred = (self.0.ep.id() < conn.remote_id()) == outgoing;
        {
            let mut links = self.link_table(is_mesh).lock();
            if let Some(old) = links.get(&peer) {
                if old.conn.close_reason().is_none() && (old.preferred || !preferred) {
                    return;
                }
                old.conn.close(0u8.into(), b"replaced");
            }
            links.insert(
                peer.clone(),
                Link {
                    conn: conn.clone(),
                    preferred,
                    rooms,
                    retry_photo: None,
                },
            );
        }
        self.0.changes.fetch_add(1, Relaxed);
        let net = self.clone();
        tokio::spawn(async move {
            let limit = Arc::new(Semaphore::new(16));
            loop {
                let (tx, rx) = tokio::select! {
                    _=net.0.stop.cancelled()=>break,
                    result=conn.accept_bi()=>match result {Ok(pair)=>pair,Err(_)=>break}
                };
                let Ok(slot) = net.0.streams.clone().try_acquire_owned() else {
                    continue;
                };
                let Ok(personal) = limit.clone().try_acquire_owned() else {
                    continue;
                };
                let app = app.clone();
                let peer = peer.clone();
                let stop = net.0.stop.clone();
                tokio::spawn(async move {
                    let _slots = (slot, personal);
                    let _ = Self::handle(&app, &peer, tx, rx, stop, is_mesh).await;
                });
            }
            let mut links = net.link_table(is_mesh).lock();
            if links
                .get(&peer)
                .is_some_and(|l| l.conn.stable_id() == conn.stable_id())
            {
                links.remove(&peer);
                net.0.changes.fetch_add(1, Relaxed);
            }
        });
    }

    fn link_table(&self, is_mesh: bool) -> &Mutex<HashMap<String, Link>> {
        if is_mesh {
            &self.0.mesh.links
        } else {
            &self.0.links
        }
    }

    async fn handle(
        app: &App,
        peer: &str,
        mut tx: SendStream,
        mut rx: RecvStream,
        stop: CancellationToken,
        is_mesh: bool,
    ) -> Result<()> {
        let req = wire::receive(&mut rx).await?;
        ensure!(!stop.is_cancelled(), "Arrêt du réseau.");
        if is_mesh {
            return Self::handle_mesh(app, peer, req, tx, rx).await;
        }
        let result = match req {
            Request::MeshHello | Request::MeshPhoto { .. } | Request::Mesh(_) => Ok(Reply::Denied),
            Request::Withdraw => {
                // This notification only clears pending invitations. A remote
                // endpoint may never delete a conversation or its history.
                app.0.db.lock().0.execute(
                    "DELETE FROM contacts WHERE id=? AND kind IN ('incoming','outgoing')
                    AND NOT EXISTS(SELECT 1 FROM messages WHERE peer=?)",
                    [peer, peer],
                )?;
                Ok(Reply::Ok)
            }
            Request::Hello {
                name,
                invite,
                friend,
                photo_hash,
                ..
            } => app.welcome(peer, name, invite, friend, photo_hash),
            Request::Deliver { id, text, file } => app
                .delivery(peer, &id, &text, file.as_ref())
                .map(|_| Reply::Ok),
            Request::Receipt { id, status } => app.receipt(peer, &id, &status).map(|_| Reply::Ok),
            Request::Fetch { id } => return app.serve(peer, &id, tx, rx).await,
            Request::Room(event) => app.receive_room(peer, event).map(|_| Reply::Ok),
            Request::RoomFetch { room, id } => {
                return app.serve_room(peer, &room, &id, tx, rx).await;
            }
        };
        wire::reply(&mut tx, result.unwrap_or(Reply::Denied)).await?;
        tx.finish()?;
        Ok(())
    }

    fn peers(app: &App) -> Result<Vec<ContactSync>> {
        let db = app.0.db.lock();
        let mut stmt = db.0.prepare_cached(
            "SELECT id,addr,EXISTS(SELECT 1 FROM messages WHERE peer=c.id AND pending=1),
            EXISTS(SELECT 1 FROM room_queue WHERE peer=c.id)
            FROM contacts c WHERE kind IN ('friend','outgoing')",
        )?;
        Ok(stmt
            .query_map([], |r| {
                Ok(ContactSync {
                    id: r.get(0)?,
                    addr: r.get(1)?,
                    direct: r.get(2)?,
                    rooms: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    async fn sync(&self, app: App) {
        let mut plan = Plan::new();
        loop {
            if plan.ready(self, &app, Self::peers) {
                plan.next = self.schedule_contacts(&app, &plan.rows);
            }
            tokio::select! {
                _ = self.0.contacts_ready.notified() => (),
                _ = sleep(TICK) => (),
            }
        }
    }

    fn schedule_contacts(&self, app: &App, contacts: &[ContactSync]) -> Instant {
        let now = Instant::now();
        let mut check = now + HEARTBEAT;
        let mut next = self.0.next.lock();
        let mut busy = self.0.busy.lock();
        for contact in contacts {
            let id = &contact.id;
            if busy.contains(id) {
                continue;
            }
            let due = next.get(id).is_none_or(|t| now >= *t);
            if !due {
                check = check.min(next[id]);
                if !(contact.direct || contact.rooms)
                    || !self.0.links.lock().get(id).is_some_and(|l| {
                        (contact.direct || l.rooms) && l.conn.close_reason().is_none()
                    })
                {
                    continue;
                }
            } else {
                next.insert(id.clone(), now + HEARTBEAT);
            }
            busy.insert(id.clone());
            let contact = contact.clone();
            let net = self.clone();
            let app = app.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _=net.0.stop.cancelled()=>{},
                    result=net.sync_peer(&app,&contact,due)=>{
                        #[cfg(test)]
                        if let Err(e)=&result {eprintln!("sync {} -> {}: {e:?}",&app.id()[..6], &contact.id[..6]);}
                        let _=result;
                    },
                }
                net.0.busy.lock().remove(&contact.id);
                net.0.changes.fetch_add(1, Relaxed);
            });
        }
        check
    }

    async fn dial(&self, peer: &str, addr: Option<&str>, alpn: &[u8]) -> Result<Connection> {
        let id = peer
            .parse::<EndpointId>()
            .map_err(|_| anyhow::anyhow!("Code incorrect."))?;
        let mut target = self
            .0
            .nearby
            .lock()
            .get(peer)
            .cloned()
            .unwrap_or_else(|| EndpointAddr::new(id));
        for addr in addr
            .unwrap_or_default()
            .split(',')
            .filter_map(|s| s.parse::<SocketAddr>().ok())
            .filter(|a| local_ip(a.ip()))
        {
            target = target.with_ip_addr(addr);
        }
        ensure!(
            self.internet() || !target.addrs.is_empty(),
            "Contact absent du réseau local."
        );
        timeout(Duration::from_secs(18), self.0.ep.connect(target, alpn))
            .await?
            .map_err(|e| anyhow::anyhow!("Connexion impossible : {e}"))
    }

    async fn sync_peer(&self, app: &App, contact: &ContactSync, due: bool) -> Result<()> {
        let peer = contact.id.as_str();
        let existing = self.connection(peer);
        let fresh = existing.is_none();
        let conn = if let Some(c) = existing {
            c
        } else {
            self.dial(peer, contact.addr.as_deref(), ALPN).await?
        };
        if fresh || due {
            let hello = wire::call(&conn, app.greeting(peer)?).await;
            if let Ok((
                Reply::Hello {
                    name,
                    friend,
                    rooms,
                    photo,
                },
                _,
                _,
            )) = hello
            {
                app.welcomed(peer, &name, friend)?;
                if fresh {
                    self.attach(app.clone(), conn.clone(), true, rooms);
                }
                if !friend {
                    return Ok(());
                }
                if let Some(data) = photo {
                    // L'absence ou le rejet d'une vignette ne bloque pas la messagerie.
                    let _ = app.save_remote_photo(peer, &data);
                }
            } else {
                conn.close(0u8.into(), b"hello");
                bail!("Contact indisponible.");
            }
        }
        if !contact.direct && !contact.rooms {
            return Ok(());
        }
        let conn = self.connection(peer).context("Contact hors ligne.")?;
        if contact.direct {
            for _ in 0..32 {
                let m = {
                    let db = app.0.db.lock();
                    db.friend(peer)?;
                    let Some(m) = db.pending(peer)? else {
                        break;
                    };
                    m
                };
                let req = if m.status == "queued" {
                    Request::Deliver {
                        id: m.id,
                        text: m.text,
                        file: m.file.clone(),
                    }
                } else {
                    Request::Receipt {
                        id: m.id,
                        status: m.status.clone(),
                    }
                };
                let ack = wire::call(&conn, req).await?;
                if !matches!(ack.0, Reply::Ok) {
                    if matches!(ack.0, Reply::Denied)
                        && m.status == "queued"
                        && m.file.as_ref().is_some_and(|f| f.is_tree())
                    {
                        // Un client antérieur à 0.6 refuse ce type. Laisser
                        // passer les messages suivants sur le même lien.
                        app.0.db.lock().0.execute(
                            "UPDATE messages SET pending=0,status='failed',error=?
                             WHERE token=? AND status='queued'",
                            params!["Dossier refusé. Vérifiez que le destinataire utilise Filiroh 0.6 ou plus récent.",m.token],
                        )?;
                        continue;
                    }
                    conn.close(0u8.into(), b"denied");
                    bail!("Accusé refusé.");
                }
                let next = if m.status == "queued" {
                    if m.file.is_some() { "offered" } else { "sent" }
                } else {
                    &m.status
                };
                app.0.db.lock().0.execute(
                    "UPDATE messages SET pending=0,status=? WHERE token=? AND status=?",
                    params![next, m.token, m.status],
                )?;
            }
        }
        if contact.rooms && self.0.links.lock().get(peer).is_some_and(|l| l.rooms) {
            for _ in 0..32 {
                let Some((number, event)) = app.next_room(peer)? else {
                    break;
                };
                let ack = wire::call(&conn, Request::Room(event)).await?;
                app.room_ack(number, matches!(ack.0, Reply::Ok))?;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests;
