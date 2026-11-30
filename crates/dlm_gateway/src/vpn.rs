pub use crate::vpn_client::{Config as SignedConfig, TransportStatistics};
pub use crate::vpn_system::{Config as SystemConfig, Mode as SystemMode};
use crate::{
    capsule, ensure,
    proxy::{ClientConfig, IpRead, Mode, Network, Tunnel},
    proxy_ip::Device,
    vpn_client::{self, SendState},
    vpn_system, Error, Result,
};
use std::{
    sync::{atomic::AtomicBool, Arc},
    thread,
    time::{Duration, Instant},
};

const POLL_STEPS: usize = 32;
const KEEPALIVE_CAPSULE: u64 = 0x17;

#[derive(Clone, Debug)]
pub struct Config {
    pub proxy: ClientConfig,
    pub target: String,
    pub interface: String,
    pub library: String,
    pub create: bool,
    pub mtu: u32,
    pub keepalive_ms: u32,
}
impl Config {
    pub(crate) fn interface(&self) -> InterfaceConfig {
        InterfaceConfig {
            target: self.target.clone(),
            interface: self.interface.clone(),
            library: self.library.clone(),
            create: self.create,
            mtu: self.mtu,
            keepalive_ms: self.keepalive_ms,
        }
    }
}

#[derive(Clone, Debug)]
pub struct InterfaceConfig {
    pub target: String,
    pub interface: String,
    pub library: String,
    pub create: bool,
    pub mtu: u32,
    pub keepalive_ms: u32,
}

impl InterfaceConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure(
            self.interface.len() <= 63 && (self.create || !self.interface.is_empty()),
            4,
            "existing VPN mode requires a valid interface name",
        )?;
        ensure(
            !self.target.is_empty()
                && self.target.len() <= 1024
                && (576..=65535).contains(&self.mtu)
                && self.keepalive_ms <= 60000,
            4,
            "VPN target, MTU or keepalive out of bounds",
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Statistics {
    pub outgoing: u64,
    pub incoming: u64,
    pub sent_bytes: u64,
    pub received_bytes: u64,
    pub rejected_outgoing: u64,
    pub rejected_incoming: u64,
    pub blocked_outgoing: u64,
    pub blocked_incoming: u64,
    pub pending: usize,
    pub mtu: u32,
    pub status: i32,
    pub system: i32,
}

struct PendingWrite {
    wire: Vec<u8>,
    offset: usize,
    packet: usize,
    expires: Instant,
}

enum Link {
    ConnectIp(Tunnel),
    Signed(vpn_client::Link),
}

pub struct Vpn {
    link: Link,
    device: Option<Device>,
    name: String,
    outgoing: Option<PendingWrite>,
    incoming: Option<Vec<u8>>,
    stats: Statistics,
    failure: Option<Error>,
    write_timeout: Duration,
    keepalive: Duration,
    last_write: Instant,
    generation: u64,
    system: Option<vpn_system::Guard>,
}
impl Vpn {
    pub fn connect(config: &Config) -> Result<Self> {
        let interface = config.interface();
        interface.validate()?;
        let tunnel = Tunnel::connect(&config.proxy, Mode::Ip, &config.target, None)?;
        let device = Device::open_vpn(&interface, &tunnel.assignments)?;
        Self::new(
            Link::ConnectIp(tunnel),
            device,
            &interface,
            config.proxy.timeout_ms,
        )
    }
    #[cfg(all(unix, test))]
    pub(crate) fn with_device(tunnel: Tunnel, device: Device, config: &Config) -> Result<Self> {
        Self::new(
            Link::ConnectIp(tunnel),
            device,
            &config.interface(),
            config.proxy.timeout_ms,
        )
    }
    pub fn connect_signed(config: &SignedConfig) -> Result<Self> {
        Self::open_signed(config, None, Device::open_vpn)
    }
    pub fn connect_managed(config: &SignedConfig, system: &SystemConfig) -> Result<Self> {
        Self::open_signed(config, Some(system), Device::open_vpn)
    }
    #[cfg(all(unix, test))]
    pub(crate) fn with_signed_device(config: &SignedConfig, device: Device) -> Result<Self> {
        Self::open_signed(config, None, |_, _| Ok(device))
    }
    fn open_signed(
        config: &SignedConfig,
        system: Option<&SystemConfig>,
        open_device: impl FnOnce(&InterfaceConfig, &[Network]) -> Result<Device>,
    ) -> Result<Self> {
        config.validate()?;
        let mut guard = system
            .map(|system| vpn_system::Guard::begin(system, config))
            .transpose()?;
        let stop = Arc::new(AtomicBool::new(false));
        let mut last = Error::new(17, "no configured signed VPN path is available");
        for (path, settings) in config.paths.iter().enumerate() {
            match vpn_client::connect_path(config, path, 0, &stop) {
                Ok((session, grant)) => {
                    let mut interface = config.interface.clone();
                    interface.mtu = grant.mtu;
                    let device = open_device(&interface, &grant.assignments)?;
                    let link = vpn_client::Link::start(config.clone(), session, grant, path, stop)?;
                    if let Some(policy) = &mut guard {
                        ensure(
                            device.name()? == interface.interface,
                            5,
                            "OS returned a different VPN interface name",
                        )?;
                        policy.enable(&interface, &link.grant)?;
                    }
                    let mut vpn =
                        Self::new(Link::Signed(link), device, &interface, settings.timeout_ms)?;
                    vpn.system = guard;
                    return Ok(vpn);
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }
    fn new(link: Link, device: Device, config: &InterfaceConfig, timeout: u32) -> Result<Self> {
        Ok(Self {
            link,
            name: device.name()?,
            device: Some(device),
            outgoing: None,
            incoming: None,
            stats: Statistics {
                mtu: config.mtu,
                ..Default::default()
            },
            failure: None,
            write_timeout: Duration::from_millis(timeout.into()),
            keepalive: Duration::from_millis(config.keepalive_ms.into()),
            last_write: Instant::now(),
            generation: 1,
            system: None,
        })
    }
    pub fn shutdown(&mut self) -> Result<()> {
        if self.device.is_some() {
            match &mut self.link {
                Link::ConnectIp(tunnel) => tunnel.cancel(),
                Link::Signed(link) => link.shutdown(),
            }
            drop(self.device.take());
        }
        if let Some(policy) = &mut self.system {
            policy.finish()?;
        }
        self.system = None;
        Ok(())
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn has_system_policy(&self) -> bool {
        self.system.is_some()
    }
    pub fn assignments(&self) -> &[Network] {
        match &self.link {
            Link::ConnectIp(tunnel) => &tunnel.assignments,
            Link::Signed(link) => &link.grant.assignments,
        }
    }
    pub fn statistics(&self) -> Statistics {
        let mut stats = self.stats;
        if let Link::Signed(link) = &self.link {
            let (sent, bytes, rejected) = link.counts();
            stats.outgoing = sent;
            stats.sent_bytes = bytes;
            stats.rejected_incoming = stats.rejected_incoming.saturating_add(rejected);
        }
        Statistics {
            pending: self.incoming.as_ref().map_or(0, Vec::len)
                + self.outgoing.as_ref().map_or(0, |p| p.packet),
            ..stats
        }
    }
    pub fn transport_statistics(&self) -> TransportStatistics {
        let mut stats = match &self.link {
            Link::ConnectIp(_) => TransportStatistics {
                transport: crate::transport::Kind::Tls.binding(),
                connected: 1,
                ..Default::default()
            },
            Link::Signed(link) => link.statistics(),
        };
        if let Some(error) = &self.failure {
            stats.connected = 0;
            stats.status = error.code;
            stats.system = error.system;
        }
        if self.device.is_none() {
            stats.connected = 0;
        }
        stats
    }
    pub fn poll(&mut self, timeout_ms: u32) -> Result<usize> {
        ensure(timeout_ms <= 60000, 4, "VPN poll timeout out of bounds")?;
        ensure(self.device.is_some(), 2, "VPN is stopped")?;
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let end = Instant::now() + Duration::from_millis(timeout_ms.into());
        loop {
            match self.step() {
                Ok((count, worked)) => {
                    let remaining = end.saturating_duration_since(Instant::now());
                    if worked || remaining.is_zero() {
                        return Ok(count);
                    }
                    thread::sleep(remaining.min(Duration::from_millis(1)));
                }
                Err(error) => {
                    self.stats.status = error.code;
                    self.stats.system = error.system;
                    self.failure = Some(error.clone());
                    return Err(error);
                }
            }
        }
    }
    fn step(&mut self) -> Result<(usize, bool)> {
        let mut worked = false;
        let (incoming, outgoing) = (self.stats.incoming, self.stats.outgoing);
        for _ in 0..POLL_STEPS {
            if let Link::Signed(link) = &self.link {
                let current = link.generation();
                if current != self.generation {
                    self.incoming = None;
                    self.outgoing = None;
                    self.generation = current;
                }
            }
            let read = self.read_once()?;
            let write = self.write_once()?;
            if !(read || write) {
                break;
            }
            worked = true;
        }
        if let Link::Signed(link) = &self.link {
            self.stats.outgoing = link.counts().0;
        }
        let count = (self.stats.incoming - incoming) + (self.stats.outgoing - outgoing);
        Ok((count as usize, worked || count != 0))
    }
    fn read_once(&mut self) -> Result<bool> {
        if self.incoming.is_none() {
            let received = match &mut self.link {
                Link::ConnectIp(tunnel) => tunnel.poll_ip_read()?,
                Link::Signed(link) => link.receive()?,
            };
            match received {
                IpRead::Idle => return Ok(false),
                IpRead::Progress => return Ok(true),
                IpRead::Packet(data) if data.len() <= self.stats.mtu as usize => {
                    self.incoming = Some(data);
                }
                IpRead::Packet(_) | IpRead::Rejected => {
                    self.stats.rejected_incoming = self.stats.rejected_incoming.saturating_add(1);
                    return Ok(true);
                }
            }
        }
        let data = self.incoming.as_ref().unwrap();
        if !self.device.as_mut().unwrap().send(data)? {
            self.stats.blocked_incoming = self.stats.blocked_incoming.saturating_add(1);
            return Ok(false);
        }
        self.stats.incoming = self.stats.incoming.saturating_add(1);
        self.stats.received_bytes = self.stats.received_bytes.saturating_add(data.len() as u64);
        self.incoming = None;
        Ok(true)
    }
    fn write_once(&mut self) -> Result<bool> {
        if self.outgoing.is_none() {
            let (wire, packet) = match self.device.as_mut().unwrap().receive() {
                Ok(Some(data)) if data.len() <= self.stats.mtu as usize => {
                    let size = data.len();
                    match match &self.link {
                        Link::ConnectIp(tunnel) => tunnel.ip_wire(&data),
                        Link::Signed(link) => {
                            link.grant.permits(&data, true, &link.scope).map(|()| data)
                        }
                    } {
                        Ok(wire) => (wire, size),
                        Err(e) if matches!(e.code, 7 | 11 | 16) => {
                            return Ok(self.reject_outgoing())
                        }
                        Err(e) => return Err(e),
                    }
                }
                Ok(Some(_)) => return Ok(self.reject_outgoing()),
                Err(e) if matches!(e.code, 7 | 11) => return Ok(self.reject_outgoing()),
                Err(e) => return Err(e),
                Ok(None)
                    if matches!(self.link, Link::ConnectIp(_))
                        && !self.keepalive.is_zero()
                        && self.last_write.elapsed() >= self.keepalive =>
                {
                    (capsule::encode(KEEPALIVE_CAPSULE, &[])?, 0)
                }
                Ok(None) => return Ok(false),
            };
            self.outgoing = Some(PendingWrite {
                wire,
                offset: 0,
                packet,
                expires: Instant::now() + self.write_timeout,
            });
        }
        let send = self.outgoing.as_mut().unwrap();
        let tunnel = match &mut self.link {
            Link::ConnectIp(tunnel) => tunnel,
            Link::Signed(link) => {
                match link.queue(&mut send.wire)? {
                    SendState::Accepted => {
                        self.outgoing = None;
                    }
                    SendState::Offline => {
                        self.outgoing = None;
                        return Ok(self.reject_outgoing());
                    }
                    SendState::Blocked => {
                        self.stats.blocked_outgoing = self.stats.blocked_outgoing.saturating_add(1);
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
        };
        ensure(
            Instant::now() < send.expires,
            3,
            "VPN transport write deadline expired",
        )?;
        let count = tunnel.poll_ip_write(&send.wire[send.offset..])?;
        if count == 0 {
            self.stats.blocked_outgoing = self.stats.blocked_outgoing.saturating_add(1);
            return Ok(false);
        }
        send.offset += count;
        if send.offset == send.wire.len() {
            self.last_write = Instant::now();
            if send.packet != 0 {
                self.stats.outgoing = self.stats.outgoing.saturating_add(1);
                self.stats.sent_bytes = self.stats.sent_bytes.saturating_add(send.packet as u64);
            }
            self.outgoing = None;
        }
        Ok(true)
    }
    fn reject_outgoing(&mut self) -> bool {
        self.stats.rejected_outgoing = self.stats.rejected_outgoing.saturating_add(1);
        true
    }
}

impl Drop for Vpn {
    fn drop(&mut self) {
        if self.device.is_some()
            && self.failure.is_none()
            && !std::thread::panicking()
            && self.shutdown().is_ok()
        {
            return;
        }
        if let Some(policy) = &mut self.system {
            policy.retain();
        }
    }
}

pub fn recover_system() -> Result<bool> {
    vpn_system::recover()
}
