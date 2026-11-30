#[cfg(any(target_os = "linux", test))]
use crate::{
    ensure,
    proxy_ip::{Network, Scope},
};
use crate::{
    vpn::{InterfaceConfig, SignedConfig},
    vpn_wire::Grant,
    Error, Result,
};
#[cfg(any(target_os = "linux", test))]
use std::collections::BTreeSet;
use std::net::IpAddr;
#[cfg(target_os = "linux")]
use std::net::SocketAddr;

#[cfg(target_os = "linux")]
#[path = "vpn_system_linux.rs"]
mod linux;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Full,
    Split,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub mode: Mode,
    pub dns: Vec<IpAddr>,
}

#[cfg(target_os = "linux")]
pub(crate) const DNS_PORTS: [u16; 4] = [53, 853, 5353, 5355];

#[cfg(target_os = "linux")]
pub(crate) fn interface_name(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "lo" | "." | "..")
        && name.len() < 16
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Endpoint {
    pub address: IpAddr,
    pub port: u16,
    pub udp: bool,
}

#[cfg(target_os = "linux")]
impl Endpoint {
    pub fn new(address: SocketAddr, udp: bool) -> Result<Self> {
        let host = address.ip();
        ensure(
            !host.is_unspecified()
                && !host.is_multicast()
                && address.port() != 0
                && host != std::net::Ipv4Addr::BROADCAST
                && !matches!(address, SocketAddr::V6(v6) if v6.scope_id() != 0 || v6.ip().to_ipv4_mapped().is_some())
                && !DNS_PORTS.contains(&address.port()),
            4,
            "managed VPN requires unscoped transport endpoints with non-DNS ports",
        )?;
        Ok(Self {
            address: host,
            port: address.port(),
            udp,
        })
    }

    pub fn protocol(self) -> &'static str {
        if self.udp {
            "udp"
        } else {
            "tcp"
        }
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Route {
    pub network: Network,
    pub source: IpAddr,
}

#[cfg(any(target_os = "linux", test))]
impl Config {
    #[cfg(target_os = "linux")]
    pub(crate) fn endpoints(&self, config: &SignedConfig) -> Result<Vec<Endpoint>> {
        ensure(
            config.interface.create && interface_name(&config.interface.interface),
            4,
            "managed VPN requires a named, newly created TUN interface",
        )?;
        let dns: BTreeSet<_> = self.dns.iter().copied().collect();
        ensure(
            self.dns.len() <= 4 && self.dns.len() == dns.len(),
            4,
            "VPN DNS server count or duplicate address",
        )?;
        ensure(dns.iter().all(|ip| {
            !ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast()
                && *ip != std::net::Ipv4Addr::BROADCAST
                && !matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local() || v6.to_ipv4_mapped().is_some())
        }), 4, "VPN DNS servers must be reachable unicast addresses")?;
        let paths = config
            .paths
            .iter()
            .map(|p| Endpoint::new(p.gateway, !p.kind.is_tls()))
            .collect::<Result<BTreeSet<_>>>()?;
        Ok(paths.into_iter().collect())
    }

    pub(crate) fn routes(&self, grant: &Grant, scope: &Scope) -> Result<Vec<Route>> {
        if self.mode == Mode::Full {
            ensure(
                grant.assignments.iter().all(|a| {
                    grant
                        .routes
                        .iter()
                        .any(|r| a.family() == r.family() && r.prefix == 0)
                }),
                16,
                "full VPN requires a default route grant for each assigned address family",
            )?;
        }
        if !self.dns.is_empty() {
            let permitted = |p| {
                grant.protocols.is_empty()
                    || grant.protocols.contains(&0)
                    || grant.protocols.contains(&p)
            };
            ensure(
                scope.protocol.is_none()
                    && permitted(6)
                    && permitted(17)
                    && self
                        .dns
                        .iter()
                        .all(|&s| grant.routes.iter().any(|r| r.contains(s))),
                16,
                "VPN DNS servers need TCP and UDP routes within the authenticated grant",
            )?;
        }
        grant
            .routes
            .iter()
            .map(|network| {
                let source = grant
                    .assignments
                    .iter()
                    .find(|a| a.family() == network.family())
                    .ok_or(Error::new(16, "VPN route has no assigned source address"))?
                    .address;
                Ok(Route {
                    network: network.clone(),
                    source,
                })
            })
            .collect()
    }
}

pub(crate) struct Guard {
    #[cfg(target_os = "linux")]
    inner: linux::Guard,
}

impl Guard {
    pub fn begin(system: &Config, config: &SignedConfig) -> Result<Self> {
        #[cfg(target_os = "linux")]
        {
            Ok(Self {
                inner: linux::Guard::begin(
                    system.clone(),
                    &config.interface,
                    system.endpoints(config)?,
                )?,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (system, config);
            Err(Error::new(
                6,
                "managed VPN system policy is supported on Linux",
            ))
        }
    }

    pub fn enable(&mut self, interface: &InterfaceConfig, grant: &Grant) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.inner.enable(interface, grant)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (interface, grant);
            Err(Error::new(
                6,
                "managed VPN system policy is supported on Linux",
            ))
        }
    }

    pub fn finish(&mut self) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.inner.finish()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(Error::new(
                6,
                "managed VPN system policy is supported on Linux",
            ))
        }
    }

    pub fn retain(&mut self) {
        #[cfg(target_os = "linux")]
        self.inner.retain();
    }
}

pub(crate) fn recover() -> Result<bool> {
    #[cfg(target_os = "linux")]
    {
        linux::recover()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(Error::new(
            6,
            "managed VPN system policy is supported on Linux",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_dns_and_default_routes_follow_authenticated_grants() {
        let networks = |values: &[&str]| {
            values
                .iter()
                .map(|n| Network::parse(n).unwrap())
                .collect::<Vec<_>>()
        };
        let mut grant = Grant {
            assignments: networks(&["10.0.0.7/32", "fd00::7/128"]),
            routes: networks(&["10.0.0.0/24"]),
            protocols: BTreeSet::new(),
            mtu: 1500,
        };
        let mut settings = Config {
            mode: Mode::Full,
            dns: vec!["10.0.0.1".parse().unwrap()],
        };
        let scope = Scope::default();
        assert!(settings.routes(&grant, &scope).is_err());
        settings.mode = Mode::Split;
        assert_eq!(
            settings.routes(&grant, &scope).unwrap()[0].source,
            "10.0.0.7".parse::<IpAddr>().unwrap()
        );
        assert!(settings
            .routes(
                &grant,
                &Scope {
                    target: None,
                    protocol: Some(17)
                }
            )
            .is_err());
        grant.protocols.insert(17);
        assert!(settings.routes(&grant, &scope).is_err());
        grant.protocols.insert(6);
        settings.dns.push("192.0.2.53".parse().unwrap());
        assert!(settings.routes(&grant, &scope).is_err());
        grant.routes = networks(&["0.0.0.0/0", "::/0"]);
        settings.mode = Mode::Full;
        assert_eq!(settings.routes(&grant, &scope).unwrap().len(), 2);
    }
}
