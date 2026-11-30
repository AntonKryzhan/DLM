use crate::{
    deadline, ensure,
    identity::{read_bounded, Identity},
    policy::{Limits, Policy},
    protocol::{Peer, Session},
    proxy_ip::{self, Device, Network, Scope},
    transport::{Channel, Kind, Listener},
    vpn_wire::{self, Grant, Packets, Received},
    Error, Result,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const REFRESH: Duration = Duration::from_millis(250);
const PEERS: usize = 256;
const RESERVED_ADDRESSES: usize = 2048;
const PACKET_QUEUE: usize = 4;
type Root = [u8; 32];

#[derive(Clone, Debug)]
pub struct ListenConfig {
    pub bind: SocketAddr,
    pub advertise: Option<SocketAddr>,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub listeners: Vec<ListenConfig>,
    pub identity: PathBuf,
    pub certificate: String,
    pub key: String,
    pub interface: String,
    pub library: String,
    pub access: PathBuf,
    pub routes: Vec<Network>,
    pub protocols: BTreeSet<u8>,
    pub mtu: u32,
    pub limits: Limits,
}

impl Config {
    pub(crate) fn validate(&self) -> Result<()> {
        self.limits.validate()?;
        ensure(
            (1..=6).contains(&self.listeners.len())
                && self.limits.sessions <= 64
                && !self.interface.is_empty()
                && self.interface.len() <= 63
                && (1..=16).contains(&self.routes.len())
                && (576..=vpn_wire::MAX_MTU).contains(&self.mtu),
            4,
            "signed VPN server listeners, interface, routes or limits invalid",
        )?;
        for n in &self.routes {
            Network::parse(&format!("{}/{}", n.address, n.prefix))?;
        }
        Ok(())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Statistics {
    pub accepted: u64,
    pub authenticated: u64,
    pub denied: u64,
    pub active: u64,
    pub incoming: u64,
    pub outgoing: u64,
    pub dropped: u64,
    pub revoked: u64,
    pub failed: u64,
    pub policy_errors: u64,
    pub status: i32,
    pub system: i32,
}

#[derive(Default)]
struct Access {
    policy: Policy,
    grants: BTreeMap<Root, Vec<Network>>,
    addresses: BTreeMap<IpAddr, Root>,
}

impl Access {
    fn load(config: &Config) -> Result<Self> {
        ensure(
            std::fs::metadata(&config.access)?.is_file(),
            4,
            "VPN access path must be a file",
        )?;
        let file = read_bounded(&config.access, 65536)?;
        let text = std::str::from_utf8(&file)
            .map_err(|_| Error::new(4, "VPN access file must be UTF-8"))?;
        let mut access = Self {
            policy: Policy {
                limits: config.limits.clone(),
                ..Policy::new()
            },
            ..Self::default()
        };
        for line in text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            ensure(
                access.grants.len() < PEERS,
                7,
                "VPN access list capacity exceeded",
            )?;
            let (identity, addresses) = line.split_once(',').ok_or(Error::new(
                4,
                "VPN access entry requires identity and host addresses",
            ))?;
            let identity = identity.trim();
            access.policy.client(identity)?;
            let root = crate::identity::unhex(
                identity.split_once('@').map_or(identity, |(root, _)| root),
            )?;
            let grants = addresses
                .split(',')
                .map(|n| Network::parse(n.trim()))
                .collect::<Result<Vec<_>>>()?;
            let grants = Grant::new(
                grants,
                &config.routes,
                &config.protocols,
                &Scope::default(),
                config.mtu,
            )?
            .assignments;
            for grant in &grants {
                ensure(
                    access.addresses.insert(grant.address, root).is_none(),
                    4,
                    "duplicate VPN host assignment",
                )?;
            }
            access.grants.insert(root, grants);
        }
        Ok(access)
    }
}

struct Slot {
    id: Root,
    epoch: u64,
    grant: Grant,
    scope: Scope,
    queue: VecDeque<Vec<u8>>,
}

struct Budget {
    second: Instant,
    used: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            second: Instant::now(),
            used: 0,
        }
    }
}

impl Budget {
    fn allows(&mut self, amount: usize, limit: u64) -> bool {
        if self.second.elapsed() >= Duration::from_secs(1) {
            *self = Self::default();
        }
        amount as u64 <= limit.saturating_sub(self.used)
    }
}

struct Router {
    device: Device,
    access: Access,
    reservations: BTreeMap<IpAddr, Root>,
    highest: BTreeMap<Root, u64>,
    slots: BTreeMap<Root, Slot>,
    budgets: BTreeMap<Root, Budget>,
    stats: Statistics,
}

impl Router {
    fn new(device: Device, access: Access) -> Self {
        Self {
            device,
            reservations: access.addresses.clone(),
            access,
            highest: BTreeMap::new(),
            slots: BTreeMap::new(),
            budgets: BTreeMap::new(),
            stats: Statistics::default(),
        }
    }

    fn update_access(&mut self, access: Access) -> Result<()> {
        let new_addresses = access
            .addresses
            .keys()
            .filter(|a| !self.reservations.contains_key(a))
            .count();
        ensure(
            self.reservations.len() + new_addresses <= RESERVED_ADDRESSES,
            7,
            "VPN address reservation capacity reached",
        )?;
        ensure(
            access
                .addresses
                .iter()
                .all(|(addr, root)| self.reservations.get(addr).is_none_or(|old| old == root)),
            4,
            "VPN address reassignment requires a server restart",
        )?;
        self.reservations
            .extend(access.addresses.iter().map(|(a, r)| (*a, *r)));
        let old = self.slots.len();
        self.slots.retain(|root, slot| {
            access.policy.authorise_client(root, slot.epoch).is_ok()
                && access.grants.get(root) == Some(&slot.grant.assignments)
        });
        self.stats.revoked += (old - self.slots.len()) as u64;
        self.access = access;
        Ok(())
    }

    fn reload(&mut self, result: Result<Access>, limits: &Limits) {
        if result
            .and_then(|access| self.update_access(access))
            .is_err()
        {
            self.stats.policy_errors += 1;
            let access = Access {
                policy: Policy {
                    limits: limits.clone(),
                    ..Policy::new()
                },
                ..Access::default()
            };
            let _ = self.update_access(access);
        }
    }

    fn check(&self, root: &Root, id: &Root) -> Result<()> {
        ensure(
            self.slots.get(root).is_some_and(|s| &s.id == id),
            16,
            "VPN session was revoked or replaced",
        )
    }

    fn receive(&mut self, root: &Root, id: &Root) -> Result<Option<Vec<u8>>> {
        self.check(root, id)?;
        for _ in 0..8 {
            if let Some(packet) = self.slots.get_mut(root).unwrap().queue.pop_front() {
                return Ok(Some(packet));
            }
            let bytes = match self.device.receive() {
                Ok(Some(bytes)) => bytes,
                Ok(None) => break,
                Err(e) if matches!(e.code, 7 | 11) => {
                    self.stats.dropped += 1;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let assigned = proxy_ip::packet(&bytes).ok().and_then(|(src, dst, _)| {
                if self.reservations.contains_key(&src) {
                    return None;
                }
                self.access.addresses.get(&dst).copied()
            });
            let Some(slot) = assigned.and_then(|r| self.slots.get_mut(&r)) else {
                self.stats.dropped += 1;
                continue;
            };
            if slot.queue.len() >= PACKET_QUEUE
                || slot.grant.permits(&bytes, false, &slot.scope).is_err()
            {
                self.stats.dropped += 1;
            } else {
                slot.queue.push_back(bytes);
            }
        }
        Ok(self.slots.get_mut(root).unwrap().queue.pop_front())
    }

    fn forward(&mut self, root: &Root, id: &Root, packet: &[u8]) -> Result<Forward> {
        self.check(root, id)?;
        let slot = &self.slots[root];
        let allowed = slot.grant.permits(packet, true, &slot.scope).is_ok()
            && proxy_ip::packet(packet)
                .is_ok_and(|(_, dest, _)| !self.reservations.contains_key(&dest));
        if !allowed {
            self.stats.dropped += 1;
            return Ok(Forward::Dropped);
        }
        if !self.device.send(packet)? {
            return Ok(Forward::Blocked);
        }
        self.stats.incoming += packet.len() as u64;
        Ok(Forward::Sent)
    }

    fn charge(&mut self, root: &Root, id: &Root, length: usize, limit: u64) -> Result<()> {
        self.check(root, id)?;
        let budget = self.budgets.entry(*root).or_default();
        ensure(
            budget.allows(length, limit),
            7,
            "VPN client record rate exceeded",
        )?;
        budget.used += length as u64;
        Ok(())
    }
}

enum Forward {
    Sent,
    Blocked,
    Dropped,
}
type Shared = Arc<Mutex<Router>>;

fn lock(state: &Shared) -> Result<MutexGuard<'_, Router>> {
    state
        .lock()
        .map_err(|_| Error::new(5, "VPN packet router lock failed"))
}

struct Lease {
    state: Shared,
    root: Root,
    id: Root,
}

impl Lease {
    fn open(
        state: &Shared,
        session: &Session,
        config: &Config,
        scope: Scope,
        mtu: u32,
    ) -> Result<(Self, Grant)> {
        let Peer { root, epoch, .. } = session.peer;
        let id = crate::crypto::random()?;
        let mut router = lock(state)?;
        router.access.policy.authorise_client(&root, epoch)?;
        ensure(
            router
                .highest
                .get(&root)
                .is_none_or(|&known| epoch >= known),
            16,
            "obsolete VPN client key epoch",
        )?;
        let assignments = router
            .access
            .grants
            .get(&root)
            .ok_or(Error::new(16, "VPN client has no assignment"))?;
        let grant = Grant::new(
            assignments.clone(),
            &config.routes,
            &config.protocols,
            &scope,
            mtu.min(config.mtu),
        )?;
        router.highest.insert(root, epoch);
        router.slots.insert(
            root,
            Slot {
                id,
                epoch,
                grant: grant.clone(),
                scope,
                queue: VecDeque::new(),
            },
        );
        router.stats.authenticated += 1;
        Ok((
            Self {
                state: state.clone(),
                root,
                id,
            },
            grant,
        ))
    }
    fn charge(&self, length: usize, spent: &mut u64, limits: &Limits) -> Result<()> {
        ensure(
            length as u64 <= limits.session_bytes.saturating_sub(*spent),
            7,
            "VPN session byte quota exceeded",
        )?;
        lock(&self.state)?.charge(&self.root, &self.id, length, limits.bytes_per_second)?;
        *spent += length as u64;
        Ok(())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut router) = self.state.lock() {
            if router.check(&self.root, &self.id).is_ok() {
                router.slots.remove(&self.root);
            }
        }
    }
}

struct Handshake(Arc<AtomicUsize>);
impl Drop for Handshake {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct Server {
    addresses: Vec<(SocketAddr, Kind)>,
    state: Shared,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(config: Config) -> Result<Self> {
        config.validate()?;
        let device = Device::open_existing(&config.interface, &config.library)?;
        Self::start_device(config, device)
    }

    pub(crate) fn start_device(config: Config, device: Device) -> Result<Self> {
        config.validate()?;
        let root = Identity::load(&config.identity)?.public()?.root;
        let state = Arc::new(Mutex::new(Router::new(device, Access::load(&config)?)));
        let stop = Arc::new(AtomicBool::new(false));
        let mut listeners = Vec::with_capacity(config.listeners.len());
        let mut addresses = Vec::with_capacity(config.listeners.len());
        for listener in &config.listeners {
            let bound = Listener::bind(
                listener.bind,
                listener.kind,
                &config.certificate,
                &config.key,
                config.limits.sessions,
                stop.clone(),
            )?;
            let mut advertise = listener.advertise.unwrap_or(bound.address);
            if advertise.port() == 0 {
                advertise.set_port(bound.address.port());
            }
            ensure(
                !advertise.ip().is_unspecified(),
                4,
                "VPN listener requires a concrete advertised address",
            )?;
            addresses.push((bound.address, listener.kind));
            listeners.push((bound, advertise));
        }
        let shared = state.clone();
        let stopped = stop.clone();
        let worker = thread::Builder::new()
            .name("dlm-vpn-server".into())
            .spawn(move || {
                let config = Arc::new(config);
                let handshakes = Arc::new(AtomicUsize::new(0));
                let mut workers: Vec<JoinHandle<()>> = Vec::new();
                let mut refreshed = Instant::now();
                let mut admissions = 64;
                let mut window = Instant::now();
                while !stopped.load(Ordering::Acquire) {
                    if window.elapsed() >= Duration::from_secs(1) {
                        admissions = 64;
                        window = Instant::now();
                    }
                    if refreshed.elapsed() >= REFRESH {
                        let next = Access::load(&config);
                        if let Ok(mut router) = lock(&shared) {
                            router.reload(next, &config.limits);
                        }
                        refreshed = Instant::now();
                    }
                    let mut i = 0;
                    while i < workers.len() {
                        if workers[i].is_finished() {
                            let _ = workers.swap_remove(i).join();
                        } else {
                            i += 1;
                        }
                    }
                    for (listener, advertised) in &mut listeners {
                        let advertise = *advertised;
                        if admissions == 0
                            || workers.len() >= config.limits.sessions
                            || handshakes.load(Ordering::Acquire) >= config.limits.handshakes
                        {
                            break;
                        }
                        let channel = match listener.accept() {
                            Ok(Some(channel)) => channel,
                            Ok(None) => continue,
                            Err(_) => {
                                if let Ok(mut s) = lock(&shared) {
                                    s.stats.failed += 1;
                                }
                                continue;
                            }
                        };
                        admissions -= 1;
                        if let Ok(mut s) = lock(&shared) {
                            s.stats.accepted += 1;
                        }
                        handshakes.fetch_add(1, Ordering::AcqRel);
                        let guard = Handshake(handshakes.clone());
                        let cfg = config.clone();
                        let state = shared.clone();
                        let cancel = stopped.clone();
                        match thread::Builder::new()
                            .name("dlm-vpn-peer".into())
                            .spawn(move || {
                                let result =
                                    serve(channel, advertise, root, &cfg, &state, &cancel, guard);
                                if let Err(e) = result {
                                    if let Ok(mut router) = lock(&state) {
                                        match e.code {
                                            12..=14 | 16 => router.stats.denied += 1,
                                            2 | 3 | 9 => {}
                                            _ => router.stats.failed += 1,
                                        }
                                    }
                                }
                            }) {
                            Ok(worker) => workers.push(worker),
                            Err(_) => {
                                if let Ok(mut s) = lock(&shared) {
                                    s.stats.failed += 1;
                                }
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                for worker in workers {
                    let _ = worker.join();
                }
            })?;
        Ok(Self {
            addresses,
            state,
            stop,
            worker: Some(worker),
        })
    }

    pub fn addresses(&self) -> &[(SocketAddr, Kind)] {
        &self.addresses
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
    pub fn shutdown(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
    pub fn statistics(&self) -> Result<Statistics> {
        let router = lock(&self.state)?;
        Ok(Statistics {
            active: router.slots.len() as u64,
            ..router.stats
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn serve(
    channel: Channel,
    advertise: SocketAddr,
    root: Root,
    config: &Config,
    state: &Shared,
    stop: &AtomicBool,
    handshake: Handshake,
) -> Result<()> {
    let policy = lock(state)?.access.policy.clone();
    let identity = Identity::load(&config.identity)?;
    ensure(
        identity.public()?.root == root,
        12,
        "VPN server root changed during operation",
    )?;
    let mut session = Session::server(channel, &identity, &policy, advertise, |peer| {
        lock(state)?
            .access
            .policy
            .authorise_client(&peer.root, peer.epoch)
    })?;
    drop(identity);
    let limits = &config.limits;
    let (request, scope, mtu) = vpn_wire::read_open(&mut session, limits.handshake_ms)?;
    let (lease, grant) = match Lease::open(state, &session, config, scope, mtu) {
        Ok(result) => result,
        Err(e) => {
            let _ = vpn_wire::send_grant(&mut session, None, deadline(limits.request_ms)?);
            return Err(e);
        }
    };
    let response = vpn_wire::send_grant(&mut session, Some(&grant), deadline(limits.request_ms)?)?;
    drop(handshake);
    let mut packets = Packets::new(&session, grant.mtu, false, Some((request, response)));
    let mut last = Instant::now();
    let mut pending: Option<Vec<u8>> = None;
    let mut spent = 0u64;
    while !stop.load(Ordering::Acquire) {
        ensure(
            crate::now() < session.peer.expires,
            14,
            "VPN client key expired",
        )?;
        ensure(
            last.elapsed() < Duration::from_millis(limits.idle_ms.into()),
            3,
            "VPN client idle deadline expired",
        )?;
        let reply = {
            let mut router = lock(state)?;
            if let Some(packet) = &pending {
                match router.forward(&lease.root, &lease.id, packet)? {
                    Forward::Sent | Forward::Dropped => pending = None,
                    Forward::Blocked => {}
                }
            }
            router.receive(&lease.root, &lease.id)?
        };
        if let Some(bytes) = reply {
            lease.charge(packets.packet_cost(bytes.len()), &mut spent, limits)?;
            packets.send(&mut session, &bytes, deadline(limits.request_ms)?)?;
            lock(state)?.stats.outgoing += bytes.len() as u64;
        }
        if pending.is_some() {
            thread::sleep(Duration::from_millis(1));
            continue;
        }
        let (received, length) =
            match packets.receive(&mut session, Instant::now() + Duration::from_millis(2)) {
                Ok(v) => v,
                Err(e) if e.code == 3 => continue,
                Err(e) => return Err(e),
            };
        lease.charge(length, &mut spent, limits)?;
        match received {
            Received::Packet(packet) => {
                last = Instant::now();
                pending = Some(packet);
            }
            Received::Ping => {
                last = Instant::now();
                lease.charge(packets.heartbeat_cost(), &mut spent, limits)?;
                packets.heartbeat(&mut session, deadline(limits.request_ms)?)?;
            }
            Received::Partial => last = Instant::now(),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{
        gateway::ClientConfig,
        identity::{hex, replace},
        vpn::{InterfaceConfig, SignedConfig, Vpn},
    };
    use std::{
        os::{fd::IntoRawFd, unix::net::UnixDatagram},
        path::Path,
    };

    struct Work(PathBuf);
    impl Work {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "dlm-vpn-{}",
                hex(&crate::crypto::random::<16>().unwrap())
            ));
            std::fs::create_dir(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Work {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/native/fixtures")
    }

    fn pair() -> (Device, UnixDatagram) {
        let (a, b) = UnixDatagram::pair().unwrap();
        b.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        (Device::adopt(a.into_raw_fd() as i64).unwrap(), b)
    }

    fn test_config(work: &Work, kinds: &[Kind]) -> (Config, [Root; 3]) {
        let identity = work.0.join("server.key");
        Identity::generate(&identity).unwrap();
        let clients = ["a", "b", "unknown"].map(|name| {
            Identity::generate(&work.0.join(name))
                .unwrap()
                .public()
                .unwrap()
                .root
        });
        let access = work.0.join("access");
        std::fs::write(
            &access,
            format!(
                "{},10.0.0.2/32,fd00::2/128\n{},10.0.0.3/32,fd00::3/128\n",
                hex(&clients[0]),
                hex(&clients[1])
            ),
        )
        .unwrap();
        let config = Config {
            listeners: kinds
                .iter()
                .map(|&kind| ListenConfig {
                    bind: "127.0.0.1:0".parse().unwrap(),
                    advertise: None,
                    kind,
                })
                .collect(),
            identity,
            certificate: fixtures()
                .join("quic-test-server.pem")
                .to_str()
                .unwrap()
                .into(),
            key: fixtures()
                .join("quic-test-key.pem")
                .to_str()
                .unwrap()
                .into(),
            interface: "packet-test".into(),
            library: String::new(),
            access,
            routes: ["0.0.0.0/0", "::/0"]
                .into_iter()
                .map(|net| Network::parse(net).unwrap())
                .collect(),
            protocols: BTreeSet::from([253]),
            mtu: 1500,
            limits: Limits {
                sessions: 8,
                handshakes: 4,
                idle_ms: 3000,
                ..Limits::default()
            },
        };
        (config, clients)
    }

    fn client_config(work: &Work, who: &str, paths: &[(SocketAddr, Kind)]) -> SignedConfig {
        let root = Identity::load(&work.0.join("server.key"))
            .unwrap()
            .public()
            .unwrap()
            .root;
        SignedConfig {
            interface: InterfaceConfig {
                target: "*,253".into(),
                interface: "packet-test".into(),
                library: String::new(),
                create: false,
                mtu: 1500,
                keepalive_ms: 50,
            },
            paths: paths
                .iter()
                .map(|&(gateway, kind)| ClientConfig {
                    gateway,
                    kind,
                    hostname: "localhost".into(),
                    ca: fixtures().join("quic-test-ca.pem").to_str().unwrap().into(),
                    identity: work.0.join(who),
                    peer: root,
                    minimum_epoch: 1,
                    minimum_minor: 0,
                    maximum_minor: crate::protocol::MINOR_MAX,
                    timeout_ms: 1500,
                    locator: None,
                })
                .collect(),
            retry_ms: 75,
        }
    }

    fn packet(src: &str, dst: &str, size: usize) -> Vec<u8> {
        let mut packet = vec![0; size];
        let src: IpAddr = src.parse().unwrap();
        let dst: IpAddr = dst.parse().unwrap();
        match (src, dst) {
            (IpAddr::V4(src), IpAddr::V4(dst)) => {
                packet[0] = 0x45;
                packet[2..4].copy_from_slice(&(size as u16).to_be_bytes());
                packet[8] = 64;
                packet[9] = 253;
                packet[12..16].copy_from_slice(&src.octets());
                packet[16..20].copy_from_slice(&dst.octets());
                let sum = packet[..20]
                    .chunks_exact(2)
                    .map(|p| u32::from(u16::from_be_bytes([p[0], p[1]])))
                    .sum::<u32>();
                let sum = (sum & 65535) + (sum >> 16);
                packet[10..12].copy_from_slice(&(!(sum as u16)).to_be_bytes());
            }
            (IpAddr::V6(src), IpAddr::V6(dst)) => {
                packet[0] = 0x60;
                packet[4..6].copy_from_slice(&((size - 40) as u16).to_be_bytes());
                packet[6] = 253;
                packet[7] = 64;
                packet[8..24].copy_from_slice(&src.octets());
                packet[24..40].copy_from_slice(&dst.octets());
            }
            _ => panic!("packet family mismatch"),
        }
        packet[40..]
            .iter_mut()
            .enumerate()
            .for_each(|(index, byte)| *byte = index as u8);
        packet
    }

    fn pump(vpn: &mut Vpn, until: impl Fn(&Vpn) -> bool) {
        let end = Instant::now() + Duration::from_secs(6);
        while !until(vpn) {
            assert!(
                Instant::now() < end,
                "VPN transfer deadline: {:?}",
                vpn.transport_statistics()
            );
            vpn.poll(10).unwrap();
        }
    }

    fn expect_packet(endpoint: &UnixDatagram, expected: &[u8]) {
        let mut bytes = [0; 4096];
        let size = endpoint.recv(&mut bytes).unwrap();
        assert_eq!(&bytes[..size], expected);
    }

    #[test]
    fn signed_vpn_admits_distinct_clients_and_revokes_live_access() {
        let work = Work::new();
        let (config, clients) = test_config(&work, &[Kind::Tls, Kind::WebSocket]);
        let (device, net) = pair();
        let server = Server::start_device(config.clone(), device).unwrap();
        let (device, app_a) = pair();
        let mut a =
            Vpn::with_signed_device(&client_config(&work, "a", &server.addresses()[..1]), device)
                .unwrap();
        let (device, app_b) = pair();
        let mut b =
            Vpn::with_signed_device(&client_config(&work, "b", &server.addresses()[1..]), device)
                .unwrap();
        let (device, _) = pair();
        assert!(Vpn::with_signed_device(
            &client_config(&work, "unknown", &server.addresses()[..1]),
            device
        )
        .is_err());
        assert_eq!(server.statistics().unwrap().active, 2);

        let attempt_to_peer = packet("10.0.0.2", "10.0.0.3", 80);
        let outbound = packet("10.0.0.2", "192.0.2.1", 80);
        app_a.send(&attempt_to_peer).unwrap();
        app_a.send(&outbound).unwrap();
        pump(&mut a, |vpn| vpn.statistics().outgoing == 2);
        expect_packet(&net, &outbound);

        let reply_b = packet("2001:db8::1", "fd00::3", 96);
        let reply_a = packet("192.0.2.1", "10.0.0.2", 80);
        net.send(&reply_b).unwrap();
        net.send(&reply_a).unwrap();
        pump(&mut a, |vpn| vpn.statistics().incoming == 1);
        pump(&mut b, |vpn| vpn.statistics().incoming == 1);
        expect_packet(&app_a, &reply_a);
        expect_packet(&app_b, &reply_b);
        assert!(server.statistics().unwrap().dropped >= 1);

        let identity = work.0.join("a");
        let retired = std::fs::read(&identity).unwrap();
        Identity::rotate(&identity).unwrap();
        replace(
            &config.access,
            format!(
                "{}@2,10.0.0.2/32,fd00::2/128\n{},10.0.0.3/32,fd00::3/128\n",
                hex(&clients[0]),
                hex(&clients[1])
            )
            .as_bytes(),
        )
        .unwrap();
        pump(&mut a, |vpn| vpn.transport_statistics().reconnects >= 1);
        assert!(server.statistics().unwrap().revoked >= 1);
        replace(&work.0.join("retired"), &retired).unwrap();
        let (device, _) = pair();
        assert!(Vpn::with_signed_device(
            &client_config(&work, "retired", &server.addresses()[..1]),
            device
        )
        .is_err());
        replace(
            &config.access,
            format!("{},10.0.0.3/32,fd00::3/128\n", hex(&clients[1])).as_bytes(),
        )
        .unwrap();
        pump(&mut a, |vpn| vpn.transport_statistics().connected == 0);
        assert_eq!(server.statistics().unwrap().active, 1);
        net.send(&reply_b).unwrap();
        pump(&mut b, |vpn| vpn.statistics().incoming == 2);
        expect_packet(&app_b, &reply_b);
    }

    #[test]
    #[ignore = "requires the pinned QUIC provider"]
    fn signed_vpn_five_carriers_and_path_failure_preserve_the_packet_device() {
        let work = Work::new();
        let kinds = [
            Kind::Tls,
            Kind::WebSocket,
            Kind::HttpsConnect,
            Kind::QuicStream,
            Kind::QuicDatagram,
        ];
        let (options, _) = test_config(&work, &kinds);
        let (device, net) = pair();
        let server = Server::start_device(options.clone(), device).unwrap();
        let outbound = packet("fd00::2", "2001:db8::1", 1499);
        let inbound = packet("2001:db8::1", "fd00::2", 1500);
        for path in server.addresses() {
            let (device, app) = pair();
            let cfg = client_config(&work, "a", &[*path]);
            let mut vpn = Vpn::with_signed_device(&cfg, device)
                .unwrap_or_else(|e| panic!("{}: {e}", path.1.name()));
            app.send(&outbound).unwrap();
            pump(&mut vpn, |vpn| vpn.statistics().outgoing == 1);
            expect_packet(&net, &outbound);
            net.send(&inbound).unwrap();
            pump(&mut vpn, |vpn| vpn.statistics().incoming == 1);
            expect_packet(&app, &inbound);
        }

        let (device, first_net) = pair();
        let mut first_only = options.clone();
        first_only.listeners.truncate(1);
        let mut first = Server::start_device(first_only, device).unwrap();
        let (device, _narrower_net) = pair();
        let mut narrower = options;
        narrower.listeners.truncate(1);
        narrower.routes[1] = Network::parse("2001:db8::/32").unwrap();
        let narrower = Server::start_device(narrower, device).unwrap();
        let cfg = client_config(
            &work,
            "a",
            &[
                first.addresses()[0],
                narrower.addresses()[0],
                server.addresses()[4],
            ],
        );
        let (device, app) = pair();
        let mut vpn = Vpn::with_signed_device(&cfg, device).unwrap();
        app.send(&outbound).unwrap();
        pump(&mut vpn, |vpn| vpn.statistics().outgoing == 1);
        expect_packet(&first_net, &outbound);
        first.shutdown();
        pump(&mut vpn, |vpn| vpn.transport_statistics().reconnects == 1);
        assert_eq!(narrower.statistics().unwrap().authenticated, 1);
        assert_eq!(narrower.statistics().unwrap().incoming, 0);
        assert_eq!(
            vpn.transport_statistics().transport,
            Kind::QuicDatagram.binding()
        );
        app.send(&outbound).unwrap();
        pump(&mut vpn, |vpn| vpn.statistics().outgoing == 2);
        expect_packet(&net, &outbound);
        net.send(&inbound).unwrap();
        pump(&mut vpn, |vpn| vpn.statistics().incoming == 1);
        expect_packet(&app, &inbound);
        assert_eq!(vpn.assignments().len(), 2);
    }
}
