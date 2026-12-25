use super::*;
use std::{
    collections::{BTreeSet, HashMap},
    io::{BufRead, BufReader},
    process::{Child, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
fn ip(args: &[&str]) -> Result<Value> {
    let out = Command::new("ip").args(args).output()?;
    if !out.status.success() {
        return Err("ip failed".into());
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}
fn event(message: &str) -> Result {
    println!("{message}");
    let path = "/run/tsu/events";
    let old = fs::read_to_string(path).unwrap_or_default();
    let stamp = Command::new("date").arg("+%m-%d %H:%M:%S").output()?;
    let mut lines = old.lines().rev().take(127).collect::<Vec<_>>();
    lines.reverse();
    let entry = format!(
        "{} {message}",
        String::from_utf8_lossy(&stamp.stdout).trim()
    );
    lines.push(&entry);
    save(path, &(lines.join("\n") + "\n"))
}
fn devices(site: &Site, list: bool) -> Result {
    let path = "/run/tsu/devices";
    let known = if list { json!({}) } else { read(path)? };
    let rows = ip(&["-j", "-s", "-4", "neigh", "show", "dev", "eth0"])?;
    let mut recent: HashMap<String, ((u64, u64, bool), String)> = HashMap::new();
    let mut present: HashMap<String, BTreeSet<String>> = HashMap::new();
    for row in rows.as_array().ok_or("invalid neighbors")? {
        let Some(mac) = row["lladdr"].as_str() else {
            continue;
        };
        let addr = row["dst"].as_str().ok_or("neighbor")?;
        if addr.split_once('.').is_none()
            || addr.rsplit_once('.').map(|a| a.0) != site.host.rsplit_once('.').map(|a| a.0)
        {
            continue;
        }
        let states = row["state"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        if list {
            println!("{addr} {mac} {}", states.join(","));
            continue;
        }
        if site.excluded.iter().any(|a| a == addr) {
            continue;
        }
        present
            .entry(mac.to_string())
            .or_default()
            .insert(addr.to_string());
        if !states
            .iter()
            .any(|s| matches!(*s, "REACHABLE" | "DELAY" | "PERMANENT"))
        {
            continue;
        }
        let rank = (
            row["used"].as_u64().unwrap_or_default(),
            row["confirmed"].as_u64().unwrap_or_default(),
            known.get(mac).and_then(Value::as_str) != Some(addr),
        );
        let update = recent.get(mac).is_none_or(|(best, _)| rank < *best);
        if update {
            recent.insert(mac.to_string(), (rank, addr.to_string()));
        }
    }
    if list {
        return Ok(());
    }
    let mut map = known.as_object().cloned().unwrap_or_default();
    let mut dirty = false;
    let claimed = recent
        .iter()
        .map(|(mac, (_, addr))| (addr.as_str(), mac.as_str()))
        .collect::<HashMap<_, _>>();
    for mac in map.keys().cloned().collect::<Vec<_>>() {
        let addr = map
            .get(&mac)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let seen = present.contains_key(&mac);
        let moved = !recent.contains_key(&mac)
            && !present.get(&mac).is_some_and(|addrs| addrs.contains(&addr));
        let replaced = !recent.contains_key(&mac)
            && claimed
                .get(addr.as_str())
                .is_some_and(|owner| *owner != mac.as_str());
        if !seen || moved || replaced {
            map.remove(&mac);
            dirty = true;
        }
    }
    for (mac, (_, addr)) in &recent {
        if map.get(mac).and_then(Value::as_str) != Some(addr.as_str()) {
            let old = map
                .get(mac)
                .and_then(Value::as_str)
                .unwrap_or("new")
                .to_string();
            event(&format!("LAN {mac} {old} -> {addr}"))?;
            map.insert(mac.clone(), json!(addr));
            dirty = true;
        }
    }
    let mut by_ip: HashMap<String, String> = HashMap::new();
    let mut macs = map.keys().cloned().collect::<Vec<_>>();
    macs.sort_by_key(|mac| (!recent.contains_key(mac), mac.clone()));
    for mac in macs {
        let Some(addr) = map.get(&mac).and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        match by_ip.entry(addr) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(mac);
            }
            std::collections::hash_map::Entry::Occupied(_) => {
                map.remove(&mac);
                dirty = true;
            }
        }
    }
    if dirty {
        save(path, &Value::Object(map).to_string())?
    }
    Ok(())
}
fn wan() -> Result<String> {
    if fs::read_to_string("/sys/class/net/eth0/carrier")
        .unwrap_or_default()
        .trim()
        != "1"
    {
        return Ok(String::new());
    }
    let rows = ip(&["-j", "-4", "route", "show", "default", "dev", "eth0"])?;
    Ok(rows
        .get(0)
        .map(|r| r["gateway"].as_str().unwrap_or("eth0"))
        .unwrap_or_default()
        .into())
}
fn lease(iface: &str) -> Result {
    let mut rules = "flush set ip tsu_gateway healthy\n".to_owned();
    if !iface.is_empty() {
        rules += &format!("add element ip tsu_gateway healthy {{ \"{iface}\" timeout 35s }}\n")
    }
    super::nft(&rules)
}
struct Job(Child);
impl Drop for Job {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct State {
    mode: &'static str,
    outage: Instant,
}
impl State {
    fn transition(&mut self, next: &'static str) -> Result {
        if self.mode == next {
            return Ok(());
        }
        if next == "direct" {
            self.outage = Instant::now();
            event("gateway direct")?
        } else {
            event(&format!(
                "gateway {next} after {:.1}s",
                self.outage.elapsed().as_secs_f64()
            ))?
        }
        save("/run/tsu/state", &format!("{next}\n"))?;
        self.mode = next;
        Ok(())
    }
}
fn tun(cmd: &str, limit: &str) -> Command {
    let mut c = Command::new("timeout");
    c.args([limit, UI, "tun-addr", cmd]);
    c
}
pub(super) fn run(iface: &str) -> Result {
    let site = site(NETWORK)?;
    if iface == "devices" {
        return devices(&site, true);
    }
    if !matches!(iface, "eth0" | "tsu-test" | "") {
        return Err("unexpected interface".into());
    }
    let mut monitor = Job(Command::new("ip")
        .args(["monitor", "link", "route", "dev", "eth0"])
        .stdout(Stdio::piped())
        .spawn()?);
    let pipe = monitor.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        for line in BufReader::new(pipe).lines() {
            if line.is_err() {
                break;
            }
            let _ = tx.try_send(());
        }
    });
    let began = Instant::now();
    let mut state = State {
        mode: "",
        outage: began,
    };
    let mut link = None;
    let mut checking: Option<Job> = None;
    let mut guard: Option<Job> = None;
    let mut trial = std::env::var("TSU_ADDRESS_TRIAL").as_deref() == Ok("trial");
    let lanes = !iface.is_empty() && !Path::new("/etc/tsu/isolated-lab").exists();
    let mut previous = BTreeSet::<String>::new();
    let mut reported = BTreeSet::new();
    let (mut next_link, mut next_scan, mut next_check, mut next_guard) = (0, 0, 0, 20);
    let mut failures = 0;
    loop {
        let now = began.elapsed().as_secs();
        if now >= next_link {
            let current = wan()?;
            next_link = now + 5;
            if link.as_ref() != Some(&current) {
                event(&if current.is_empty() {
                    "WAN down".into()
                } else {
                    format!("WAN up via {current}")
                })?;
                link = Some(current);
                checking = None;
                guard = None;
                previous.clear();
                reported.clear();
                lease("")?;
                state.transition("direct")?;
                failures = 0;
                next_check = 0;
                next_guard = now + 15;
            }
        }
        if now >= next_scan {
            devices(&site, false)?;
            next_scan = now + 10
        }
        let online = link.as_ref().is_some_and(|s| !s.is_empty());
        if online && checking.is_none() && now >= next_check {
            checking = Some(Job(Command::new("ip")
                .args(["netns", "exec", "tsu-gw", UI, "host", "pilot", "probe"])
                .spawn()?))
        }
        if let Some(job) = &mut checking
            && let Some(status) = job.0.try_wait()?
        {
            checking = None;
            let ok = status.success();
            lease(if ok { iface } else { "" })?;
            state.transition(if !ok {
                "direct"
            } else if iface.is_empty() {
                "ready"
            } else {
                "active"
            })?;
            failures = if ok { 0 } else { failures + 1 };
            next_check = now + if ok { 10 } else { 3 };
            if failures >= 4 && now >= 65 && state.outage.elapsed().as_secs() >= 40 {
                if pilot::run(&["wan-ok"]).is_ok() {
                    event("WAN reachable, tunnel failed repeatedly, rebuilding")?;
                    return Err("rebuild".into());
                }
                next_check = began.elapsed().as_secs() + 8;
            }
        }
        if trial && now >= 45 {
            if !lanes
                || state.mode != "active"
                || !tun("verify", "12").status().is_ok_and(|s| s.success())
            {
                event("试换未通过验证，重启回滚旧地址")?;
                return Err("rollback".into());
            }
            event("试换验证通过，保留新地址")?;
            trial = false;
            next_guard = began.elapsed().as_secs() + 30;
        }
        if !trial && lanes && online && guard.is_none() && now >= next_guard {
            guard = Some(Job(tun("probe", "12")
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?));
            next_guard = now + 30;
        }
        if let Some(job) = &mut guard
            && let Some(status) = job.0.try_wait()?
        {
            let mut timeouts = BTreeSet::new();
            if status.success() {
                for line in BufReader::new(job.0.stdout.take().unwrap()).lines() {
                    timeouts.insert(line?);
                }
            }
            guard = None;
            let repeated: BTreeSet<_> = timeouts.intersection(&previous).cloned().collect();
            let alerts = repeated.difference(&reported).cloned().collect::<Vec<_>>();
            for label in &alerts {
                event(&format!(
                    "出口 DNS 连续两轮全部无回包，需核对数据面及内层地址归属：{label}"
                ))?
            }
            reported = repeated;
            previous = timeouts;
            if !alerts.is_empty() && state.mode == "active" {
                let out = tun("auto", "10").args(&alerts).output()?;
                let msg = String::from_utf8_lossy(&out.stdout);
                if out.status.success() && !msg.trim().is_empty() {
                    event(&format!("{}（试换：{}）", msg.trim(), alerts.join(", ")))?;
                    return Err("rotate".into());
                }
                event(&format!(
                    "tun-addr 自动更换未执行：{}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ))?;
            }
        }
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(()) => next_link = 0,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("ip monitor exited".into()),
            _ => {}
        }
    }
}
