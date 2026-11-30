use super::{interface_name, Config, Endpoint, Mode, Route, DNS_PORTS};
use crate::{
    crypto, ensure,
    identity::{hex, read_bounded, replace, sync_parent, unhex, write_new},
    vpn::InterfaceConfig,
    vpn_wire::{self, Grant},
    Error, Result,
};
use std::{
    ffi::{c_char, CString},
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    net::{IpAddr, SocketAddr},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const STATE_DIRECTORY: &str = "/run/dlm-vpn";
const STATE_MAGIC: &str = "DLN-VPN-LINUX-1";
const ROUTE_PROTOCOL: &str = "223";
const FIRST_PRIORITY: u32 = 1100;
const OVERLAY_PRIORITY: u32 = FIRST_PRIORITY + 6;
const TABLE_PREFIX: u32 = 0x5500_0000;
const OUTPUT_BOUND: usize = 1 << 20;

extern "C" {
    fn geteuid() -> u32;
    fn if_nametoindex(name: *const c_char) -> u32;
}

fn interface_index(name: &str) -> u32 {
    CString::new(name).map_or(0, |name| unsafe { if_nametoindex(name.as_ptr()) })
}

struct Response {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Response {
    fn check(self, message: &'static str) -> Result<Self> {
        if self.code == 0 {
            Ok(self)
        } else {
            Err(Error {
                code: 5,
                system: self.code,
                message,
            })
        }
    }

    fn missing_table(&self) -> bool {
        self.stderr.contains("FIB table does not exist")
    }

    fn missing_rule(&self) -> bool {
        self.stderr.lines().any(|line| {
            matches!(
                line,
                "RTNETLINK answers: No such file or directory"
                    | "RTNETLINK answers: No such process"
            )
        })
    }
}

fn tool(name: &str) -> Result<PathBuf> {
    ["/usr/sbin", "/usr/bin", "/sbin", "/bin"]
        .iter()
        .map(|p| Path::new(p).join(name))
        .find(|p| p.is_file())
        .ok_or(Error::new(
            6,
            "managed VPN requires iproute2, nftables, and resolvectl for DNS",
        ))
}

fn command(binary: &Path, args: &[&str], input: Option<&str>) -> Result<Response> {
    let mut child = Command::new(binary)
        .args(args)
        .env_clear()
        .env("LC_ALL", "C")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    fn read_pipe(pipe: impl Read) -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        pipe.take(OUTPUT_BOUND as u64 + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    thread::scope(|scope| {
        let out = scope.spawn(|| read_pipe(stdout));
        let err = scope.spawn(|| read_pipe(stderr));
        let write = match (child.stdin.take(), input) {
            (Some(mut fd), Some(bytes)) => fd.write_all(bytes.as_bytes()),
            _ => Ok(()),
        };
        let until = Instant::now() + Duration::from_secs(12);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(4)),
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(match other {
                        Err(e) => e.into(),
                        _ => Error::new(3, "VPN system command timed out"),
                    });
                }
            }
        }?;
        if status.success() {
            write?;
        }
        let stdout = out
            .join()
            .map_err(|_| Error::new(5, "VPN command output reader stopped"))??;
        let stderr = err
            .join()
            .map_err(|_| Error::new(5, "VPN command error reader stopped"))??;
        ensure(
            stdout.len() <= OUTPUT_BOUND && stderr.len() <= OUTPUT_BOUND,
            7,
            "VPN system command output exceeded its limit",
        )?;
        Ok(Response {
            code: status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    })
}

struct Tools {
    ip: PathBuf,
    nft: PathBuf,
}

impl Tools {
    fn new() -> Result<Self> {
        Ok(Self {
            ip: tool("ip")?,
            nft: tool("nft")?,
        })
    }

    fn ip(&self, v4: bool, args: &[&str]) -> Result<Response> {
        let mut argv = vec![if v4 { "-4" } else { "-6" }, "-o", "-N"];
        argv.extend_from_slice(args);
        command(&self.ip, &argv, None)
    }

    fn nft(&self, rules: &str) -> Result<()> {
        command(&self.nft, &["-f", "-"], Some(rules))?.check("VPN firewall transaction failed")?;
        Ok(())
    }

    fn tables(&self) -> Result<String> {
        Ok(command(&self.nft, &["-n", "list", "tables", "inet"], None)?
            .check("cannot inspect Linux VPN firewall tables")?
            .stdout)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct State {
    token: [u8; 16],
    interface: String,
    index: u32,
    dns: bool,
    endpoints: Vec<Endpoint>,
}

impl State {
    fn nft_name(&self) -> String {
        format!("dlm_vpn_{}", hex(&self.token))
    }

    fn table(&self) -> String {
        (TABLE_PREFIX | (u32::from_be_bytes(self.token[..4].try_into().unwrap()) & 0x00ff_ffff))
            .to_string()
    }

    fn encode(&self) -> String {
        let mut data = format!(
            "{STATE_MAGIC}\n{}\n{}\n{}\n{}\n",
            hex(&self.token),
            self.interface,
            self.index,
            u8::from(self.dns)
        );
        for endpoint in &self.endpoints {
            data.push_str(&format!(
                "{},{}\n",
                endpoint.protocol(),
                SocketAddr::new(endpoint.address, endpoint.port)
            ));
        }
        data
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes)
            .map_err(|_| Error::new(11, "invalid VPN recovery state text"))?;
        let mut lines = text.lines();
        ensure(
            lines.next() == Some(STATE_MAGIC),
            11,
            "unrecognized VPN recovery state",
        )?;
        let token = unhex(lines.next().unwrap_or_default())?;
        let interface = lines
            .next()
            .filter(|s| interface_name(s))
            .ok_or(Error::new(11, "invalid VPN recovery interface"))?
            .into();
        let index = lines
            .next()
            .unwrap_or_default()
            .parse()
            .map_err(|_| Error::new(11, "invalid VPN recovery interface index"))?;
        let dns = match lines.next() {
            Some("0") => false,
            Some("1") if index != 0 => true,
            _ => return Err(Error::new(11, "invalid VPN resolver recovery state")),
        };
        let mut endpoints = Vec::new();
        for line in lines {
            let (protocol, address) = line
                .split_once(',')
                .ok_or(Error::new(11, "invalid VPN recovery endpoint"))?;
            ensure(
                matches!(protocol, "tcp" | "udp") && endpoints.len() < 6,
                11,
                "invalid VPN recovery endpoint protocol or count",
            )?;
            let address = address
                .parse()
                .map_err(|_| Error::new(11, "invalid VPN recovery endpoint address"))?;
            let endpoint = Endpoint::new(address, protocol == "udp")?;
            ensure(
                endpoints.last().is_none_or(|prev| *prev < endpoint),
                11,
                "invalid VPN recovery endpoint order",
            )?;
            endpoints.push(endpoint);
        }
        ensure(!endpoints.is_empty(), 11, "empty VPN recovery endpoints")?;
        Ok(Self {
            token,
            interface,
            index,
            dns,
            endpoints,
        })
    }

    fn firewall(&self, mode: Mode, routes: &[Route], create: bool) -> String {
        let table = self.nft_name();
        let mut rules = String::new();
        if create {
            rules.push_str(&format!("create table inet {table}\ncreate chain inet {table} output {{ type filter hook output priority 300; policy accept; }}\ncreate chain inet {table} forward {{ type filter hook forward priority 300; policy accept; }}\n"));
        } else {
            rules.push_str(&format!(
                "flush chain inet {table} output\nflush chain inet {table} forward\n"
            ));
        }
        let mut rule = |chain: &str, expr: &str| {
            rules.push_str(&format!("add rule inet {table} {chain} {expr}\n"))
        };
        rule("output", "oifname \"lo\" accept");
        if self.index != 0 {
            for (family, version) in [(true, "ipv4"), (false, "ipv6")] {
                if routes.iter().any(|r| r.source.is_ipv4() == family) {
                    for chain in ["output", "forward"] {
                        rule(
                            chain,
                            &format!(
                                "meta nfproto {version} meta oif {} oifname \"{}\" accept",
                                self.index, self.interface
                            ),
                        );
                    }
                    rule("forward", &format!("meta nfproto {version} meta iif {} iifname \"{}\" ct state established,related accept", self.index, self.interface));
                }
            }
        }
        for e in &self.endpoints {
            rule(
                "output",
                &format!(
                    "meta skuid 0 {} daddr {} {} dport {} accept",
                    if e.address.is_ipv4() { "ip" } else { "ip6" },
                    e.address,
                    e.protocol(),
                    e.port
                ),
            );
        }
        rule("output", "ip6 hoplimit 255 icmpv6 type { nd-router-solicit, nd-neighbor-solicit, nd-neighbor-advert } accept");
        rule(
            "output",
            "ip daddr 255.255.255.255 udp sport 68 udp dport 67 accept",
        );
        rule(
            "output",
            "ip6 daddr ff02::1:2 udp sport 546 udp dport 547 accept",
        );
        for chain in ["output", "forward"] {
            if create || mode == Mode::Full {
                rule(chain, "drop");
            } else {
                let ports = DNS_PORTS.map(|p| p.to_string()).join(", ");
                rule(chain, &format!("tcp dport {{ {ports} }} drop"));
                rule(chain, &format!("udp dport {{ {ports} }} drop"));
                for route in routes {
                    let net = &route.network;
                    rule(
                        chain,
                        &format!(
                            "{} daddr {}/{} drop",
                            if net.address.is_ipv4() { "ip" } else { "ip6" },
                            net.address,
                            net.prefix
                        ),
                    );
                }
            }
        }
        rules
    }
}

struct Files {
    state: PathBuf,
    _lock: File,
}

impl Files {
    fn acquire() -> Result<Self> {
        ensure(
            unsafe { geteuid() } == 0,
            16,
            "managed VPN needs root in its Linux network namespace",
        )?;
        let directory = Path::new(STATE_DIRECTORY);
        match DirBuilder::new().mode(0o700).create(directory) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        let owner = fs::symlink_metadata(directory)?;
        ensure(
            owner.is_dir() && owner.uid() == 0 && owner.mode() & 0o077 == 0,
            16,
            "VPN recovery directory is not private to root",
        )?;
        let ns = fs::metadata("/proc/self/ns/net")?;
        let name = format!("{}-{}", ns.dev(), ns.ino());
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(directory.join(format!("{name}.lock")))?;
        lock.try_lock()
            .map_err(|_| Error::new(7, "VPN system state is in use"))?;
        Ok(Self {
            state: directory.join(format!("{name}.state")),
            _lock: lock,
        })
    }

    fn read(&self) -> Result<Option<State>> {
        if !self.state.try_exists()? {
            return Ok(None);
        }
        State::decode(&read_bounded(&self.state, 4096)?).map(Some)
    }
}

pub(super) struct Guard {
    tools: Tools,
    files: Files,
    options: Config,
    state: State,
    active: bool,
}

impl Guard {
    pub fn begin(
        options: Config,
        interface: &InterfaceConfig,
        endpoints: Vec<Endpoint>,
    ) -> Result<Self> {
        let files = Files::acquire()?;
        ensure(
            !files.state.try_exists()?,
            18,
            "a VPN policy needs recovery with vpn-down",
        )?;
        ensure(
            interface_index(&interface.interface) == 0,
            4,
            "managed VPN TUN name is already in use",
        )?;
        let tools = Tools::new()?;
        tools.tables()?;
        let state = State {
            token: crypto::random()?,
            interface: interface.interface.clone(),
            index: 0,
            dns: false,
            endpoints,
        };
        for v4 in [true, false] {
            let rules = tools
                .ip(v4, &["rule", "show"])?
                .check("cannot inspect VPN routing priorities")?;
            ensure(
                !rules.stdout.lines().any(|line| {
                    line.split_once(':')
                        .and_then(|(p, _)| p.trim().parse::<u32>().ok())
                        .is_some_and(|p| (FIRST_PRIORITY..=OVERLAY_PRIORITY).contains(&p))
                }),
                18,
                "VPN routing priorities are occupied",
            )?;
            let table = state.table();
            let routes = tools.ip(v4, &["route", "show", "table", &table])?;
            if !routes.missing_table() {
                ensure(
                    routes
                        .check("cannot inspect VPN routing table")?
                        .stdout
                        .trim()
                        .is_empty(),
                    18,
                    "VPN routing table is occupied",
                )?;
            }
        }
        if !options.dns.is_empty() {
            command(&tool("resolvectl")?, &["status"], None)?
                .check("VPN DNS requires a running systemd-resolved")?;
        }
        write_new(&files.state, state.encode().as_bytes())?;
        let guard = Self {
            tools,
            files,
            options,
            state,
            active: true,
        };
        guard
            .tools
            .nft(&guard.state.firewall(guard.options.mode, &[], true))?;
        Ok(guard)
    }

    pub fn enable(&mut self, interface: &InterfaceConfig, grant: &Grant) -> Result<()> {
        let scope = vpn_wire::scope(&interface.target)?;
        let routes = self.options.routes(grant, &scope)?;
        let index = interface_index(&self.state.interface);
        ensure(index != 0, 5, "new VPN interface has no Linux index")?;
        self.state.index = index;
        let name = &self.state.interface;
        let table = self.state.table();
        for (offset, endpoint) in self.state.endpoints.iter().enumerate() {
            endpoint_rule(&self.tools, "add", offset, *endpoint)?
                .check("cannot pin VPN gateway to the underlay")?;
        }
        for route in &routes {
            let network = format!("{}/{}", route.network.address, route.network.prefix);
            let source = route.source.to_string();
            self.tools
                .ip(
                    route.source.is_ipv4(),
                    &[
                        "route",
                        "add",
                        &network,
                        "dev",
                        name,
                        "src",
                        &source,
                        "table",
                        &table,
                        "protocol",
                        ROUTE_PROTOCOL,
                    ],
                )?
                .check("cannot install VPN route")?;
        }
        for v4 in [true, false] {
            if routes.iter().any(|route| route.source.is_ipv4() == v4) {
                overlay_rule(&self.tools, v4, "add", &table)?
                    .check("cannot activate VPN routing table")?;
            }
        }
        if !self.options.dns.is_empty() {
            self.state.dns = true;
            replace(&self.files.state, self.state.encode().as_bytes())?;
            let dns = self
                .options
                .dns
                .iter()
                .map(IpAddr::to_string)
                .collect::<Vec<_>>();
            let index = index.to_string();
            let mut args = vec!["dns", &index];
            args.extend(dns.iter().map(String::as_str));
            let resolver = tool("resolvectl")?;
            for args in [
                args,
                vec!["domain", &index, "~."],
                vec!["default-route", &index, "yes"],
                vec!["llmnr", &index, "no"],
                vec!["mdns", &index, "no"],
            ] {
                command(&resolver, &args, None)?.check("cannot configure VPN link DNS")?;
            }
        }
        self.tools
            .nft(&self.state.firewall(self.options.mode, &routes, false))
    }

    pub fn finish(&mut self) -> Result<()> {
        if !self.active {
            return Ok(());
        }
        clean(&self.tools, &self.files, &self.state)?;
        self.active = false;
        Ok(())
    }

    pub fn retain(&mut self) {
        self.active = false;
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn endpoint_rule(
    tools: &Tools,
    action: &str,
    offset: usize,
    endpoint: Endpoint,
) -> Result<Response> {
    let priority = (FIRST_PRIORITY + offset as u32).to_string();
    let address = format!(
        "{}/{}",
        endpoint.address,
        if endpoint.address.is_ipv4() { 32 } else { 128 }
    );
    let port = endpoint.port.to_string();
    tools.ip(
        endpoint.address.is_ipv4(),
        &[
            "rule",
            action,
            "priority",
            &priority,
            "uidrange",
            "0-0",
            "to",
            &address,
            "ipproto",
            if endpoint.udp { "17" } else { "6" },
            "dport",
            &port,
            "table",
            "254",
            "protocol",
            ROUTE_PROTOCOL,
        ],
    )
}

fn overlay_rule(tools: &Tools, v4: bool, action: &str, table: &str) -> Result<Response> {
    tools.ip(
        v4,
        &[
            "rule",
            action,
            "priority",
            &OVERLAY_PRIORITY.to_string(),
            "table",
            table,
            "protocol",
            ROUTE_PROTOCOL,
        ],
    )
}

fn clean(tools: &Tools, files: &Files, state: &State) -> Result<()> {
    let table = state.table();
    if state.dns && interface_index(&state.interface) == state.index {
        command(
            &tool("resolvectl")?,
            &["revert", &state.index.to_string()],
            None,
        )?
        .check("VPN DNS rollback is incomplete; vpn-down can retry it")?;
    }
    for v4 in [true, false] {
        let response = overlay_rule(tools, v4, "del", &table)?;
        if !response.missing_rule() {
            response.check("VPN route policy rollback is incomplete; vpn-down can retry it")?;
        }
        let response = tools.ip(
            v4,
            &[
                "route",
                "flush",
                "table",
                &table,
                "protocol",
                ROUTE_PROTOCOL,
            ],
        )?;
        if !response.missing_table() {
            response.check("VPN route rollback is incomplete; vpn-down can retry it")?;
        }
    }
    for (offset, endpoint) in state.endpoints.iter().enumerate() {
        let response = endpoint_rule(tools, "del", offset, *endpoint)?;
        if !response.missing_rule() {
            response.check("VPN gateway route rollback is incomplete; vpn-down can retry it")?;
        }
    }
    let name = state.nft_name();
    if tools
        .tables()?
        .lines()
        .any(|line| line.split_whitespace().eq(["table", "inet", &name]))
    {
        tools.nft(&format!("delete table inet {name}\n"))?;
    }
    fs::remove_file(&files.state)?;
    sync_parent(&files.state)
}

pub(super) fn recover() -> Result<bool> {
    let files = Files::acquire()?;
    let Some(state) = files.read()? else {
        return Ok(false);
    };
    clean(&Tools::new()?, &files, &state)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_rejects_altered_paths_and_keeps_exact_endpoint_selectors() {
        let state = State {
            token: [0xab; 16],
            interface: "dln0".into(),
            index: 17,
            dns: true,
            endpoints: vec![
                Endpoint::new("192.0.2.1:4443".parse().unwrap(), false).unwrap(),
                Endpoint::new("[2001:db8::1]:4444".parse().unwrap(), true).unwrap(),
            ],
        };
        let saved = state.encode();
        assert_eq!(State::decode(saved.as_bytes()).unwrap(), state);
        assert!(State::decode(saved.replace("dln0", "../dln").as_bytes()).is_err());
        assert!(State::decode(saved.replace(":4443", ":53").as_bytes()).is_err());
        assert!(State::decode(format!("{saved}udp,[2001:db8::1]:4444\n").as_bytes()).is_err());
        let rules = state.firewall(Mode::Split, &[], true);
        assert!(rules.contains("meta skuid 0 ip daddr 192.0.2.1 tcp dport 4443 accept"));
        assert!(rules.contains("meta skuid 0 ip6 daddr 2001:db8::1 udp dport 4444 accept"));
        assert!(rules.lines().any(|line| line.ends_with("forward drop")));
        assert!(rules.lines().any(|line| line.ends_with("output drop")));
    }
}
