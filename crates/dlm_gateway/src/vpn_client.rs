use crate::{
    deadline, ensure,
    gateway::{Client, ClientConfig},
    protocol::Session,
    proxy::IpRead,
    proxy_ip::Scope,
    vpn::InterfaceConfig,
    vpn_wire::{self, Grant, Packets, Received},
    Error, Result,
};
use std::{
    mem,
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const QUEUE: usize = 8;

#[derive(Clone, Debug)]
pub struct Config {
    pub interface: InterfaceConfig,
    pub paths: Vec<ClientConfig>,
    pub retry_ms: u32,
}

impl Config {
    pub(crate) fn validate(&self) -> Result<()> {
        self.interface.validate()?;
        ensure(
            self.interface.mtu <= vpn_wire::MAX_MTU
                && (25..=10000).contains(&self.interface.keepalive_ms)
                && (50..=30000).contains(&self.retry_ms)
                && self.interface.target.len() <= 257
                && (1..=6).contains(&self.paths.len()),
            4,
            "signed VPN MTU, paths or reconnect settings invalid",
        )?;
        vpn_wire::scope(&self.interface.target)?;
        let primary = &self.paths[0];
        ensure(
            self.paths.iter().all(|path| {
                path.peer == primary.peer
                    && path.identity == primary.identity
                    && path.minimum_epoch == primary.minimum_epoch
                    && path.minimum_minor == primary.minimum_minor
                    && path.maximum_minor == primary.maximum_minor
                    && (1..=10000).contains(&path.timeout_ms)
                    && path.gateway.port() != 0
                    && !path.gateway.ip().is_unspecified()
            }),
            4,
            "signed VPN paths must share credentials and protocol bounds",
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TransportStatistics {
    pub reconnects: u64,
    pub discarded: u64,
    pub transport: u32,
    pub connected: u32,
    pub status: i32,
    pub system: i32,
}

#[derive(Default)]
struct Counters {
    generation: AtomicU64,
    sent: AtomicU64,
    sent_bytes: AtomicU64,
    rejected: AtomicU64,
    reconnects: AtomicU64,
    dropped: AtomicU64,
    transport: AtomicU32,
    status: AtomicI32,
    system: AtomicI32,
}

impl Counters {
    fn error(&self, error: &Error) {
        self.system.store(error.system, Ordering::Relaxed);
        self.status.store(error.code, Ordering::Release);
    }

    fn activate(&self, generation: u64, session: &Session) {
        self.system.store(0, Ordering::Relaxed);
        self.status.store(0, Ordering::Relaxed);
        self.transport
            .store(session.channel.kind.binding(), Ordering::Relaxed);
        self.generation.store(generation, Ordering::Release);
    }
}

struct Queued {
    generation: u64,
    bytes: Vec<u8>,
}

pub(crate) enum SendState {
    Accepted,
    Blocked,
    Offline,
}

pub(crate) fn connect_path(
    config: &Config,
    path: usize,
    minimum: u64,
    cancel: &Arc<AtomicBool>,
) -> Result<(Session, Grant)> {
    ensure(
        !cancel.load(Ordering::Acquire),
        9,
        "signed VPN connection cancelled",
    )?;
    let mut candidate = config.paths[path].clone();
    candidate.minimum_epoch = candidate.minimum_epoch.max(minimum);
    let mut session = Client::connect(&candidate)?.session;
    session.channel.set_cancel(cancel.clone());
    let grant = vpn_wire::open(
        &mut session,
        &config.interface.target,
        config.interface.mtu,
        candidate.timeout_ms,
    )?;
    Ok((session, grant))
}

pub(crate) struct Link {
    pub grant: Grant,
    pub scope: Scope,
    outgoing: SyncSender<Queued>,
    incoming: Receiver<Queued>,
    counters: Arc<Counters>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Link {
    pub fn start(
        config: Config,
        initial: Session,
        grant: Grant,
        selected: usize,
        stop: Arc<AtomicBool>,
    ) -> Result<Self> {
        let scope = vpn_wire::scope(&config.interface.target)?;
        let (outgoing, outbound) = mpsc::sync_channel(QUEUE);
        let (inbound, incoming) = mpsc::sync_channel(QUEUE);
        let counters = Arc::new(Counters::default());
        counters.activate(1, &initial);
        let state = counters.clone();
        let stopped = stop.clone();
        let expected = grant.clone();
        let scope_for_worker = scope.clone();
        let worker = thread::Builder::new()
            .name("dlm-vpn-client".into())
            .spawn(move || {
                let mut state = Worker {
                    config,
                    grant: expected,
                    scope: scope_for_worker,
                    outbound,
                    inbound,
                    counters: state,
                    stop: stopped,
                    generation: 1,
                    selected,
                };
                state.run(initial);
            })?;
        Ok(Self {
            grant,
            scope,
            outgoing,
            incoming,
            counters,
            stop,
            worker: Some(worker),
        })
    }

    pub fn generation(&self) -> u64 {
        self.counters.generation.load(Ordering::Acquire)
    }

    pub fn queue(&self, bytes: &mut Vec<u8>) -> Result<SendState> {
        let generation = self.generation();
        if generation == 0 {
            self.counters.dropped.fetch_add(1, Ordering::Relaxed);
            return Ok(SendState::Offline);
        }
        match self.outgoing.try_send(Queued {
            generation,
            bytes: mem::take(bytes),
        }) {
            Ok(()) => Ok(SendState::Accepted),
            Err(TrySendError::Full(item)) => {
                *bytes = item.bytes;
                Ok(SendState::Blocked)
            }
            Err(TrySendError::Disconnected(_)) => Err(Error::new(2, "signed VPN worker stopped")),
        }
    }

    pub fn receive(&self) -> Result<IpRead> {
        match self.incoming.try_recv() {
            Ok(item) if item.generation == self.generation() => Ok(IpRead::Packet(item.bytes)),
            Ok(_) => Ok(IpRead::Progress),
            Err(TryRecvError::Empty) => Ok(IpRead::Idle),
            Err(TryRecvError::Disconnected) => Err(Error::new(2, "signed VPN worker stopped")),
        }
    }

    pub(crate) fn counts(&self) -> (u64, u64, u64) {
        let packets = self.counters.sent.load(Ordering::Acquire);
        (
            packets,
            self.counters.sent_bytes.load(Ordering::Relaxed),
            self.counters.rejected.load(Ordering::Relaxed),
        )
    }

    pub fn statistics(&self) -> TransportStatistics {
        let connected = u32::from(self.generation() != 0);
        let status = self.counters.status.load(Ordering::Acquire);
        TransportStatistics {
            reconnects: self.counters.reconnects.load(Ordering::Relaxed),
            discarded: self.counters.dropped.load(Ordering::Relaxed),
            transport: self.counters.transport.load(Ordering::Relaxed),
            connected,
            status,
            system: self.counters.system.load(Ordering::Relaxed),
        }
    }
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Worker {
    config: Config,
    grant: Grant,
    scope: Scope,
    outbound: Receiver<Queued>,
    inbound: SyncSender<Queued>,
    counters: Arc<Counters>,
    stop: Arc<AtomicBool>,
    generation: u64,
    selected: usize,
}

impl Worker {
    fn run(&mut self, mut session: Session) {
        let mut minimum_epoch = session.peer.epoch;
        loop {
            let Err(error) = self.pump(&mut session) else {
                break;
            };
            self.counters.generation.store(0, Ordering::Release);
            self.counters.error(&error);
            drop(session);
            let Some(replacement) = self.reconnect(minimum_epoch) else {
                break;
            };
            session = replacement;
            minimum_epoch = minimum_epoch.max(session.peer.epoch);
            self.generation += 1;
            self.counters.reconnects.fetch_add(1, Ordering::Relaxed);
            self.counters.activate(self.generation, &session);
        }
        self.counters.generation.store(0, Ordering::Release);
    }

    fn reconnect(&mut self, minimum: u64) -> Option<Session> {
        let mut path = (self.selected + 1) % self.config.paths.len();
        while !self.stop.load(Ordering::Acquire) {
            while self.outbound.try_recv().is_ok() {
                self.counters.dropped.fetch_add(1, Ordering::Relaxed);
            }
            match connect_path(&self.config, path, minimum, &self.stop) {
                Ok((session, grant)) if grant == self.grant => {
                    self.selected = path;
                    return Some(session);
                }
                Ok(_) => self
                    .counters
                    .error(&Error::new(16, "failover VPN grants changed")),
                Err(error) => self.counters.error(&error),
            }
            path = (path + 1) % self.config.paths.len();
            let until = Instant::now() + Duration::from_millis(self.config.retry_ms.into());
            while !self.stop.load(Ordering::Acquire) && Instant::now() < until {
                let remains = until.saturating_duration_since(Instant::now());
                thread::sleep(remains.min(Duration::from_millis(20)));
            }
        }
        None
    }

    fn pump(&self, session: &mut Session) -> Result<()> {
        let timeout = self.config.paths[self.selected].timeout_ms;
        let mut packets = Packets::new(session, self.grant.mtu, true, None);
        let interval = Duration::from_millis(self.config.interface.keepalive_ms.into());
        let dead = interval * 3 + Duration::from_millis(timeout.into());
        let mut last_seen = Instant::now();
        let mut heartbeat = Instant::now();
        while !self.stop.load(Ordering::Acquire) {
            ensure(
                last_seen.elapsed() < dead,
                3,
                "VPN gateway heartbeat expired",
            )?;
            if heartbeat.elapsed() >= interval {
                packets.heartbeat(session, deadline(timeout)?)?;
                heartbeat = Instant::now();
            }
            for _ in 0..8 {
                let item = match self.outbound.try_recv() {
                    Ok(item) => item,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Ok(()),
                };
                if item.generation != self.generation {
                    self.counters.dropped.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if let Err(error) = packets.send(session, &item.bytes, deadline(timeout)?) {
                    self.counters.dropped.fetch_add(1, Ordering::Relaxed);
                    return Err(error);
                }
                self.counters
                    .sent_bytes
                    .fetch_add(item.bytes.len() as u64, Ordering::Relaxed);
                self.counters.sent.fetch_add(1, Ordering::Release);
            }
            match packets.receive(session, Instant::now() + Duration::from_millis(2)) {
                Ok((Received::Packet(bytes), _)) => {
                    last_seen = Instant::now();
                    if self.grant.permits(&bytes, false, &self.scope).is_err() {
                        self.counters.rejected.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    let item = Queued {
                        generation: self.generation,
                        bytes,
                    };
                    match self.inbound.try_send(item) {
                        Ok(()) => {}
                        Err(TrySendError::Full(_)) => {
                            self.counters.dropped.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(TrySendError::Disconnected(_)) => return Ok(()),
                    }
                }
                Ok((Received::Pong | Received::Partial, _)) => last_seen = Instant::now(),
                Ok(_) => {}
                Err(e) if e.code == 3 => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}
