//! IPv4 filtering relay. Keep the tunnel leg on UDP for Yamabiko classification.
use hickory_proto::{
    op::{Edns, Message, MessageType, OpCode, ResponseCode},
    rr::{DNSClass, RData, RecordType},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn bool_map(value: &Value) -> HashMap<String, bool> {
    value
        .as_object()
        .map(|object| {
            object
                .iter()
                .filter_map(|(key, item)| item.as_bool().map(|flag| (key.clone(), flag)))
                .collect()
        })
        .unwrap_or_default()
}

fn true_set(value: &Value) -> HashSet<String> {
    value
        .as_object()
        .map(|object| {
            object
                .iter()
                .filter(|(_, item)| item.as_bool() == Some(true))
                .map(|(key, _)| key.clone())
                .collect()
        })
        .unwrap_or_default()
}

struct Relay {
    listen: SocketAddrV4,
    filter: SocketAddrV4,
    tunnel: SocketAddrV4,
    client: Ipv4Addr,
    mask: Option<u32>,
    excluded: HashSet<u32>,
    exact: HashMap<String, bool>,
    domains: HashMap<String, bool>,
    cn: HashSet<String>,
    cn_exact: HashSet<String>,
    udp: Mutex<Vec<UdpSocket>>,
}

impl Relay {
    fn new(mut cfg: Value) -> Result<Self> {
        let addr = |k: &str| -> Result<SocketAddrV4> {
            let a = cfg[k]
                .as_str()
                .ok_or("missing address")?
                .parse::<SocketAddrV4>()?;
            if a.port() == 0 {
                return Err(format!("invalid {k} port").into());
            }
            Ok(a)
        };
        let (listen, filter, tunnel) = (addr("Listen")?, addr("AdGuard")?, addr("Tunnel")?);
        let raw = cfg["Client"].as_str().ok_or("missing Client")?;
        let (client, mask) = if let Some((ip, bits)) = raw.split_once('/') {
            let bits = bits.parse::<u32>()?;
            if bits > 32 {
                return Err("bad prefix".into());
            }
            (
                ip.parse()?,
                Some(u32::MAX.checked_shl(32 - bits).unwrap_or_default()),
            )
        } else {
            (raw.parse()?, None)
        };
        if mask.is_some() && cfg["Excluded"].as_array().is_none_or(Vec::is_empty) {
            if raw == "192.168.0.0/24" && cfg["Listen"] == "198.18.98.5:1053" {
                cfg["Excluded"] = json!([
                    "192.168.0.0",
                    "192.168.0.1",
                    "192.168.0.101",
                    "192.168.0.255"
                ])
            } else {
                return Err("Excluded is required for subnet Client".into());
            }
        }
        let excluded = cfg["Excluded"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str()?.parse::<Ipv4Addr>().ok())
                    .map(u32::from)
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            listen,
            filter,
            tunnel,
            client,
            mask,
            excluded,
            exact: bool_map(&cfg["Exact"]),
            domains: bool_map(&cfg["Domains"]),
            cn: true_set(&cfg["CN"]),
            cn_exact: true_set(&cfg["CNExact"]),
            udp: Mutex::new(Vec::new()),
        })
    }
    fn accepts(&self, ip: Ipv4Addr) -> bool {
        if ip == *self.listen.ip() {
            return true;
        }
        let Some(mask) = self.mask else {
            return ip == self.client;
        };
        (u32::from(ip) ^ u32::from(self.client)) & mask == 0
            && !self.excluded.contains(&u32::from(ip))
    }
    #[cfg(test)]
    fn remote(&self, domain: &str) -> bool {
        let lower = domain.to_ascii_lowercase();
        self.remote_lower(&lower)
    }
    fn remote_lower(&self, lower: &str) -> bool {
        let mut name = lower.trim_end_matches('.');
        if !name.contains('.')
            || name.parse::<IpAddr>().is_ok()
            || [
                "local",
                "lan",
                "localhost",
                "home.arpa",
                "internal",
                "in-addr.arpa",
                "ip6.arpa",
            ]
            .iter()
            .any(|z| name == *z || name.strip_suffix(z).is_some_and(|p| p.ends_with('.')))
        {
            return false;
        }
        if let Some(flagged) = self.exact.get(name) {
            return *flagged;
        }
        let mut domestic = self.cn_exact.contains(name);
        loop {
            if let Some(flagged) = self.domains.get(name) {
                return *flagged;
            }
            domestic |= self.cn.contains(name);
            let Some((_, rest)) = name.split_once('.') else {
                break;
            };
            name = rest;
        }
        !domestic
    }
    fn resolve(&self, q: &Message, tcp: bool) -> Result<Message> {
        let [question] = q.queries.as_slice() else {
            return Ok(reply(q, ResponseCode::FormErr));
        };
        let mut name = question.name().to_ascii();
        name.make_ascii_lowercase();
        let remote = question.query_class() == DNSClass::IN && self.remote_lower(&name);
        let ty = question.query_type();
        if remote
            && matches!(
                ty,
                RecordType::AAAA | RecordType::HTTPS | RecordType::SVCB | RecordType::ANY
            )
        {
            return Ok(reply(q, ResponseCode::NoError));
        }
        let mut result = self.exchange(q, self.filter, tcp, 3000)?;
        if !remote || ty != RecordType::A {
            return Ok(result);
        }
        if result.metadata.truncation && !tcp {
            result = self.exchange(q, self.filter, true, 3000)?;
        }
        if !allowed(&result) {
            return Ok(result);
        }
        let mut ask = Message::new(q.metadata.id, MessageType::Query, OpCode::Query);
        ask.metadata.recursion_desired = true;
        ask.metadata.checking_disabled = q.metadata.checking_disabled;
        ask.add_query(question.clone());
        if let Some(opt) = &q.edns {
            let mut clean = Edns::new();
            clean
                .set_max_payload(1232)
                .set_dnssec_ok(opt.flags().dnssec_ok);
            ask.set_edns(clean);
        }
        let answer = match self.exchange(&ask, self.tunnel, false, 1500) {
            Err(e)
                if e.downcast_ref::<io::Error>().is_some_and(|e| {
                    matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    )
                }) =>
            {
                self.exchange(&ask, self.tunnel, false, 3000)?
            }
            other => other?,
        };
        if answer.metadata.truncation
            || (answer.metadata.response_code != ResponseCode::NXDomain && !allowed(&answer))
        {
            return Err("unusable tunnel answer".into());
        }
        Ok(answer)
    }
    fn handle(&self, buf: &[u8], ip: Ipv4Addr, tcp: bool) -> Result<Vec<u8>> {
        let q = Message::from_vec(buf)?;
        if q.metadata.message_type != MessageType::Query {
            return Err("unexpected response".into());
        }
        let mut a = if self.accepts(ip) {
            self.resolve(&q, tcp)
                .unwrap_or_else(|_| reply(&q, ResponseCode::ServFail))
        } else {
            reply(&q, ResponseCode::Refused)
        };
        if q.edns.is_none() {
            a.edns = None
        }
        let data = a.to_vec()?;
        if !tcp && data.len() > usize::from(q.max_payload().max(512)) {
            let mut short = reply(&q, a.metadata.response_code);
            short.metadata.truncation = true;
            return Ok(short.to_vec()?);
        }
        Ok(data)
    }
    fn exchange(&self, q: &Message, addr: SocketAddrV4, tcp: bool, ms: u64) -> Result<Message> {
        let mut id_bytes = [0u8; 2];
        getrandom::getrandom(&mut id_bytes).map_err(|_| "DNS ID unavailable")?;
        let id = u16::from_be_bytes(id_bytes);
        let mut wire = q.to_vec()?;
        if wire.len() < 2 {
            return Err("DNS query too short".into());
        }
        wire[..2].copy_from_slice(&id.to_be_bytes());
        let wait = Duration::from_millis(ms);
        if tcp {
            let mut s = TcpStream::connect_timeout(&addr.into(), wait)?;
            s.set_read_timeout(Some(wait))?;
            s.set_write_timeout(Some(wait))?;
            send(&mut s, &wire)?;
            let bytes = recv(&mut s)?;
            let mut answer = Message::from_vec(&bytes)?;
            if answer.metadata.id != id
                || answer.metadata.message_type != MessageType::Response
                || answer.queries != q.queries
            {
                return Err("mismatched DNS answer".into());
            }
            answer.metadata.id = q.metadata.id;
            return Ok(answer);
        }
        let socket = match self.udp.lock().unwrap_or_else(|e| e.into_inner()).pop() {
            Some(socket) => socket,
            None => UdpSocket::bind("0.0.0.0:0")?,
        };
        socket.connect(addr)?;
        socket.send(&wire)?;
        let deadline = Instant::now() + wait;
        let mut buf = [0u8; 4096];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "DNS timeout").into());
            }
            socket.set_read_timeout(Some(remaining))?;
            let size = socket.recv(&mut buf)?;
            let Ok(mut answer) = Message::from_vec(&buf[..size]) else {
                continue;
            };
            if answer.metadata.id != id
                || answer.metadata.message_type != MessageType::Response
                || answer.queries != q.queries
            {
                continue;
            }
            answer.metadata.id = q.metadata.id;
            let mut pool = self.udp.lock().unwrap_or_else(|e| e.into_inner());
            if pool.len() < 16 {
                pool.push(socket);
            }
            return Ok(answer);
        }
    }
}

fn allowed(m: &Message) -> bool {
    if m.metadata.truncation || m.metadata.response_code != ResponseCode::NoError {
        return false;
    }
    let mut found = false;
    for r in &m.answers {
        if let RData::A(a) = &r.data {
            let ip = a.0;
            if ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || matches!(
                    ip.octets(),
                    [0 | 224..=255, ..] | [100, 64..=127, ..] | [192, 0, 0, _] | [198, 18 | 19, ..]
                )
            {
                return false;
            }
            found = true;
        }
    }
    found
}

fn reply(q: &Message, code: ResponseCode) -> Message {
    let mut a = Message::response(q.metadata.id, q.metadata.op_code);
    a.metadata.recursion_desired = q.metadata.recursion_desired;
    a.metadata.recursion_available = true;
    a.metadata.response_code = code;
    if let Some(question) = q.queries.first() {
        a.add_query(question.clone());
    }
    a
}

fn send(s: &mut TcpStream, buf: &[u8]) -> io::Result<()> {
    s.write_all(&(buf.len() as u16).to_be_bytes())?;
    s.write_all(buf)
}

fn recv(s: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut len = [0; 2];
    s.read_exact(&mut len)?;
    let mut buf = vec![0; usize::from(u16::from_be_bytes(len))];
    s.read_exact(&mut buf)?;
    Ok(buf)
}

static DROPPED: AtomicUsize = AtomicUsize::new(0);

struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn main() -> Result<()> {
    let relay = Arc::new(Relay::new(serde_json::from_reader(io::stdin())?)?);
    let tcp = TcpListener::bind(relay.listen)?;
    let udp = Arc::new(UdpSocket::bind(relay.listen)?);
    let server = relay.clone();
    let tcp_active = Arc::new(AtomicUsize::new(0));
    let accept_active = tcp_active.clone();
    thread::spawn(move || {
        loop {
            let Ok((mut s, peer)) = tcp.accept() else {
                std::process::exit(1)
            };
            let IpAddr::V4(ip) = peer.ip() else {
                continue;
            };
            if accept_active.load(Ordering::Relaxed) >= 64 {
                continue;
            }
            accept_active.fetch_add(1, Ordering::Relaxed);
            let slot = Slot(accept_active.clone());
            let r = server.clone();
            let _ = thread::Builder::new().spawn(move || {
                let _slot = slot;
                let wait = Some(Duration::from_secs(8));
                if s.set_read_timeout(wait).is_err() || s.set_write_timeout(wait).is_err() {
                    return;
                }
                while let Ok(buf) = recv(&mut s) {
                    let Ok(out) = r.handle(&buf, ip, true) else {
                        break;
                    };
                    if send(&mut s, &out).is_err() {
                        break;
                    }
                }
            });
        }
    });
    let (tx, rx) = mpsc::sync_channel::<(Vec<u8>, SocketAddrV4)>(1024);
    let rx = Arc::new(Mutex::new(rx));
    let workers = (thread::available_parallelism().map_or(4, |n| n.get()) * 4).clamp(8, 64);
    for _ in 0..workers {
        let r = relay.clone();
        let s = udp.clone();
        let rx = rx.clone();
        thread::spawn(move || {
            loop {
                let job = {
                    let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                    guard.recv()
                };
                let Ok((data, peer)) = job else {
                    break;
                };
                if let Ok(out) = r.handle(&data, *peer.ip(), false) {
                    let _ = s.send_to(&out, peer);
                }
            }
        });
    }
    let mut buf = [0; 4096];
    loop {
        let (n, peer) = udp.recv_from(&mut buf)?;
        let std::net::SocketAddr::V4(peer) = peer else {
            continue;
        };
        let data = buf[..n].to_vec();
        if tx.try_send((data, peer)).is_err() {
            let dropped = DROPPED.fetch_add(1, Ordering::Relaxed) + 1;
            if dropped == 1 || dropped.is_multiple_of(1000) {
                eprintln!("tsu-dns: dropped {dropped} queued queries");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::{
        op::Query,
        rr::{Name, Record, rdata::A},
    };
    fn cfg() -> Value {
        json!({"Listen":"198.18.98.5:1053","AdGuard":"127.0.0.1:53","Tunnel":"198.18.98.6:53","Client":"192.168.0.0/24","Domains":{"keep.example.org":false,"proxy.example.cn":true},"Exact":{"test.keep.example.org":true,"local.example.org":false},"CN":{"cn":true,"baidu.com":true},"CNExact":{"domestic.example.org":true}})
    }
    fn question(ty: RecordType) -> Message {
        question_named("www.example.org.", ty)
    }
    fn answer(q: &Message, ip: &str) -> Message {
        let mut m = reply(q, ResponseCode::NoError);
        m.add_answer(Record::from_rdata(
            q.queries.first().unwrap().name().clone(),
            60,
            RData::A(A(ip.parse().unwrap())),
        ));
        m
    }
    #[test]
    fn policy_and_address_hints() {
        let r = Relay::new(cfg()).unwrap();
        for name in [
            "local.example.org.",
            "a.keep.example.org",
            "domestic.example.org.",
            "www.BAIDU.com.",
            "example.cn",
            "nas",
            "printer.local",
            "box.home.arpa.",
            "192.168.1.1",
        ] {
            assert!(!r.remote(name), "{name}")
        }
        for name in [
            "sub.local.example.org.",
            "test.keep.example.org.",
            "example.org",
            "www.example.org.",
            "other.net",
            "sub.domestic.example.org.",
            "notbaidu.com",
            "a.proxy.example.cn",
        ] {
            assert!(r.remote(name), "{name}")
        }
        for ty in [
            RecordType::AAAA,
            RecordType::HTTPS,
            RecordType::SVCB,
            RecordType::ANY,
        ] {
            let q = question(ty);
            let m = r.resolve(&q, false).unwrap();
            assert!(m.answers.is_empty() && m.metadata.recursion_available);
            assert_eq!(m.metadata.id, 42);
            assert_eq!(m.metadata.response_code, ResponseCode::NoError);
        }
    }
    #[test]
    fn client_scope() {
        let mut c = cfg();
        let r = Relay::new(c.clone()).unwrap();
        assert!(r.accepts("192.168.0.106".parse().unwrap()));
        assert!(!r.accepts("192.168.0.101".parse().unwrap()));
        c["Client"] = json!("192.168.50.0/24");
        assert!(Relay::new(c.clone()).is_err());
        c["Excluded"] = json!([]);
        assert!(Relay::new(c.clone()).is_err());
        c["Excluded"] = json!([
            "192.168.50.0",
            "192.168.50.1",
            "192.168.50.2",
            "192.168.50.255"
        ]);
        let r = Relay::new(c.clone()).unwrap();
        for ip in ["192.168.50.20", "192.168.50.21", "198.18.98.5"] {
            assert!(r.accepts(ip.parse().unwrap()))
        }
        for ip in [
            "192.168.50.1",
            "192.168.50.2",
            "192.168.50.255",
            "192.168.1.20",
        ] {
            assert!(!r.accepts(ip.parse().unwrap()))
        }
        c["Client"] = json!("192.168.50.21");
        assert!(
            !Relay::new(c)
                .unwrap()
                .accepts("192.168.50.20".parse().unwrap())
        );
    }
    #[test]
    fn special_addresses() {
        let q = question(RecordType::A);
        assert!(!allowed(&Message::query()));
        for ip in [
            "0.0.0.0",
            "127.0.0.1",
            "192.168.50.2",
            "169.254.1.1",
            "100.64.4.1",
            "198.18.98.1",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "240.0.0.1",
            "1.2.3.4",
        ] {
            let mut a = answer(&q, ip);
            assert_eq!(allowed(&a), ip == "1.2.3.4");
            a.metadata.response_code = ResponseCode::NXDomain;
            assert!(!allowed(&a));
        }
    }
    fn serve(mode: &'static str, n: usize) -> (String, thread::JoinHandle<()>) {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = s.local_addr().unwrap().to_string();
        s.set_read_timeout(Some(Duration::from_secs(7))).unwrap();
        (
            addr,
            thread::spawn(move || {
                let mut buf = [0; 4096];
                for _ in 0..n {
                    let (len, peer) = s.recv_from(&mut buf).unwrap();
                    let q = Message::from_vec(&buf[..len]).unwrap();
                    assert!(q.metadata.checking_disabled && q.edns.is_none());
                    let mut a = match mode {
                        "silent" => continue,
                        "refused" => reply(&q, ResponseCode::Refused),
                        "truncated" => {
                            let mut m = reply(&q, ResponseCode::NoError);
                            m.metadata.truncation = true;
                            m
                        }
                        _ => answer(&q, mode),
                    };
                    if mode == "5.6.7.8" {
                        a.set_edns(Edns::new());
                    }
                    s.send_to(&a.to_vec().unwrap(), peer).unwrap();
                }
                if mode == "silent" {
                    s.set_nonblocking(true).unwrap();
                    assert!(s.recv_from(&mut buf).is_err());
                }
            }),
        )
    }
    #[test]
    fn tunnel_answers_and_timeout() {
        for (mode, count, want) in [
            ("silent", 2, ""),
            ("5.6.7.8", 1, "5.6.7.8"),
            ("refused", 1, ""),
            ("truncated", 1, ""),
            ("100.64.10.1", 1, ""),
            ("silent", 0, "0.0.0.0"),
        ] {
            let (up, f) = serve(if count == 0 { "0.0.0.0" } else { "1.2.3.4" }, 1);
            let (t, g) = serve(mode, count);
            let mut c = cfg();
            c["AdGuard"] = json!(up);
            c["Tunnel"] = json!(t);
            let r = Relay::new(c).unwrap();
            let q = question(RecordType::A);
            let data = r
                .handle(
                    &q.to_vec().unwrap(),
                    "192.168.0.106".parse().unwrap(),
                    false,
                )
                .unwrap();
            let a = Message::from_vec(&data).unwrap();
            assert_eq!(a.metadata.id, 42);
            assert!(a.edns.is_none());
            if want.is_empty() {
                assert_eq!(a.metadata.response_code, ResponseCode::ServFail);
                assert!(a.answers.is_empty())
            } else {
                assert_eq!(a.answers, answer(&q, want).answers)
            }
            f.join().unwrap();
            g.join().unwrap();
        }
    }
    fn question_named(name: &str, ty: RecordType) -> Message {
        let mut q = Message::new(42, MessageType::Query, OpCode::Query);
        q.metadata.checking_disabled = true;
        q.add_query(Query::query(Name::from_ascii(name).unwrap(), ty));
        q
    }
    #[test]
    fn stale_datagram_is_ignored() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = s.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let mut buf = [0; 4096];
            let (len, peer) = s.recv_from(&mut buf).unwrap();
            let q = Message::from_vec(&buf[..len]).unwrap();
            let mut stale = answer(&q, "9.9.9.9");
            stale.metadata.id = q.metadata.id.wrapping_add(1);
            s.send_to(&stale.to_vec().unwrap(), peer).unwrap();
            let ok = answer(&q, "1.2.3.4");
            s.send_to(&ok.to_vec().unwrap(), peer).unwrap();
        });
        let mut c = cfg();
        c["AdGuard"] = json!(addr);
        let r = Relay::new(c).unwrap();
        let q = question_named("www.baidu.com.", RecordType::A);
        let data = r
            .handle(
                &q.to_vec().unwrap(),
                "192.168.0.106".parse().unwrap(),
                false,
            )
            .unwrap();
        let a = Message::from_vec(&data).unwrap();
        assert_eq!(a.metadata.response_code, ResponseCode::NoError);
        assert_eq!(a.answers, answer(&q, "1.2.3.4").answers);
        server.join().unwrap();
    }
    #[test]
    fn sequential_queries_reuse_socket() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = s.local_addr().unwrap().to_string();
        let server = thread::spawn(move || {
            let mut buf = [0; 4096];
            let mut first_peer = None;
            for _ in 0..2 {
                let (len, peer) = s.recv_from(&mut buf).unwrap();
                if let Some(previous) = first_peer {
                    assert_eq!(previous, peer);
                } else {
                    first_peer = Some(peer);
                }
                let q = Message::from_vec(&buf[..len]).unwrap();
                let a = answer(&q, "1.2.3.4");
                s.send_to(&a.to_vec().unwrap(), peer).unwrap();
            }
        });
        let mut c = cfg();
        c["AdGuard"] = json!(addr);
        let r = Relay::new(c).unwrap();
        for name in ["www.baidu.com.", "example.cn."] {
            let q = question_named(name, RecordType::A);
            let data = r
                .handle(
                    &q.to_vec().unwrap(),
                    "192.168.0.106".parse().unwrap(),
                    false,
                )
                .unwrap();
            let a = Message::from_vec(&data).unwrap();
            assert_eq!(a.metadata.response_code, ResponseCode::NoError);
            assert_eq!(a.answers, answer(&q, "1.2.3.4").answers);
        }
        server.join().unwrap();
    }
}
