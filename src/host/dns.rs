use super::*;
const FILE: &str = "/etc/tsu/dns-upstream";
fn endpoint(s: &str) -> Result<String> {
    let (host, port) = s.split_once(':').unwrap_or((s, "53"));
    let ip: Ipv4Addr = host
        .parse()
        .map_err(|_| "需要 IPv4 地址，可附加端口，如 127.0.0.1:5353")?;
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0 && port.bytes().all(|b| b.is_ascii_digit()))
        .ok_or("DNS 端口应为 1 至 65535")?;
    if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
        return Err("需要单播 DNS 地址".into());
    }
    let addr = format!("{ip}:{port}");
    if matches!(addr.as_str(), "198.18.98.5:1053" | "198.18.98.6:53") {
        return Err("不能把中继自身或隧道入口设为过滤上游".into());
    }
    Ok(addr)
}
fn query(addr: &str, name: &str, tcp: bool) -> String {
    let Some((ip, port)) = addr.split_once(':') else {
        return "无响应".into();
    };
    let Ok(out) = Command::new("/usr/bin/dig")
        .args([
            "-r",
            "+time=4",
            "+tries=1",
            "+noall",
            "+comments",
            "+answer",
            "+stats",
            if tcp { "+tcp" } else { "+notcp" },
            "+ignore",
            &format!("@{ip}"),
            "-p",
            port,
            "-q",
            name,
            "-t",
            "A",
        ])
        .output()
    else {
        return "缺少 dig".into();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let field = |key: &str| {
        text.split_once(key)
            .and_then(|(_, s)| s.split_whitespace().next())
            .unwrap_or("")
            .trim_end_matches(',')
    };
    let status = field("status: ");
    let ad = name == "doubleclick.net";
    if !out.status.success() || status.is_empty() {
        return "无响应".into();
    }
    if status != "NOERROR" {
        return if ad && status == "NXDOMAIN" {
            "NXDOMAIN · 可能拦截".into()
        } else {
            status.into()
        };
    }
    let mut ips = Vec::new();
    for line in text.lines() {
        if let [_, _, "IN", "A", ip, ..] = line.split_whitespace().collect::<Vec<_>>().as_slice()
            && let Ok(v) = ip.parse::<Ipv4Addr>()
        {
            if ad && (v.is_loopback() || v.is_unspecified()) {
                return format!("已拦截 · {ip}");
            }
            ips.push(*ip);
        }
    }
    if ips.is_empty() {
        return if ad {
            "空应答 · 可能拦截"
        } else {
            "空应答"
        }
        .into();
    }
    ips.sort_unstable();
    ips.dedup();
    let ms = field("Query time: ");
    if ms.is_empty() {
        ips.join(" ")
    } else {
        format!("{ms} ms  {}", ips.join(" "))
    }
}
fn export(
    path: &str,
    client: &str,
    listen: &str,
    tunnel: &str,
    upstream: &str,
    excluded: Vec<String>,
) -> Result {
    if upstream == listen || upstream == tunnel {
        return Err("DNS 上游与中继或隧道入口冲突".into());
    }
    let cfg = config(path)?;
    let route = cfg.get("route");
    let get = |k: &str| route.and_then(|r| r.get(k));
    let mut out = json!({"Client":client,"Listen":listen,"AdGuard":upstream,"Excluded":excluded,"Tunnel":tunnel,"Domains":{},"Exact":{},"CN":{},"CNExact":{}});
    if let Some(rules) = get("rules").and_then(|r| r.as_array()) {
        for line in rules.iter() {
            let s = line.as_str().ok_or("invalid rule")?.to_lowercase();
            if let [kind, name, target] = s.split(',').map(str::trim).collect::<Vec<_>>().as_slice()
            {
                let table = match *kind {
                    "domain" | "full" => "Exact",
                    "suffix" | "domain-suffix" => "Domains",
                    _ => continue,
                };
                out[table][name.trim_matches('.')] = json!(*target != "direct");
            }
        }
    }
    if get("domestic").and_then(|v| v.as_str()).map_or_else(
        || {
            get("china-direct")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        },
        |v| v == "cn",
    ) {
        out["CN"]["cn"] = json!(true);
        if Path::new("/etc/tsu/GeoSite.dat").is_file() {
            for rule in crate::geo::load("geosite", "cn", "direct")?.0.iter() {
                if let [kind, name, _] = rule.split(',').collect::<Vec<_>>().as_slice() {
                    out[if *kind == "domain" { "CNExact" } else { "CN" }][*name] = json!(true);
                }
            }
        } else {
            eprintln!("GeoSite.dat missing, domestic DNS limited to .cn")
        }
    }
    println!("{out}");
    Ok(())
}
pub(super) fn run(args: &[&str]) -> Result {
    run_with_file(args, FILE)
}
fn run_with_file(args: &[&str], file: &str) -> Result {
    let site = Path::new(NETWORK)
        .try_exists()?
        .then(|| site(NETWORK))
        .transpose()?;
    let default = format!("{}:53", site.as_ref().map_or("127.0.0.1", |s| &s.host));
    match args {
        ["upstream", v] | ["panel", "save", v] => {
            if *v == "default" {
                remove(file)?
            } else {
                save(file, &format!("{}\n", endpoint(v)?))?
            }
        }
        ["upstream"] | ["panel", "read"] | ["panel", "test", _] | ["export", _, _, _, _] => {}
        _ => return Err("无效的 DNS 操作".into()),
    }
    let saved = if Path::new(file).try_exists()? {
        endpoint(fs::read_to_string(file)?.trim())?
    } else {
        default.clone()
    };
    if let ["export", path, client, listen, tunnel] = args {
        return export(
            path,
            client,
            listen,
            tunnel,
            &saved,
            site.map(|s| s.excluded).unwrap_or_default(),
        );
    }
    if let ["upstream", _] = args {
        println!("过滤 DNS 已保存为 {saved}，执行 tsu restart 后生效");
        return Ok(());
    }
    let live = read("/run/tsu/dns.json")?;
    if args == ["upstream"] {
        println!(
            "过滤 DNS · 已保存 {saved} · 运行中 {}",
            live["AdGuard"].as_str().unwrap_or("未运行")
        );
        return Ok(());
    }
    let mut state = json!({"saved":saved,"default":default,"active":live["AdGuard"]});
    if let ["panel", "test", input] = args {
        let lower = input.to_ascii_lowercase();
        let name = lower.strip_suffix('.').unwrap_or(&lower);
        if name.len() > 253
            || !name.contains('.')
            || name.split('.').any(|l| {
                l.is_empty()
                    || l.len() > 63
                    || l.starts_with('-')
                    || l.ends_with('-')
                    || !l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        {
            return Err("请输入域名，不含协议、路径或端口".into());
        }
        state["domain"] = json!(name);
        let mut jobs = vec![
            ("udp", saved.as_str(), "www.baidu.com", false),
            ("tcp", &saved, "www.baidu.com", true),
            ("ad", &saved, "doubleclick.net", false),
            ("origin", &saved, name, false),
        ];
        if let Some(addr) = live["Listen"].as_str() {
            jobs.extend([
                ("relay", addr, name, false),
                ("relay_ad", addr, "doubleclick.net", false),
            ])
        }
        std::thread::scope(|s| {
            let tasks = jobs
                .into_iter()
                .map(|(k, a, n, t)| (k, s.spawn(move || query(a, n, t))))
                .collect::<Vec<_>>();
            for (k, h) in tasks {
                state[k] = json!(h.join().unwrap_or_default());
            }
        });
    }
    println!("{state}");
    Ok(())
}

#[test]
fn upstream_validation_and_reset() {
    let path = std::env::temp_dir().join(format!("tsui-dns-test-{}", std::process::id()));
    let file = path.to_str().unwrap();
    assert!(!path.exists());
    assert_eq!(endpoint("192.168.1.3").unwrap(), "192.168.1.3:53");
    run_with_file(&["upstream", "127.0.0.1:5353"], file).unwrap();
    for bad in [
        "198.18.98.5:1053",
        "198.18.98.6:53",
        "0.0.0.0",
        "bad",
        "127.0.0.1:0",
        "127.0.0.1:65536",
    ] {
        assert!(run_with_file(&["upstream", bad], file).is_err());
    }
    assert_eq!(fs::read_to_string(file).unwrap().trim(), "127.0.0.1:5353");
    run_with_file(&["upstream", "default"], file).unwrap();
    assert!(!path.exists());
}
