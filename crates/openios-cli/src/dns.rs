//! A small multicast-DNS client (RFC 6762) that finds the mirror agent on the
//! local network without any dependency: it sends "legacy unicast" queries
//! (from an ordinary UDP port, so the phone answers us directly) for
//! `_openios-mirror._tcp.local` and follows PTR -> SRV -> A.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

pub const SERVICE_NAME: &str = "_openios-mirror._tcp.local";
const MDNS_GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const MDNS_PORT: u16 = 5353;

const TYPE_A: u16 = 1;
const TYPE_PTR: u16 = 12;
const TYPE_TXT: u16 = 16;
const TYPE_SRV: u16 = 33;
const CLASS_IN: u16 = 1;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DnsError {
    #[error("the DNS packet is cut short")]
    Short,
    #[error("a DNS name is malformed")]
    BadName,
}

/// A DNS name as its labels.
type Name = Vec<String>;

fn split_name(text: &str) -> Name {
    text.split('.')
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// A query packet with one question of type `qtype`.
pub fn build_query(id: u16, name: &str, qtype: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in split_name(name) {
        // Labels are at most 63 bytes; a longer one is cut.
        let bytes = &label.as_bytes()[..label.len().min(63)];
        out.push(bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    out.push(0);
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&CLASS_IN.to_be_bytes());
    out
}

struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Result<u8, DnsError> {
        let b = *self.buf.get(self.at).ok_or(DnsError::Short)?;
        self.at += 1;
        Ok(b)
    }

    fn u16(&mut self) -> Result<u16, DnsError> {
        Ok(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }

    fn skip(&mut self, n: usize) -> Result<(), DnsError> {
        if self.at + n > self.buf.len() {
            return Err(DnsError::Short);
        }
        self.at += n;
        Ok(())
    }

    /// A name at the cursor, following compression pointers.
    fn name(&mut self) -> Result<Name, DnsError> {
        let (name, end) = name_at(self.buf, self.at)?;
        self.at = end;
        Ok(name)
    }
}

/// The name at `start`, and where the name ends in place (after a pointer,
/// right behind it).
fn name_at(buf: &[u8], start: usize) -> Result<(Name, usize), DnsError> {
    let mut labels = Vec::new();
    let mut at = start;
    let mut end = None;
    let mut hops = 0;
    loop {
        let len = *buf.get(at).ok_or(DnsError::Short)? as usize;
        match len {
            0 => {
                return Ok((labels, end.unwrap_or(at + 1)));
            }
            l if l & 0xC0 == 0xC0 => {
                let low = *buf.get(at + 1).ok_or(DnsError::Short)? as usize;
                end.get_or_insert(at + 2);
                hops += 1;
                if hops > 16 {
                    return Err(DnsError::BadName);
                }
                at = ((l & 0x3F) << 8) | low;
            }
            l if l > 63 => return Err(DnsError::BadName),
            l => {
                let bytes = buf.get(at + 1..at + 1 + l).ok_or(DnsError::Short)?;
                labels.push(String::from_utf8_lossy(bytes).into_owned());
                at += 1 + l;
            }
        }
    }
}

/// What was learned about the services so far.
#[derive(Default)]
pub struct Collector {
    /// The service looked for (the mirror agent's when not set).
    service: Option<Name>,
    /// Instance name (as labels) of every PTR answer.
    instances: Vec<Name>,
    srv: BTreeMap<Name, (u16, Name)>,
    txt: BTreeMap<Name, Vec<String>>,
    addrs: BTreeMap<Name, Vec<Ipv4Addr>>,
}

/// A mirror agent found on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// The bundle id the app advertises as its instance name.
    pub instance: String,
    pub port: u16,
    pub addrs: Vec<Ipv4Addr>,
    pub txt: Vec<String>,
}

impl Collector {
    /// A collector for the PTR answers of `service` (for example `_x._tcp.local`).
    pub fn for_service(service: &str) -> Self {
        Self {
            service: Some(split_name(service)),
            ..Self::default()
        }
    }

    /// Reads every record of a response (answers and additional ones).
    pub fn add_packet(&mut self, packet: &[u8]) -> Result<(), DnsError> {
        let mut r = Reader { buf: packet, at: 0 };
        r.skip(2)?;
        let flags = r.u16()?;
        let counts = [r.u16()?, r.u16()?, r.u16()?, r.u16()?];
        if flags & 0x8000 == 0 {
            return Ok(()); // a query, not a response
        }
        for _ in 0..counts[0] {
            r.name()?;
            r.skip(4)?;
        }
        let records = counts[1] as usize + counts[2] as usize + counts[3] as usize;
        for _ in 0..records {
            let owner = r.name()?;
            let (kind, _class) = (r.u16()?, r.u16()?);
            r.skip(4)?; // TTL
            let len = r.u16()? as usize;
            let start = r.at;
            r.skip(len)?;
            match kind {
                TYPE_PTR => {
                    let (target, _) = name_at(packet, start)?;
                    if owner
                        == self
                            .service
                            .clone()
                            .unwrap_or_else(|| split_name(SERVICE_NAME))
                        && !self.instances.contains(&target)
                    {
                        self.instances.push(target);
                    }
                }
                TYPE_SRV if len >= 7 => {
                    let port = u16::from_be_bytes([packet[start + 4], packet[start + 5]]);
                    let (target, _) = name_at(packet, start + 6)?;
                    self.srv.insert(owner, (port, target));
                }
                TYPE_TXT => {
                    let mut strings = Vec::new();
                    let mut at = start;
                    while at < start + len {
                        let n = packet[at] as usize;
                        let end = (at + 1 + n).min(start + len);
                        strings.push(String::from_utf8_lossy(&packet[at + 1..end]).into_owned());
                        at = end;
                    }
                    self.txt.insert(owner, strings);
                }
                TYPE_A if len == 4 => {
                    let ip = Ipv4Addr::new(
                        packet[start],
                        packet[start + 1],
                        packet[start + 2],
                        packet[start + 3],
                    );
                    let list = self.addrs.entry(owner).or_default();
                    if !list.contains(&ip) {
                        list.push(ip);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The services that are known so far. One without an address yet is
    /// listed with an empty `addrs`.
    pub fn services(&self) -> Vec<Service> {
        self.instances
            .iter()
            .filter_map(|full| {
                let instance = full.first()?.clone();
                let (port, target) = self.srv.get(full).cloned().unwrap_or((0, Vec::new()));
                Some(Service {
                    instance,
                    port,
                    addrs: self.addrs.get(&target).cloned().unwrap_or_default(),
                    txt: self.txt.get(full).cloned().unwrap_or_default(),
                })
            })
            .collect()
    }

    /// Names to ask about next: instances without a SRV record, and SRV
    /// targets without an address.
    fn missing(&self) -> Vec<(String, u16)> {
        let mut asks = Vec::new();
        for full in &self.instances {
            match self.srv.get(full) {
                None => asks.push((full.join("."), TYPE_SRV)),
                Some((_, target)) if !self.addrs.contains_key(target) => {
                    asks.push((target.join("."), TYPE_A));
                }
                Some(_) => {}
            }
        }
        asks
    }
}

/// Whether `ip` is an address of a home or office network (a phone on the
/// same Wi-Fi has one). VPN and tunnel adapters (100.64.0.0/10 and the like)
/// are left out, so a query never goes out through them.
fn is_lan(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

/// The IPv4 addresses of this PC's network adapters, as far as `std` can tell:
/// the one of the default route, and what the PC's own name resolves to.
pub fn local_addresses() -> Vec<Ipv4Addr> {
    let mut found = Vec::new();
    let mut add = |ip: std::net::IpAddr| {
        if let std::net::IpAddr::V4(ip) = ip {
            if is_lan(ip) && !found.contains(&ip) {
                found.push(ip);
            }
        }
    };
    // Connecting a UDP socket sends nothing; it only picks the source address.
    if let Ok(probe) = UdpSocket::bind(("0.0.0.0", 0)) {
        if probe.connect(("192.168.255.255", 9)).is_ok()
            || probe.connect(("10.255.255.255", 9)).is_ok()
        {
            if let Ok(addr) = probe.local_addr() {
                add(addr.ip());
            }
        }
    }
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .unwrap_or_default();
    let name = name.trim();
    if !name.is_empty() {
        if let Ok(addrs) = (name, 0).to_socket_addrs() {
            for addr in addrs {
                add(addr.ip());
            }
        }
    }
    found
}

/// Looks for mirror agents for up to `timeout`, returning as soon as a service
/// with an address (and, if given, the instance `want`) is known. The query
/// goes out through every LAN adapter, because the system would send a
/// multicast through just one, which may be a VPN.
pub fn discover(want: Option<&str>, timeout: Duration) -> std::io::Result<Vec<Service>> {
    discover_service(
        SERVICE_NAME,
        |s| want.is_none_or(|w| s.instance == w),
        timeout,
    )
}

/// Like [`discover`] for any service name; returns as soon as a service with
/// an address and a port satisfies `accept`.
pub fn discover_service(
    service: &str,
    accept: impl Fn(&Service) -> bool,
    timeout: Duration,
) -> std::io::Result<Vec<Service>> {
    let mut locals: Vec<Ipv4Addr> = local_addresses();
    if locals.is_empty() {
        locals.push(Ipv4Addr::UNSPECIFIED);
    }
    let mut sockets = Vec::new();
    for ip in locals {
        if let Ok(socket) = UdpSocket::bind((ip, 0)) {
            let _ = socket.set_read_timeout(Some(Duration::from_millis(40)));
            let _ = socket.set_multicast_ttl_v4(255);
            sockets.push(socket);
        }
    }
    if sockets.is_empty() {
        return Err(std::io::Error::other("no network adapter to search on"));
    }
    let group = SocketAddr::V4(SocketAddrV4::new(MDNS_GROUP, MDNS_PORT));
    let started = Instant::now();
    let mut collector = Collector::for_service(service);
    let mut next_ask = Duration::ZERO;
    let mut buf = vec![0u8; 9000];
    while started.elapsed() < timeout {
        if started.elapsed() >= next_ask {
            let mut queries = vec![build_query(0x4f49, service, TYPE_PTR)];
            for (name, kind) in collector.missing() {
                queries.push(build_query(0x4f49, &name, kind));
            }
            for socket in &sockets {
                for query in &queries {
                    let _ = socket.send_to(query, group);
                }
            }
            next_ask += Duration::from_millis(700);
        }
        for socket in &sockets {
            if let Ok((n, _)) = socket.recv_from(&mut buf) {
                // A damaged packet from some other device is ignored.
                let _ = collector.add_packet(&buf[..n]);
            }
        }
        let found = collector.services();
        let done = found
            .iter()
            .any(|s| !s.addrs.is_empty() && s.port != 0 && accept(s));
        if done {
            return Ok(found);
        }
    }
    Ok(collector.services())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(labels: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for l in labels {
            out.push(l.len() as u8);
            out.extend_from_slice(l.as_bytes());
        }
        out.push(0);
        out
    }

    fn record(owner: &[u8], kind: u16, rdata: &[u8]) -> Vec<u8> {
        let mut out = owner.to_vec();
        out.extend_from_slice(&kind.to_be_bytes());
        out.extend_from_slice(&0x8001u16.to_be_bytes());
        out.extend_from_slice(&120u32.to_be_bytes());
        out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        out.extend_from_slice(rdata);
        out
    }

    /// A response as an iPhone sends it: PTR answer, SRV/TXT/A additional,
    /// with names compressed to pointers.
    fn response() -> Vec<u8> {
        let mut p = vec![0x4f, 0x49, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 3];
        // Answer: PTR _openios-mirror._tcp.local -> <instance>._openios-mirror._tcp.local
        let service_at = p.len();
        let service = name(&["_openios-mirror", "_tcp", "local"]);
        let mut ptr_data = vec![10];
        ptr_data.extend_from_slice(b"com.test.a");
        ptr_data.extend_from_slice(&[0xC0, service_at as u8]);
        p.extend(record(&service, TYPE_PTR, &ptr_data));
        // Additional: SRV, TXT, A owned by the instance (offset of PTR rdata).
        let instance_at = p.len() - ptr_data.len();
        let instance = [0xC0, instance_at as u8];
        let host = name(&["iPhone", "local"]);
        let mut srv = vec![0, 0, 0, 0, 0xB7, 0x43]; // port 47939
        srv.extend_from_slice(&host);
        p.extend(record(&instance, TYPE_SRV, &srv));
        p.extend(record(
            &instance,
            TYPE_TXT,
            &[6, b'v', b'=', b'1', b'x', b'y', b'z'],
        ));
        p.extend(record(&host, TYPE_A, &[192, 168, 1, 109]));
        p
    }

    #[test]
    fn builds_the_ptr_query_of_the_service() {
        let q = build_query(0x4f49, SERVICE_NAME, TYPE_PTR);
        let mut want = vec![0x4f, 0x49, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        want.extend_from_slice(&[15]);
        want.extend_from_slice(b"_openios-mirror");
        want.extend_from_slice(&[4, b'_', b't', b'c', b'p', 5]);
        want.extend_from_slice(b"local");
        want.extend_from_slice(&[0, 0, 12, 0, 1]);
        assert_eq!(q, want);
    }

    #[test]
    fn reads_ptr_srv_txt_and_a_with_compressed_names() {
        let mut c = Collector::default();
        c.add_packet(&response()).unwrap();
        let services = c.services();
        assert_eq!(services.len(), 1);
        let s = &services[0];
        assert_eq!(s.instance, "com.test.a");
        assert_eq!(s.port, 0xB743);
        assert_eq!(s.addrs, [Ipv4Addr::new(192, 168, 1, 109)]);
        assert_eq!(s.txt, ["v=1xyz"]);
        assert!(c.missing().is_empty());
    }

    #[test]
    fn asks_for_what_is_missing() {
        let mut p = response();
        // Cut the A record off: header says 3 additionals, so also fix it.
        let a_len = record(&name(&["iPhone", "local"]), TYPE_A, &[1, 2, 3, 4]).len();
        p.truncate(p.len() - a_len);
        p[11] = 2;
        let mut c = Collector::default();
        c.add_packet(&p).unwrap();
        assert_eq!(c.missing(), [("iPhone.local".to_string(), TYPE_A)]);
        assert!(c.services()[0].addrs.is_empty());
    }

    #[test]
    fn damaged_packets_are_errors_not_panics() {
        let good = response();
        let mut c = Collector::default();
        for n in 0..good.len() {
            let _ = c.add_packet(&good[..n]);
        }
        // A pointer loop.
        let mut looped = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        looped.extend_from_slice(&[0xC0, 12]);
        looped.extend_from_slice(&[0, 12, 0, 1, 0, 0, 0, 1, 0, 0]);
        assert_eq!(c.add_packet(&looped), Err(DnsError::BadName));
    }

    #[test]
    fn only_lan_adapters_are_searched() {
        for ip in [
            [192, 168, 1, 5],
            [10, 0, 0, 2],
            [172, 16, 3, 3],
            [169, 254, 1, 1],
        ] {
            assert!(is_lan(Ipv4Addr::from(ip)), "{ip:?}");
        }
        // Tailscale (CGNAT), loopback and public addresses are not.
        for ip in [[100, 104, 149, 34], [127, 0, 0, 1], [8, 8, 8, 8]] {
            assert!(!is_lan(Ipv4Addr::from(ip)), "{ip:?}");
        }
    }

    #[test]
    fn queries_are_ignored() {
        let mut c = Collector::default();
        c.add_packet(&build_query(1, SERVICE_NAME, TYPE_PTR))
            .unwrap();
        assert!(c.services().is_empty());
    }
}
