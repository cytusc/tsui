use super::*;
use std::process::{Child, Stdio};
const RULES: &str = r#"table ip tsu_gateway {
    set healthy { type ifname; flags timeout; timeout 35s; }
    chain select_client {
        type filter hook prerouting priority -145; policy accept;
        ip saddr { $excluded } return
        fib daddr type local return
        ip daddr { 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 127.0.0.0/8, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16, 198.18.0.0/15, 224.0.0.0/3 } return
        meta l4proto { tcp, udp } th dport 53 return
    }
    chain pilot_dns {
        type nat hook prerouting priority -105; policy accept;
        ip saddr { $excluded } return
    }
    chain uplink {
        type nat hook postrouting priority 99; policy accept;
        iifname "tsu-wan" ip saddr 198.18.98.2 oifname "eth0" masquerade
    }
}"#;
// Only fixed commands and validated IPv4 addresses are interpolated here.
fn command(line: &str) -> Command {
    let mut args = line.split_ascii_whitespace();
    let mut cmd = Command::new(args.next().unwrap());
    cmd.args(args);
    cmd
}
fn apply(line: &str) -> Result {
    if !command(line).status()?.success() {
        return Err(format!("failed: {line}").into());
    }
    Ok(())
}
fn capture(line: &str) -> Result<String> {
    let out = command(line).output()?;
    if !out.status.success() {
        return Err(format!("failed: {line}").into());
    }
    Ok(String::from_utf8(out.stdout)?.trim().into())
}
fn mark(name: &str) -> Result {
    Ok(fs::write(format!("/run/tsu/{name}"), "")?)
}
fn cleanup() -> Result {
    for (name, line) in [
        ("nft", "nft delete table ip tsu_gateway"),
        (
            "rule",
            "ip -4 rule del pref 19349 fwmark 0x19349001 lookup 19349",
        ),
        ("lan", "ip link del tsu-lan"),
        ("wan", "ip link del tsu-wan"),
        ("ns", "ip netns del tsu-gw"),
    ] {
        let path = format!("/run/tsu/{name}");
        if Path::new(&path).exists() {
            let _ = apply(line);
            remove(&path)?
        }
    }
    for name in ["dns.json", "pid", "state"] {
        remove(&format!("/run/tsu/{name}"))?
    }
    Ok(())
}
struct Children(Vec<Child>);
impl Drop for Children {
    fn drop(&mut self) {
        let _ = apply("nft flush set ip tsu_gateway healthy");
        for c in &mut self.0 {
            if matches!(c.try_wait(), Ok(None)) {
                let _ = command("kill -TERM").arg(c.id().to_string()).status();
            }
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        for child in &mut self.0 {
            while matches!(child.try_wait(), Ok(None)) {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}
pub(super) fn run(action: &str) -> Result {
    match action {
        "cleanup" => return cleanup(),
        "run" => {}
        _ => return Err("expected run or cleanup".into()),
    }
    let stopping = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(signal, stopping.clone())?;
    }
    let trial = capture(&format!("{UI} tun-addr begin"))?;
    if capture("sysctl -n net.ipv4.ip_forward")? != "1" {
        return Err("IPv4 forwarding is off".into());
    }
    if !command("ip -4 route show table 19349")
        .output()?
        .stdout
        .is_empty()
        || capture("ip -4 rule")?
            .lines()
            .any(|l| l.starts_with("19349:"))
        || !capture("ip -4 route show root 198.18.98.0/29")?.is_empty()
    {
        return Err("gateway route conflict".into());
    }
    let s = site(NETWORK)?;
    if !capture("ip -4 -o addr show dev eth0")?.contains(&format!(" {}/24 ", s.host)) {
        return Err("network.toml does not match eth0".into());
    }
    let path = "/etc/tsu/pilot";
    let pilot = if Path::new(path).try_exists()? {
        fs::read_to_string(path)?
    } else {
        String::new()
    };
    let (iface, client, source, matcher, all) =
        match pilot.split_whitespace().collect::<Vec<_>>().as_slice() {
            [] => ("", "", String::new(), String::new(), false),
            ["eth0", lan, "all"] if *lan == s.lan => {
                ("eth0", *lan, s.lan.clone(), format!("ip saddr {lan}"), true)
            }
            [i, c, m] => {
                pilot::run(&["validate", i, c, m])?;
                (
                    *i,
                    *c,
                    format!("{c}/32"),
                    format!("ip saddr {c} ether saddr {m}"),
                    false,
                )
            }
            _ => return Err("bad pilot".into()),
        };
    apply("ip netns add tsu-gw")?;
    mark("ns")?;
    let net = |cmd: &str| apply(&format!("ip netns exec tsu-gw {cmd}"));
    net("ip link set lo up")?;
    for side in ["wan", "lan"] {
        apply(&format!(
            "ip link add tsu-{side} type veth peer name {side}0 netns tsu-gw"
        ))?;
        mark(side)?;
        apply(&format!("ip link set tsu-{side} up"))?;
        net(&format!("ip link set {side}0 up"))?
    }
    apply("ip addr add 198.18.98.1/30 dev tsu-wan")?;
    apply("ip addr add 198.18.98.5/30 dev tsu-lan")?;
    apply("sysctl -qw net.ipv4.conf.tsu-lan.rp_filter=2")?;
    net("ip addr add 198.18.98.2/30 dev wan0")?;
    net("ip addr add 198.18.98.6/30 dev lan0")?;
    net("ip route add default via 198.18.98.1")?;
    if !all {
        net(&format!("ip route add {} via 198.18.98.1", s.lan))?
    }
    if !client.is_empty() {
        net(&format!("ip route add {source} via 198.18.98.5"))?
    }
    apply("ip route add table 19349 default via 198.18.98.6 dev tsu-lan")?;
    if !client.is_empty() {
        apply(&format!(
            "ip -4 rule add pref 19349 iif {iface} from {source} fwmark 0x19349001 lookup 19349"
        ))?;
        mark("rule")?
    }
    apply("nft create table ip tsu_gateway")?;
    mark("nft")?;
    nft(&RULES.replace("$excluded", &s.excluded.join(",")))?;
    let mut children = Children(Vec::new());
    if !client.is_empty() {
        apply(&format!(
            "nft add rule ip tsu_gateway select_client iifname @healthy {matcher} counter meta mark set 0x19349001"
        ))?;
        net(
            "iptables -t nat -A PREROUTING -i lan0 -s 198.18.98.5 -d 198.18.98.6 -p udp --dport 53 -j DNAT --to-destination 1.1.1.1:53",
        )?;
        net("iptables -t nat -A POSTROUTING -s 198.18.98.5 -o yamabiko0 -j MASQUERADE")?;
        let data = capture(&format!(
            "{UI} host dns export {CORE} {client} 198.18.98.5:1053 198.18.98.6:53"
        ))?;
        save("/run/tsu/dns.json", &data)?;
        children.0.push(command("setpriv --reuid=nobody --regid=nogroup --clear-groups --no-new-privs /opt/tsu/tsu-dns").stdin(Stdio::from(fs::File::open("/run/tsu/dns.json")?)).spawn()?);
        for proto in ["udp", "tcp"] {
            apply(&format!(
                "nft add rule ip tsu_gateway pilot_dns iifname @healthy {matcher} ip daddr {} {proto} dport 53 counter dnat to 198.18.98.5:1053",
                s.host
            ))?
        }
    }
    let core =
        command("ip netns exec tsu-gw /opt/tsu/yamabiko -config /etc/tsu/yamabiko.toml").spawn()?;
    let pid = core.id();
    children.0.push(core);
    save("/run/tsu/pid", &format!("{pid}\n"))?;
    children.0.push(
        Command::new(UI)
            .args(["host", "watch", iface])
            .env("TSU_ADDRESS_TRIAL", trial)
            .spawn()?,
    );
    loop {
        if stopping.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        for child in &mut children.0 {
            if let Some(status) = child.try_wait()? {
                return Err(format!("gateway child exited: {status}").into());
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(200))
    }
}
