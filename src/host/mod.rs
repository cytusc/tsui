use serde_json::{Value, json};
use std::{
    fs, io::Write, net::Ipv4Addr, os::unix::fs::OpenOptionsExt, path::Path, process::Command,
};
mod dns;
mod feed;
mod gateway;
mod install;
mod manage;
mod pilot;
mod strategy;
mod watch;

fn nft(rules: &str) -> Result {
    let mut child = Command::new("nft")
        .args(["-f", "-"])
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    let written = child.stdin.take().unwrap().write_all(rules.as_bytes());
    let status = child.wait()?;
    written?;
    if !status.success() {
        return Err("nft failed".into());
    }
    Ok(())
}
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const NETWORK: &str = "/etc/tsu/network.toml";
const CORE: &str = "/etc/tsu/yamabiko.toml";
const UI: &str = "/opt/tsu/tsubasa-tui";
fn config(path: &str) -> Result<toml_edit::DocumentMut> {
    Ok(fs::read_to_string(path)?.parse()?)
}
fn read(path: &str) -> Result<Value> {
    match fs::read(path) {
        Ok(b) => Ok(serde_json::from_slice(&b)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.into()),
    }
}
fn save(path: &str, data: &str) -> Result {
    let tmp = format!("{path}.{}.tmp", std::process::id());
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = f
        .write_all(data.as_bytes())
        .and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    Ok(result?)
}
fn remove(path: &str) -> Result {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
struct Site {
    lan: String,
    host: String,
    excluded: Vec<String>,
}
fn site(path: &str) -> Result<Site> {
    let cfg = config(path)?;
    parse_site(&cfg)
}
fn parse_site(cfg: &toml_edit::DocumentMut) -> Result<Site> {
    let get = |key: &str| {
        cfg.get(key)
            .and_then(|v| v.as_str())
            .ok_or("missing network address")
    };
    let host: Ipv4Addr = get("address")?
        .strip_suffix("/24")
        .ok_or("expected /24")?
        .parse()?;
    let router: Ipv4Addr = get("router")?.parse()?;
    let base = u32::from(host) & !255;
    let network = Ipv4Addr::from(base);
    let reserved = [network, Ipv4Addr::from(base + 255), host, router];
    if !host.is_private()
        || base != u32::from(router) & !255
        || network == Ipv4Addr::new(172, 29, 239, 0)
        || reserved
            .iter()
            .enumerate()
            .any(|(i, a)| reserved[..i].contains(a))
    {
        return Err("invalid or overlapping LAN addresses".into());
    }
    Ok(Site {
        lan: format!("{network}/24"),
        host: host.to_string(),
        excluded: reserved.map(|v| v.to_string()).to_vec(),
    })
}
pub fn run(args: Vec<String>) -> Result {
    let a = args.iter().map(String::as_str).collect::<Vec<_>>();
    match a.as_slice() {
        ["network", path @ ..] => {
            let s = site(path.first().copied().unwrap_or(NETWORK))?;
            println!("{} {} {}", s.lan, s.host, s.excluded.join(","));
            Ok(())
        }
        ["install"] => install::run(),
        ["feed"] => feed::run(),
        ["manage", args @ ..] => manage::run(args),
        ["gateway", action] => gateway::run(action),
        ["watch", iface] => watch::run(iface),
        ["pilot", args @ ..] => pilot::run(args),
        ["dns", args @ ..] => dns::run(args),
        ["strategy", args @ ..] => strategy::run(args),
        _ => Err("unknown host command".into()),
    }
}

#[test]
fn private_lan_profiles() {
    for (address, router, valid) in [
        ("10.42.8.23/24", "10.42.8.254", true),
        ("172.20.1.2/24", "172.20.1.1", true),
        ("10.42.8.23/24", "10.42.8.23", false),
        ("10.42.8.23/24", "10.42.9.254", false),
        ("10.42.8.23/16", "10.42.8.1", false),
        ("203.0.113.2/24", "203.0.113.1", false),
        ("172.29.239.2/24", "172.29.239.1", false),
    ] {
        let cfg = format!("address='{address}'\nrouter='{router}'")
            .parse()
            .unwrap();
        let result = parse_site(&cfg);
        assert_eq!(result.is_ok(), valid);
        if let Ok(s) = result {
            assert_eq!(s.host, address.split('/').next().unwrap());
            assert!(s.excluded.contains(&s.host) && s.excluded.contains(&router.into()));
        }
    }
}
