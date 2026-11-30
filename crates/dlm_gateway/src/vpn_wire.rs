use crate::{
    capsule, deadline, ensure,
    protocol::{self, Decoder, Session},
    proxy_ip::{self, Network, Scope},
    transport::Kind,
    Error, Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    time::{Duration, Instant},
};

pub(crate) const MAX_MTU: u32 = 9000;
const MAGIC: &[u8; 4] = b"DVP1";
const OPEN: u8 = 1;
const GRANT: u8 = 2;
const PACKET: u8 = 3;
const PING: u8 = 4;
const PONG: u8 = 5;
const DENIED: u8 = 6;
const HEADER: usize = 5;
const FRAGMENT_HEADER: usize = HEADER + 12;
const RECORD_OVERHEAD: usize = 40;
const ASSEMBLIES: usize = 16;
const ASSEMBLY_TTL: Duration = Duration::from_secs(1);

fn message(kind: u8) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.push(kind);
    out
}

fn split(bytes: &[u8]) -> Result<(u8, &[u8])> {
    ensure(
        bytes.len() >= HEADER && bytes.starts_with(MAGIC),
        11,
        "invalid signed VPN message",
    )?;
    Ok((bytes[4], &bytes[HEADER..]))
}

pub(crate) fn scope(target: &str) -> Result<Scope> {
    let (prefix, protocol) = target
        .split_once(',')
        .ok_or(Error::new(4, "VPN target requires prefix,protocol"))?;
    Scope::parse(&capsule::percent_encode(prefix), protocol)
}

pub(crate) fn is_host(network: &Network) -> bool {
    let ip = network.address;
    network.prefix == if ip.is_ipv4() { 32 } else { 128 }
        && !ip.is_unspecified()
        && !ip.is_loopback()
        && !ip.is_multicast()
        && ip != std::net::Ipv4Addr::BROADCAST
        && !matches!(ip, IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Grant {
    pub assignments: Vec<Network>,
    pub routes: Vec<Network>,
    pub protocols: BTreeSet<u8>,
    pub mtu: u32,
}

impl Grant {
    pub fn new(
        mut assignments: Vec<Network>,
        routes: &[Network],
        protocols: &BTreeSet<u8>,
        scope: &Scope,
        mtu: u32,
    ) -> Result<Self> {
        let mut routes: Vec<_> = routes
            .iter()
            .filter_map(|route| {
                if !assignments.iter().any(|a| a.family() == route.family()) {
                    return None;
                }
                match &scope.target {
                    None => Some(route.clone()),
                    Some(target)
                        if route.prefix <= target.prefix && route.contains(target.address) =>
                    {
                        Some(target.clone())
                    }
                    Some(target)
                        if target.contains(route.address) && target.prefix <= route.prefix =>
                    {
                        Some(route.clone())
                    }
                    Some(_) => None,
                }
            })
            .collect();
        assignments.sort_by_key(|n| n.address);
        routes.sort_by_key(|n| (n.address, n.prefix));
        routes.dedup();
        ensure(
            scope.protocol.is_none_or(|p| {
                protocols.is_empty()
                    || protocols.contains(&0)
                    || protocols.contains(&p)
                    || matches!(p, 1 | 58)
            }),
            16,
            "VPN protocol is outside the server grant",
        )?;
        let value = Self {
            assignments,
            routes,
            protocols: protocols.clone(),
            mtu,
        };
        value.validate()?;
        Ok(value)
    }

    fn validate(&self) -> Result<()> {
        ensure(
            (576..=MAX_MTU).contains(&self.mtu)
                && (1..=2).contains(&self.assignments.len())
                && self.assignments.iter().all(is_host)
                && self
                    .assignments
                    .windows(2)
                    .all(|a| a[0].family() < a[1].family())
                && (1..=16).contains(&self.routes.len())
                && self
                    .routes
                    .windows(2)
                    .all(|a| (a[0].address, a[0].prefix) < (a[1].address, a[1].prefix))
                && self
                    .routes
                    .iter()
                    .all(|r| self.assignments.iter().any(|a| a.family() == r.family()))
                && (self.mtu >= 1280 || self.assignments.iter().all(|a| a.address.is_ipv4())),
            16,
            "invalid VPN address, route or MTU grant",
        )
    }

    pub fn permits(&self, bytes: &[u8], outgoing: bool, scope: &Scope) -> Result<()> {
        ensure(
            bytes.len() <= self.mtu as usize,
            7,
            "packet exceeds negotiated VPN MTU",
        )?;
        proxy_ip::permits(
            &self.assignments,
            &self.routes,
            &self.protocols,
            bytes,
            outgoing,
            scope,
        )
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = message(GRANT);
        out.extend_from_slice(&(self.mtu as u16).to_be_bytes());
        for networks in [&self.assignments, &self.routes] {
            out.push(networks.len() as u8);
            for net in networks {
                out.extend_from_slice(&[net.family(), net.prefix]);
                out.extend(net.bytes());
            }
        }
        let mut mask = [0u8; 32];
        for &p in &self.protocols {
            mask[p as usize / 8] |= 1 << (p % 8);
        }
        out.extend_from_slice(&mask);
        out
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let (kind, body) = split(bytes)?;
        if kind == DENIED {
            ensure(body.is_empty(), 11, "invalid VPN denial")?;
            return Err(Error::new(16, "VPN access or requested grant denied"));
        }
        ensure(kind == GRANT, 11, "VPN grant expected")?;
        let mut input = Decoder::new(body);
        let mtu = u32::from(input.u16()?);
        let assignments = networks(&mut input, 2)?;
        let routes = networks(&mut input, 16)?;
        let mask = input.take(32)?;
        let protocols = (0..=u8::MAX)
            .filter(|&p| mask[p as usize / 8] & (1 << (p % 8)) != 0)
            .collect();
        input.end()?;
        let grant = Self {
            assignments,
            routes,
            protocols,
            mtu,
        };
        grant.validate()?;
        Ok(grant)
    }
}

fn networks(input: &mut Decoder<'_>, maximum: usize) -> Result<Vec<Network>> {
    let count = input.take(1)?[0] as usize;
    ensure(
        (1..=maximum).contains(&count),
        7,
        "VPN network count out of bounds",
    )?;
    let mut networks = Vec::with_capacity(count);
    for _ in 0..count {
        let field = input.take(2)?;
        let address = match field[0] {
            4 => IpAddr::from(<[u8; 4]>::try_from(input.take(4)?).unwrap()),
            6 => IpAddr::from(<[u8; 16]>::try_from(input.take(16)?).unwrap()),
            _ => return Err(Error::new(11, "invalid VPN address family")),
        };
        networks.push(Network::parse(&format!("{address}/{}", field[1]))?);
    }
    Ok(networks)
}

pub(crate) fn open(session: &mut Session, target: &str, mtu: u32, timeout: u32) -> Result<Grant> {
    let mut request = message(OPEN);
    request.extend_from_slice(&(mtu as u16).to_be_bytes());
    request.extend_from_slice(target.as_bytes());
    let wire = session.encode(protocol::REQUEST, &request)?;
    let end = deadline(timeout)?;
    let unreliable = session.channel.kind == Kind::QuicDatagram;
    loop {
        session.send_wire(&wire, end)?;
        let attempt = if unreliable {
            end.min(Instant::now() + Duration::from_millis(200))
        } else {
            end
        };
        match session.receive_wire(attempt) {
            Ok(reply) => {
                let grant = Grant::decode(&session.decode(&reply, protocol::RESPONSE)?)?;
                ensure(
                    grant.mtu <= mtu,
                    16,
                    "VPN gateway widened the requested MTU",
                )?;
                let scope = scope(target)?;
                ensure(
                    grant.routes.iter().all(|r| {
                        scope
                            .target
                            .as_ref()
                            .is_none_or(|s| s.prefix <= r.prefix && s.contains(r.address))
                    }),
                    16,
                    "VPN gateway widened the requested route scope",
                )?;
                return Ok(grant);
            }
            Err(e) if unreliable && e.code == 3 && Instant::now() < end => continue,
            Err(e) => return Err(e),
        }
    }
}

pub(crate) fn read_open(session: &mut Session, timeout: u32) -> Result<(Vec<u8>, Scope, u32)> {
    let wire = session.receive_wire(deadline(timeout)?)?;
    let plain = session.decode(&wire, protocol::REQUEST)?;
    let (kind, body) = split(&plain)?;
    ensure(
        kind == OPEN && (3..=259).contains(&body.len()),
        11,
        "VPN open request expected",
    )?;
    let mtu = u32::from(u16::from_be_bytes(body[..2].try_into().unwrap()));
    ensure((576..=MAX_MTU).contains(&mtu), 4, "VPN MTU out of bounds")?;
    let target = std::str::from_utf8(&body[2..])
        .map_err(|_| Error::new(11, "invalid VPN scope encoding"))?;
    Ok((wire, scope(target)?, mtu))
}

pub(crate) fn send_grant(
    session: &mut Session,
    grant: Option<&Grant>,
    end: Instant,
) -> Result<Vec<u8>> {
    let body = grant.map_or_else(|| message(DENIED), Grant::encode);
    let wire = session.encode(protocol::RESPONSE, &body)?;
    session.send_wire(&wire, end)?;
    Ok(wire)
}

struct Assembly {
    size: usize,
    deadline: Instant,
    remaining: usize,
    data: Vec<u8>,
    received: u32,
}

#[derive(Default)]
struct Fragments {
    pending: BTreeMap<u64, Assembly>,
    latest: u64,
    seen: u64,
}

impl Fragments {
    fn insert(&mut self, body: &[u8], chunk: usize, mtu: u32) -> Result<Option<Vec<u8>>> {
        let mut input = Decoder::new(body);
        let id = input.u64()?;
        let size = usize::from(input.u16()?);
        let offset = usize::from(input.u16()?);
        let bytes = input.take(body.len() - (FRAGMENT_HEADER - HEADER))?;
        ensure(
            id > 0
                && size <= mtu as usize
                && offset < size
                && offset % chunk == 0
                && bytes.len() == chunk.min(size - offset),
            11,
            "invalid signed VPN fragment",
        )?;
        if id <= self.latest {
            let age = self.latest - id;
            if age >= 64 || self.seen & (1u64 << age) != 0 {
                return Ok(None);
            }
        }
        let now = Instant::now();
        self.pending.retain(|_, v| v.deadline > now);
        if self.pending.len() >= ASSEMBLIES && !self.pending.contains_key(&id) {
            self.pending.pop_first();
        }
        let packet = self.pending.entry(id).or_insert_with(|| Assembly {
            size,
            deadline: now + ASSEMBLY_TTL,
            remaining: size,
            data: vec![0; size],
            received: 0,
        });
        ensure(
            packet.size == size,
            11,
            "VPN fragments disagree on packet size",
        )?;
        let bit = 1u32 << (offset / chunk);
        if packet.received & bit != 0 {
            return Ok(None);
        }
        packet.received |= bit;
        packet.data[offset..offset + bytes.len()].copy_from_slice(bytes);
        packet.remaining -= bytes.len();
        if packet.remaining != 0 {
            return Ok(None);
        }
        if id > self.latest {
            self.seen = self
                .seen
                .checked_shl((id - self.latest).min(64) as u32)
                .unwrap_or(0);
            self.latest = id;
        }
        self.seen |= 1 << (self.latest - id);
        Ok(self.pending.remove(&id).map(|complete| complete.data))
    }
}

pub(crate) enum Received {
    Packet(Vec<u8>),
    Ping,
    Pong,
    Partial,
    Ignored,
}

pub(crate) struct Packets {
    send: u64,
    fragments: Fragments,
    chunk: usize,
    mtu: u32,
    direction: u32,
    open_reply: Option<(Vec<u8>, Vec<u8>)>,
}

impl Packets {
    pub fn new(
        session: &Session,
        mtu: u32,
        client: bool,
        open_reply: Option<(Vec<u8>, Vec<u8>)>,
    ) -> Self {
        Self {
            send: 0,
            fragments: Fragments::default(),
            chunk: session.maximum_data() - FRAGMENT_HEADER,
            mtu,
            direction: if client {
                protocol::REQUEST
            } else {
                protocol::RESPONSE
            },
            open_reply,
        }
    }

    pub fn send(&mut self, session: &mut Session, bytes: &[u8], end: Instant) -> Result<()> {
        ensure(
            !bytes.is_empty() && bytes.len() <= self.mtu as usize,
            7,
            "VPN packet MTU exceeded",
        )?;
        self.send = self
            .send
            .checked_add(1)
            .ok_or(Error::new(7, "VPN packet IDs exhausted"))?;
        for (index, piece) in bytes.chunks(self.chunk).enumerate() {
            let mut fragment = message(PACKET);
            fragment.extend_from_slice(&self.send.to_be_bytes());
            fragment.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
            fragment.extend_from_slice(&((index * self.chunk) as u16).to_be_bytes());
            fragment.extend_from_slice(piece);
            let wire = session.encode(self.direction, &fragment)?;
            session.send_wire(&wire, end)?;
        }
        Ok(())
    }
    pub fn packet_cost(&self, size: usize) -> usize {
        size + size.div_ceil(self.chunk) * (FRAGMENT_HEADER + RECORD_OVERHEAD)
    }

    pub fn heartbeat_cost(&self) -> usize {
        HEADER + RECORD_OVERHEAD
    }

    pub fn heartbeat(&self, session: &mut Session, end: Instant) -> Result<()> {
        let wire = session.encode(
            self.direction,
            &message(if self.direction == protocol::REQUEST {
                PING
            } else {
                PONG
            }),
        )?;
        session.send_wire(&wire, end)
    }

    pub fn receive(&mut self, session: &mut Session, end: Instant) -> Result<(Received, usize)> {
        let wire = session.receive_wire(end)?;
        if let Some((request, response)) = &self.open_reply {
            if &wire == request {
                session.send_wire(response, end)?;
                return Ok((Received::Ignored, wire.len() + response.len()));
            }
        }
        let direction = if self.direction == protocol::REQUEST {
            protocol::RESPONSE
        } else {
            protocol::REQUEST
        };
        let plain = match session.decode(&wire, direction) {
            Ok(plain) => plain,
            Err(e) if e.code == 13 => return Ok((Received::Ignored, wire.len())),
            Err(e) => return Err(e),
        };
        let (kind, body) = split(&plain)?;
        let received = match kind {
            PACKET => self
                .fragments
                .insert(body, self.chunk, self.mtu)?
                .map_or(Received::Partial, Received::Packet),
            PING if direction == protocol::REQUEST && body.is_empty() => Received::Ping,
            PONG if direction == protocol::RESPONSE && body.is_empty() => Received::Pong,
            _ => return Err(Error::new(11, "unexpected signed VPN record")),
        };
        Ok((received, wire.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vpn_fragments_reorder_and_reject_repeated_packet_ids() {
        fn part(id: u64, size: u16, offset: u16, bytes: &[u8]) -> Vec<u8> {
            let mut wire = id.to_be_bytes().to_vec();
            wire.extend_from_slice(&size.to_be_bytes());
            wire.extend_from_slice(&offset.to_be_bytes());
            wire.extend_from_slice(bytes);
            wire
        }
        let mut fragments = Fragments::default();
        let last = part(2, 1500, 1000, &[9; 500]);
        let first = part(2, 1500, 0, &[7; 500]);
        let middle = part(2, 1500, 500, &[8; 500]);
        assert!(fragments.insert(&last, 500, 1500).unwrap().is_none());
        assert!(fragments.insert(&last, 500, 1500).unwrap().is_none());
        assert!(fragments.insert(&first, 500, 1500).unwrap().is_none());
        let joined = fragments.insert(&middle, 500, 1500).unwrap().unwrap();
        assert_eq!(joined, [[7; 500].as_slice(), &[8; 500], &[9; 500]].concat());
        assert!(fragments.insert(&middle, 500, 1500).unwrap().is_none());
        assert!(fragments
            .insert(&part(3, 1501, 0, &[0; 500]), 500, 1500)
            .is_err());
        for id in 3..=40 {
            assert!(fragments
                .insert(&part(id, 1500, 0, &[0; 500]), 500, 1500)
                .unwrap()
                .is_none());
        }
        assert_eq!(fragments.pending.len(), ASSEMBLIES);
        assert!(fragments
            .insert(&part(1, 20, 0, &[1; 20]), 500, 1500)
            .unwrap()
            .is_some());
    }
}
