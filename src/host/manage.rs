use super::*;
use std::os::unix::process::CommandExt;
const UNIT: &str = "tsu-gateway.service";
const PILOT: &str = "/etc/tsu/pilot";
fn call(cmd: &str, args: &[&str]) -> Result {
    if !Command::new(cmd).args(args).status()?.success() {
        return Err(format!("{cmd} failed").into());
    }
    Ok(())
}
fn output(cmd: &str, args: &[&str]) -> Result<String> {
    Ok(
        String::from_utf8(Command::new(cmd).args(args).output()?.stdout)?
            .trim()
            .to_owned(),
    )
}
fn active() -> bool {
    call("systemctl", &["is-active", "--quiet", UNIT]).is_ok()
}
fn ui(args: &[&str]) -> Result {
    let mut cmd = if args.first() == Some(&"web") && !Path::new("/run/netns/tsu-gw").exists() {
        let mut cmd = Command::new(UI);
        cmd.args(["--control", "127.0.0.1:0"]);
        cmd
    } else {
        let mut cmd = Command::new("ip");
        cmd.args([
            "netns",
            "exec",
            "tsu-gw",
            UI,
            "--control",
            "127.0.0.1:19349",
        ]);
        cmd
    };
    Err(cmd.env("TSU_HOST_DNS", "1").args(args).exec().into())
}
pub(super) fn run(args: &[&str]) -> Result {
    match args {
        [] | ["tui"] => ui(&[]),
        ["web"] => ui(&["web", "/opt/tsu/web"]),
        [op @ ("start" | "restart" | "stop" | "enable" | "disable")] => {
            if matches!(*op, "start" | "restart") {
                call(UI, &["check-endpoints", CORE])?
            }
            call("systemctl", &[op, UNIT])
        }
        ["logs"] => Err(Command::new("journalctl")
            .args(["-u", UNIT, "-n", "60", "-f"])
            .exec()
            .into()),
        ["events"] => {
            print!("{}", fs::read_to_string("/run/tsu/events")?);
            Ok(())
        }
        ["devices"] => watch::run("devices"),
        ["dns", rest @ ..] => dns::run(&[&["upstream"][..], rest].concat()),
        ["strategy", rest @ ..] if rest.len() <= 2 => {
            let mut cmd = Command::new("ip");
            cmd.args(["netns", "exec", "tsu-gw", UI, "host", "strategy"]);
            if let Some(mode) = rest.first() {
                cmd.args(["set", rest.get(1).copied().unwrap_or(""), mode]);
            } else {
                cmd.arg("show");
            }
            Err(cmd.exec().into())
        }
        ["status"] | ["doctor"] => {
            println!(
                "service: {}   boot: {}",
                output("systemctl", &["is-active", UNIT])?,
                output("systemctl", &["is-enabled", UNIT])?
            );
            println!(
                "gateway: {}",
                fs::read_to_string("/run/tsu/state")
                    .unwrap_or_else(|_| "offline".into())
                    .trim()
            );
            let p = fs::read_to_string(PILOT).unwrap_or_default();
            println!(
                "{}",
                if p.is_empty() {
                    "No client selected"
                } else {
                    p.trim()
                }
            );
            if args == ["doctor"] {
                dns::run(&["upstream"])?;
                call("ip", &["-4", "route", "show", "default"])?;
                call("sysctl", &["net.ipv4.ip_forward"])?;
                for l in output("ip", &["-4", "rule", "show"])?
                    .lines()
                    .filter(|l| l.starts_with("19349:"))
                {
                    println!("{l}")
                }
                let _ = call("nft", &["list", "set", "ip", "tsu_gateway", "healthy"]);
                for s in std::env::var("TSU_CHECK_UNITS")
                    .unwrap_or_else(|_| "ssh".into())
                    .split_whitespace()
                {
                    println!("{s} {}", output("systemctl", &["is-active", s])?)
                }
            }
            if active() { ui(&["status"]) } else { Ok(()) }
        }
        ["tun-addr"] => call(UI, &["tun-addr", "show"]),
        ["tun-addr", "rotate", addr] => {
            let lock = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("/run/lock/tsu-tun-addr.lock")?;
            lock.lock()?;
            let was = active();
            if was {
                call("systemctl", &["stop", UNIT])?
            }
            let result = call(UI, &["tun-addr", "set", addr]);
            if was {
                call("systemctl", &["start", UNIT])?
            }
            result
        }
        ["lan", "all"] | ["pilot", "off"] | ["pilot", _, _] => {
            match args {
                ["lan", "all"] => save(PILOT, &format!("eth0 {} all\n", site(NETWORK)?.lan))?,
                ["pilot", addr, mac] => {
                    let mac = mac.to_ascii_lowercase();
                    pilot::run(&["validate", "eth0", addr, &mac])?;
                    if !output("ip", &["-4", "neigh", "show", "to", addr, "dev", "eth0"])?
                        .contains(&format!("lladdr {mac} "))
                    {
                        return Err("IP/MAC not in eth0 neighbor table".into());
                    }
                    save(PILOT, &format!("eth0 {addr} {mac}\n"))?
                }
                _ => remove(PILOT)?,
            }
            call("systemctl", &["try-restart", UNIT])
        }
        ["-h" | "--help" | "help"] => {
            println!(
                "tsu [tui|web|status|start|stop|restart|logs|events|tun-addr [rotate IPv4]|devices|strategy [manual|auto|failover] [lane]|enable|disable|doctor|dns [IPv4[:PORT]|default]|lan all|pilot IP MAC|pilot off]"
            );
            Ok(())
        }
        _ => Err("See tsu --help".into()),
    }
}
