//! Linux gateway tunnel address management and DNS return-path diagnostics.
use crate::config::{initial_tun_address, tunnel_random as random};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::{self, Write},
    net::{Ipv4Addr, UdpSocket},
    path::Path,
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;
use toml_edit::{DocumentMut, Item, value};

const CONFIG: &str = "/etc/tsu/yamabiko.toml";
const STATE: &str = "/run/tsu/tunaddr.json";
const MAX_ROTATIONS: usize = 3;
const ROTATE_WINDOW_SECS: u64 = 600;
const RECENT_KEEP: usize = 12;
const PROBE_SOURCE: &str = "198.18.98.5:0";
const PROBE_DEST: &str = "198.18.98.6:53";
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const DOMAINS: &[(&str, &str)] = &[
    ("google", "google.com"),
    ("youtube", "youtube.com"),
    ("ai", "openai.com"),
    ("ai", "anthropic.com"),
    ("cn-ai", "deepseek.com"),
    ("netflix", "netflix.com"),
    ("social", "x.com"),
    ("games", "steampowered.com"),
    ("media", "spotify.com"),
    ("github", "github.com"),
    ("telegram", "telegram.org"),
];

pub fn run(args: Vec<String>) -> Result<(), String> {
    let config = Path::new(CONFIG);
    match args.as_slice() {
        [action] if action == "initial" => {
            println!("{}", initial_tun_address(100, 254)?)
        }
        [action] if action == "show" => println!("{}", tunnel_address(&read_config(config)?)?),
        [action] if action == "probe" => {
            for label in probe(config)?.failed.keys() {
                println!("{label}");
            }
        }
        [action, labels @ ..] if action == "auto" => auto_address(config, labels)?,
        [action] if action == "begin" => {
            if begin_trial(config, Path::new(STATE), now_secs()?)? {
                println!("trial");
            }
        }
        [action] if action == "verify" => {
            confirm_trial(config, Path::new(STATE), &probe(config)?.replied)?;
        }
        [action, address] if action == "set" => update_address(config, address)?,
        _ => {
            return Err(
                "用法：tsubasa-tui tun-addr initial | show | probe | auto | set IPv4".into(),
            );
        }
    }
    Ok(())
}

fn read_config(path: &Path) -> Result<DocumentMut, String> {
    fs::read_to_string(path)
        .map_err(|err| format!("无法读取 Yamabiko 配置：{err}"))?
        .parse::<DocumentMut>()
        .map_err(|err| {
            format!(
                "无法解析 Yamabiko 配置（第 {} 字节）",
                err.span().map_or(0, |span| span.start)
            )
        })
}

fn tunnel_address(doc: &DocumentMut) -> Result<&str, String> {
    doc.get("tun-addr")
        .and_then(Item::as_str)
        .ok_or_else(|| "Yamabiko 配置缺少 tun-addr".into())
}

fn parse_tunnel(current: &str) -> Result<(u32, u32, u32, u32, Option<&str>), String> {
    let (ipv4, rest) = current
        .split_once(',')
        .map_or((current, None), |(a, b)| (a, Some(b)));
    let (ip, bits) = ipv4
        .trim()
        .split_once('/')
        .ok_or("tun-addr 缺少 IPv4 前缀")?;
    let ip = u32::from(
        ip.parse::<Ipv4Addr>()
            .map_err(|_| "tun-addr 不是有效的 IPv4 地址")?,
    );
    let bits = bits
        .parse::<u32>()
        .ok()
        .filter(|n| (1..=30).contains(n))
        .ok_or("tun-addr 前缀长度必须在 1–30 之间")?;
    let mask = u32::MAX << (32 - bits);
    let network = ip & mask;
    let first = network + 2; // The first usable address belongs to the tunnel server.
    let last = (network | !mask) - 1;
    Ok((ip, first, last, bits, rest))
}

fn format_tunnel(selected: u32, bits: u32, rest: Option<&str>) -> String {
    let mut next = format!("{}/{bits}", Ipv4Addr::from(selected));
    if let Some(rest) = rest {
        next.push(',');
        next.push_str(rest);
    }
    next
}

fn replacement(current: &str, requested: Ipv4Addr) -> Result<String, String> {
    let (_, first, last, bits, rest) = parse_tunnel(current)?;
    if !(first..=last).contains(&u32::from(requested)) {
        return Err("新地址必须属于当前隧道网段，且不能使用服务器或保留地址".into());
    }
    Ok(format_tunnel(u32::from(requested), bits, rest))
}

fn automatic_replacement(current: &str, recent: &[String], seed: u32) -> Result<String, String> {
    let (ip, first, last, bits, rest) = parse_tunnel(current)?;
    // Prefer the Linux initial pool on the project's standard 10.9.0.0/24
    // subnet so a rotated Linux gateway does not move into the Windows pool.
    let standard_linux = bits == 24
        && first.wrapping_sub(2) == u32::from(Ipv4Addr::new(10, 9, 0, 0))
        && (first & 0xff) <= 100
        && (last & 0xff) >= 254;
    let (pool_first, pool_last) = if standard_linux {
        let network = first.wrapping_sub(2);
        (network + 100, network + 254)
    } else {
        (first, last)
    };
    let blocked = recent
        .iter()
        .filter_map(|item| item.parse::<Ipv4Addr>().ok())
        .map(u32::from)
        .chain([ip])
        .filter(|item| (pool_first..=pool_last).contains(item))
        .collect::<BTreeSet<_>>();
    let available = pool_last - pool_first + 1 - blocked.len() as u32;
    if available == 0 {
        return Err("当前隧道地址池没有其他可用地址".into());
    }
    // Pick a rank among free addresses without allocating the entire subnet.
    let mut selected = pool_first + seed % available;
    for excluded in blocked {
        if excluded > selected {
            break;
        }
        selected += 1;
    }
    Ok(format_tunnel(selected, bits, rest))
}

fn now_secs() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .map_err(|err| format!("系统时间异常：{err}"))
}

fn read_auto_state(path: &Path) -> Result<Value, String> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| "换址状态无效".into()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(serde_json::json!({})),
        Err(err) => Err(format!("无法读取换址状态：{err}")),
    }
}

fn save_auto_state(path: &Path, state: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("无法创建状态目录：{err}"))?;
    }
    let temp = path.with_extension(format!("{:08x}.new", random()?));
    let data = state.to_string();
    let result = (|| -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temp)?;
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(|err| format!("无法保存换址状态：{err}"))
}

fn save_document(path: &Path, doc: &DocumentMut) -> Result<(), String> {
    let temp = path.with_extension(format!("tun-addr-{:08x}.new", random()?));
    let result = (|| -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&temp)?;
        file.write_all(doc.to_string().as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(|err| format!("无法保存 tun-addr：{err}"))
}

fn update_address(path: &Path, address: &str) -> Result<(), String> {
    let requested = address
        .parse()
        .map_err(|_| "需要已在落地端为本设备授权的 IPv4 地址")?;
    let mut doc = read_config(path)?;
    let previous = tunnel_address(&doc)?.to_owned();
    let next = replacement(&previous, requested)?;
    if previous == next {
        return Ok(());
    }
    doc["tun-addr"] = value(&next);
    save_document(path, &doc)?;
    println!("tun-addr {previous} -> {next}");
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum AutoOutcome {
    Rotated { previous: String, next: String },
    Paused,
}

fn rotate_auto_at(
    path: &Path,
    state_path: &Path,
    seed: u32,
    now: u64,
    required: &Targets,
) -> Result<AutoOutcome, String> {
    let mut doc = read_config(path)?;
    let previous = tunnel_address(&doc)?.to_owned();
    let mut state = read_auto_state(state_path)?;
    if !state["trial"].is_null() || state["cooldown"].as_u64().unwrap_or(0) > now {
        return Ok(AutoOutcome::Paused);
    }
    let mut recent: Vec<String> =
        serde_json::from_value(state["recent"].clone()).unwrap_or_default();
    let mut attempts: Vec<u64> =
        serde_json::from_value(state["attempts"].clone()).unwrap_or_default();
    attempts.retain(|attempt| now.saturating_sub(*attempt) < ROTATE_WINDOW_SECS);
    if attempts.len() >= MAX_ROTATIONS {
        return Ok(AutoOutcome::Paused);
    }
    let next = automatic_replacement(&previous, &recent, seed)?;
    let host = |value: &str| {
        value
            .split(',')
            .next()
            .unwrap_or("")
            .split('/')
            .next()
            .unwrap_or("")
            .to_owned()
    };
    let old = host(&previous);
    recent.retain(|item| item != &old);
    recent.push(old);
    if recent.len() > RECENT_KEEP {
        recent.drain(..recent.len() - RECENT_KEEP);
    }
    attempts.push(now);
    let saved = state.clone();
    state["recent"] = serde_json::json!(recent);
    state["attempts"] = serde_json::json!(attempts);
    state["trial"] =
        serde_json::json!({"previous":previous,"next":next,"required":required,"started":false});
    save_auto_state(state_path, &state)?;
    doc["tun-addr"] = value(&next);
    if let Err(err) = save_document(path, &doc) {
        save_auto_state(state_path, &saved)?;
        return Err(err);
    }
    Ok(AutoOutcome::Rotated { previous, next })
}

type Targets = BTreeSet<(String, String)>;

#[derive(Default)]
struct Snapshot {
    failed: BTreeMap<String, Targets>,
    replied: Targets,
}

// First boot tries the candidate. Another boot before confirmation means the
// core or the supervisor failed, including failures before the network monitor started.
fn begin_trial(path: &Path, state_path: &Path, now: u64) -> Result<bool, String> {
    let mut state = read_auto_state(state_path)?;
    let trial = &state["trial"];
    if trial.is_null() {
        return Ok(false);
    }
    let mut doc = read_config(path)?;
    if trial["next"] == tunnel_address(&doc)? {
        if trial["started"] == false {
            state["trial"]["started"] = Value::Bool(true);
            save_auto_state(state_path, &state)?;
            return Ok(true);
        }
        let old = trial["previous"].as_str().ok_or("缺少回滚地址")?;
        doc["tun-addr"] = value(old);
        save_document(path, &doc)?;
        eprintln!("换址未通过验证，已回滚到 {old}");
        state["cooldown"] = (now + ROTATE_WINDOW_SECS).into();
    }
    state["trial"] = Value::Null;
    save_auto_state(state_path, &state)?;
    Ok(false)
}

fn confirm_trial(path: &Path, state_path: &Path, replied: &Targets) -> Result<(), String> {
    let mut state = read_auto_state(state_path)?;
    let trial = &state["trial"];
    let required: Targets =
        serde_json::from_value(trial["required"].clone()).map_err(|_| "缺少试换探测目标")?;
    if trial["started"] != true
        || trial["next"] != tunnel_address(&read_config(path)?)?
        || required.is_empty()
        || !required.is_subset(replied)
    {
        return Err("试换后未确认所有目标恢复".into());
    }
    state["trial"] = Value::Null;
    save_auto_state(state_path, &state)
}

fn auto_address(path: &Path, labels: &[String]) -> Result<(), String> {
    let snapshot = probe(path)?;
    let mut required = Targets::new();
    for (label, groups) in snapshot.failed {
        if labels.is_empty() || labels.contains(&label) {
            required.extend(groups);
        }
    }
    if required.is_empty() {
        return Err("复测未确认出口故障，跳过换址".into());
    }
    required.extend(snapshot.replied);
    match rotate_auto_at(path, Path::new(STATE), random()?, now_secs()?, &required)? {
        AutoOutcome::Rotated { previous, next } => {
            println!("tun-addr {previous} -> {next}");
            Ok(())
        }
        AutoOutcome::Paused => Err(format!(
            "tun-addr 自动更换已暂停：正在试换、冷却或 10 分钟内已更换 {MAX_ROTATIONS} 次"
        )),
    }
}

fn control(path: &str) -> Option<Value> {
    let output = Command::new("ip")
        .args([
            "netns",
            "exec",
            "tsu-gw",
            "curl",
            "-fsS",
            "--noproxy",
            "*",
            "--max-time",
            "2",
        ])
        .arg(format!("http://127.0.0.1:19349/{path}"))
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| serde_json::from_slice(&output.stdout).ok())
        .flatten()
}

fn lane_from_rule(rule: &str) -> Option<&str> {
    let rule = rule.split_once(" (").map_or(rule, |(r, _)| r);
    let (_, body) = rule.split_once(',')?;
    let (_, lane) = body.rsplit_once(',')?;
    Some(lane.trim())
}

fn dns_packet(id: u16, name: &str) -> Option<Vec<u8>> {
    if name.len() > 253 {
        return None;
    }
    let mut packet = Vec::from(id.to_be_bytes());
    packet.extend([1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        if label.is_empty()
            || label.len() > 63
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return None;
        }
        packet.push(label.len() as u8);
        packet.extend(label.as_bytes());
    }
    packet.extend([0, 0, 1, 0, 1]);
    Some(packet)
}

fn ask_dns(name: &str) -> Option<bool> {
    let id = random().ok()? as u16;
    let packet = dns_packet(id, name)?;
    let socket = UdpSocket::bind(PROBE_SOURCE).ok()?;
    socket.connect(PROBE_DEST).ok()?;
    socket.send(&packet).ok()?;
    let end = Instant::now() + PROBE_TIMEOUT;
    loop {
        let remaining = end.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Some(false);
        }
        socket.set_read_timeout(Some(remaining)).ok()?;
        let mut reply = [0; 2048];
        match socket.recv(&mut reply) {
            Ok(n) if n >= 12 && reply[..2] == id.to_be_bytes() && reply[2] & 0x80 != 0 => {
                return Some(true);
            }
            Ok(_) => continue,
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Some(false);
            }
            Err(_) => return None,
        }
    }
}

#[derive(Clone, Copy)]
enum ProbeOutcome {
    Replied,
    Timeout,
    Unmatched,
    Inconclusive,
}

fn probe_lane(lane: &str, bases: &[&str]) -> ProbeOutcome {
    for base in bases.iter().take(2) {
        let Ok(nonce) = random() else {
            return ProbeOutcome::Inconclusive;
        };
        let query = format!("p{nonce:08x}.{}", base.trim_matches('.'));
        if dns_packet(0, &query).is_none() {
            continue;
        }
        let Some(result) = control(&format!("names/try?name={query}")) else {
            return ProbeOutcome::Inconclusive;
        };
        if result["by"].as_str().and_then(lane_from_rule) == Some(lane) {
            return match ask_dns(&query) {
                Some(true) => ProbeOutcome::Replied,
                Some(false) => ProbeOutcome::Timeout,
                None => ProbeOutcome::Inconclusive,
            };
        }
    }
    ProbeOutcome::Unmatched
}

fn failed_exits<'a>(
    outcomes: impl IntoIterator<Item = (&'a str, &'a str, ProbeOutcome)>,
) -> BTreeMap<&'a str, Vec<&'a str>> {
    let mut exits = BTreeMap::new();
    for (exit, lane, outcome) in outcomes {
        if !matches!(outcome, ProbeOutcome::Unmatched) {
            exits
                .entry(exit)
                .or_insert_with(Vec::new)
                .push((lane, outcome));
        }
    }
    exits
        .into_iter()
        .filter_map(|(exit, groups)| {
            if groups.len() < 2
                || !groups
                    .iter()
                    .all(|(_, result)| matches!(result, ProbeOutcome::Timeout))
            {
                return None;
            }
            let mut names = groups.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
            names.sort_unstable();
            Some((exit, names))
        })
        .collect()
}

fn probe(path: &Path) -> Result<Snapshot, String> {
    let Some(status) = control("status") else {
        return Ok(Snapshot::default());
    };
    if status["stats"]["secured"] != true {
        return Ok(Snapshot::default());
    }
    let doc = read_config(path)?;
    let mut candidates: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    if let Some(rules) = doc
        .get("route")
        .and_then(|r| r.get("rules"))
        .and_then(Item::as_array)
    {
        for (kind, domain, lane) in rules.iter().filter_map(|r| {
            let mut parts = r.as_str()?.split(',').map(str::trim);
            Some((parts.next()?, parts.next()?, parts.next()?))
        }) {
            if matches!(kind, "suffix" | "domain-suffix") {
                candidates.entry(lane).or_default().push(domain);
            }
        }
    }
    for (lane, domain) in DOMAINS {
        candidates.entry(lane).or_default().push(domain);
    }
    let Some(lanes) = status["lanes"].as_array() else {
        return Ok(Snapshot::default());
    };
    let jobs = lanes
        .iter()
        .filter_map(|lane| {
            if lane["closed"] == true || lane["starting"] == true {
                return None;
            }
            let name = lane["name"].as_str()?;
            Some((lane["exit"].as_str()?, name, candidates.get(name)?))
        })
        .collect::<Vec<_>>();
    let (scheduled, skipped) = jobs.split_at(jobs.len().min(16));
    let outcomes = std::thread::scope(|scope| {
        let tasks = scheduled
            .iter()
            .map(|&(exit, name, bases)| (exit, name, scope.spawn(move || probe_lane(name, bases))))
            .collect::<Vec<_>>();
        tasks
            .into_iter()
            .map(|(exit, name, task)| {
                (
                    exit,
                    name,
                    task.join().unwrap_or(ProbeOutcome::Inconclusive),
                )
            })
            .collect::<Vec<_>>()
    });
    let skipped = skipped
        .iter()
        .map(|&(exit, name, _)| (exit, name, ProbeOutcome::Inconclusive));
    let replied = outcomes
        .iter()
        .filter(|(_, _, outcome)| matches!(outcome, ProbeOutcome::Replied))
        .map(|&(exit, name, _)| (exit.to_owned(), name.to_owned()))
        .collect();
    let mut failed = BTreeMap::new();
    for (exit, names) in failed_exits(outcomes.into_iter().chain(skipped)) {
        let label = format!("{exit}: {}", names.join(", "));
        failed.insert(
            label,
            names
                .into_iter()
                .map(|lane| (exit.to_owned(), lane.to_owned()))
                .collect(),
        );
    }
    Ok(Snapshot { failed, replied })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reports_an_exit_when_multiple_verified_groups_all_time_out() {
        use ProbeOutcome::*;
        let alerts = failed_exits([
            ("JP-Halo", "google", Timeout),
            ("JP-Halo", "ai", Timeout),
            ("JP-Halo", "jp", Unmatched),
            ("HK-Alice", "media", Timeout),
            ("SG-Halo", "telegram", Timeout),
            ("SG-Halo", "social", Replied),
            ("SG-DigitalFyre", "youtube", Timeout),
            ("SG-DigitalFyre", "github", Timeout),
            ("SG-DigitalFyre", "netflix", Inconclusive),
        ]);
        assert_eq!(alerts, BTreeMap::from([("JP-Halo", vec!["ai", "google"])]));
    }

    #[test]
    fn automatic_rotation_stays_in_the_linux_pool_and_skips_recent() {
        let recent = vec!["10.9.0.100".to_owned(), "10.9.0.101".to_owned()];
        for seed in 0..64 {
            let picked = automatic_replacement("10.9.0.2/24,fd09::2/64", &recent, seed).unwrap();
            assert!(picked.ends_with("/24,fd09::2/64"));
            let host = picked
                .split('/')
                .next()
                .unwrap()
                .rsplit('.')
                .next()
                .unwrap()
                .parse::<u8>()
                .unwrap();
            assert!((100..=254).contains(&host), "unexpected {picked}");
            assert!(!recent.iter().any(|item| item == &format!("10.9.0.{host}")));
        }
        let other = automatic_replacement("10.8.0.2/24", &[], 0).unwrap();
        let host = other
            .split('/')
            .next()
            .unwrap()
            .rsplit('.')
            .next()
            .unwrap()
            .parse::<u8>()
            .unwrap();
        assert!((2..=254).contains(&host));
        assert!(automatic_replacement("10.9.0.2/30", &[], 0).is_err());
        let blocked = (3..=6).map(|n| format!("10.9.0.{n}")).collect::<Vec<_>>();
        assert!(automatic_replacement("10.9.0.2/29", &blocked, 0).is_err());
        assert_eq!(
            automatic_replacement("10.9.0.2/1", &[], 0).unwrap(),
            "0.0.0.2/1"
        );
    }

    #[test]
    fn auto_rotation_updates_config_state_and_rate_limit() {
        let dir = std::env::temp_dir().join(format!("tsu-tunaddr-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let config = dir.join("yamabiko.toml");
        let state = dir.join("tunaddr.json");
        fs::write(
            &config,
            "active = \"x\"\ntun-addr = \"10.9.0.2/24,fd09::2/64\"\n",
        )
        .unwrap();
        let required = Targets::from([("A".into(), "ai".into()), ("B".into(), "media".into())]);
        let first = rotate_auto_at(&config, &state, 1, 1000, &required).unwrap();
        let AutoOutcome::Rotated { previous, next } = &first else {
            panic!("first rotation should succeed");
        };
        assert_eq!(previous, "10.9.0.2/24,fd09::2/64");
        assert!(next.contains("/24,fd09::2/64"));
        assert!(fs::read_to_string(&config).unwrap().contains(next));
        let saved: Value = serde_json::from_str(&fs::read_to_string(&state).unwrap()).unwrap();
        assert_eq!(saved["attempts"].as_array().unwrap().len(), 1);
        assert!(
            saved["recent"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "10.9.0.2")
        );
        assert!(begin_trial(&config, &state, 1000).unwrap());
        assert!(confirm_trial(&config, &state, &Targets::new()).is_err());
        confirm_trial(&config, &state, &required).unwrap();
        for n in 1..=2 {
            assert!(matches!(
                rotate_auto_at(&config, &state, n, 1000 + u64::from(n), &required).unwrap(),
                AutoOutcome::Rotated { .. }
            ));
            assert!(begin_trial(&config, &state, 1002).unwrap());
            confirm_trial(&config, &state, &required).unwrap();
        }
        let before = fs::read_to_string(&config).unwrap();
        assert_eq!(
            rotate_auto_at(&config, &state, 4, 1003, &required).unwrap(),
            AutoOutcome::Paused
        );
        assert_eq!(fs::read_to_string(&config).unwrap(), before);
        // The oldest attempt falls out of the 10-minute window.
        assert!(matches!(
            rotate_auto_at(&config, &state, 5, 1601, &required).unwrap(),
            AutoOutcome::Rotated { .. }
        ));
        assert!(begin_trial(&config, &state, 1602).unwrap());
        let partial = Targets::from([("A".into(), "ai".into())]);
        assert!(confirm_trial(&config, &state, &partial).is_err());
        assert!(!begin_trial(&config, &state, 1610).unwrap());
        assert_eq!(fs::read_to_string(&config).unwrap(), before);
        assert_eq!(
            rotate_auto_at(&config, &state, 6, 1700, &required).unwrap(),
            AutoOutcome::Paused
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_linux_addresses_stay_in_the_linux_range() {
        let address = initial_tun_address(100, 254).unwrap();
        let (ip, bits) = address.split_once('/').unwrap();
        let [a, b, c, host] = ip.parse::<Ipv4Addr>().unwrap().octets();
        assert_eq!(([a, b, c], bits), ([10, 9, 0], "24"));
        assert!((100..=254).contains(&host));
    }

    #[test]
    fn addresses_stay_inside_the_pool() {
        assert_eq!(
            replacement("10.9.0.2/24,fd09::2/64", Ipv4Addr::new(10, 9, 0, 3)).unwrap(),
            "10.9.0.3/24,fd09::2/64"
        );
        for last in [0, 1, 255] {
            assert!(replacement("10.9.0.2/24", Ipv4Addr::new(10, 9, 0, last)).is_err());
        }
    }

    #[test]
    fn domain_probes_use_valid_dns_packets_and_verified_rule_targets() {
        assert_eq!(
            lane_from_rule("list,https://example.org/test.list,ai (openai.com)"),
            Some("ai")
        );
        assert_eq!(lane_from_rule("suffix,google.com,google"), Some("google"));
        assert_eq!(lane_from_rule("probe"), None);
        let packet = dns_packet(0x1234, "p0123.openai.com").unwrap();
        assert_eq!(&packet[..4], &[0x12, 0x34, 1, 0]);
        assert_eq!(&packet[packet.len() - 5..], &[0, 0, 1, 0, 1]);
        assert!(dns_packet(0, "invalid..example").is_none());
    }
}
