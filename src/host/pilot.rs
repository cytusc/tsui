use super::*;
fn output(cmd: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(cmd).args(args).output()?;
    if !out.status.success() {
        return Err(format!("{cmd} failed").into());
    }
    Ok(String::from_utf8(out.stdout)?)
}
pub(super) fn probe() -> Result<bool> {
    if !strategy::enabled()? {
        return Ok(false);
    }
    let s = site(NETWORK)?;
    let net = if fs::read_to_string("/etc/tsu/pilot").is_ok_and(|v| v.starts_with("tsu-test ")) {
        "172.29.239.2/32"
    } else {
        &s.lan
    };
    let nat = output("iptables", &["-t", "nat", "-S", "POSTROUTING"])?;
    if !nat
        .lines()
        .any(|l| l.contains(&format!("-s {net} -o yamabiko0 ")) && l.contains("-j MASQUERADE"))
    {
        return Ok(false);
    }
    let agent = strategy::http_agent();
    let status = strategy::api(&agent, "status", false, 2)?;
    if status["stats"]["secured"] != true {
        return Ok(false);
    }
    let active = status["active"].as_str().ok_or("missing exit")?;
    let cfg = config(CORE)?;
    let mut hosts = Vec::new();
    for node in cfg
        .get("nodes")
        .and_then(|v| v.as_array())
        .ok_or("missing nodes")?
        .iter()
    {
        let u = url::Url::parse(node.as_str().ok_or("node")?)?;
        let encoded = format!(
            "n={}",
            u.fragment()
                .unwrap_or_default()
                .replace('+', "%2B")
                .replace('&', "%26")
        );
        if url::form_urlencoded::parse(encoded.as_bytes()).any(|(_, v)| v == active)
            && let Some(host) = u.host_str()
        {
            hosts.push(format!("ip={host}"))
        }
    }
    for (host, addr) in [
        ("www.cloudflare.com", "104.16.124.96"),
        ("one.one.one.one", "1.1.1.1"),
    ] {
        if !output("ip", &["route", "get", addr])?.contains("dev yamabiko0 ") {
            continue;
        }
        if let Ok(body) = output(
            "curl",
            &[
                "-q4fs",
                "--noproxy",
                "*",
                "--max-time",
                "5",
                "--resolve",
                &format!("{host}:443:{addr}"),
                &format!("https://{host}/cdn-cgi/trace"),
            ],
        ) && body.lines().any(|l| hosts.iter().any(|h| h == l))
        {
            return Ok(true);
        }
    }
    Ok(false)
}
pub(super) fn run(args: &[&str]) -> Result {
    let s = site(NETWORK)?;
    match args {
        ["validate", iface, addr, mac] => {
            let ip: Ipv4Addr = addr.parse()?;
            let valid = match *iface {
                "tsu-test" => *addr == "172.29.239.2",
                "eth0" => {
                    ip.octets()[..3] == s.host.parse::<Ipv4Addr>()?.octets()[..3]
                        && !s.excluded.iter().any(|a| a == addr)
                }
                _ => false,
            };
            if !valid
                || mac.split(':').count() != 6
                || !mac.split(':').all(|v| {
                    v.len() == 2
                        && v.bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                })
                || u8::from_str_radix(&mac[..2], 16)? & 1 != 0
                || *mac == "00:00:00:00:00:00"
            {
                return Err("Invalid client interface, IPv4 or MAC".into());
            }
        }
        ["wan-ok"] => {
            if !strategy::enabled()? {
                return Err("gateway disabled".into());
            }
            output(
                "curl",
                &[
                    "-q4s",
                    "--noproxy",
                    "*",
                    "--max-time",
                    "5",
                    "-o",
                    "/dev/null",
                    "https://www.baidu.com/",
                ],
            )?;
        }
        ["probe"] => {
            let healthy = probe().unwrap_or(false);
            if Path::new("/etc/tsu/strategies.json").exists() {
                let mut cmd = Command::new(UI);
                cmd.args([
                    "host",
                    "strategy",
                    "tick",
                    if healthy { "ok" } else { "down" },
                ])
                .stdin(std::process::Stdio::null());
                let child = cmd.spawn()?;
                drop(child);
            }
            if !healthy {
                std::process::exit(1)
            }
        }
        _ => return Err("invalid pilot command".into()),
    }
    Ok(())
}
