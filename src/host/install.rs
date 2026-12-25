use super::*;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
fn copy(from: impl AsRef<Path>, to: &str, mode: u32) -> Result {
    fs::copy(from, to)?;
    fs::set_permissions(to, fs::Permissions::from_mode(mode))?;
    Ok(())
}
fn call(name: &str, args: &[&str]) -> Result {
    if !Command::new(name).args(args).status()?.success() {
        return Err(format!("{name} failed").into());
    }
    Ok(())
}
pub(super) fn run() -> Result {
    for path in [
        "/etc/tsu",
        "/opt/tsu",
        "/usr/local/bin/tsu",
        "/etc/systemd/system/tsu-gateway.service",
    ] {
        if Path::new(path).try_exists()? {
            return Err(format!("{path} exists; first installation only").into());
        }
    }
    let core = std::env::var_os("YAMABIKO").ok_or("Set YAMABIKO to the Yamabiko binary")?;
    if !Path::new(&core).is_file() || fs::metadata(&core)?.permissions().mode() & 0o111 == 0 {
        return Err("invalid YAMABIKO".into());
    }
    let paths = std::env::var_os("PATH").ok_or("PATH")?;
    for tool in [
        "curl",
        "ip",
        "iptables",
        "nft",
        "systemctl",
        "setpriv",
        "timeout",
        "sysctl",
        "date",
        "kill",
        "systemd-analyze",
        "cp",
    ] {
        if !std::env::split_paths(&paths).any(|dir| {
            fs::metadata(dir.join(tool))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        }) {
            return Err(format!("missing {tool}").into());
        }
    }
    let units = [
        "tsu-gateway.service",
        "tsu-web.service",
        "tsu-web.socket",
        "tsu-web-proxy.service",
    ];
    for f in [
        "tsu-linux-arm64",
        "tsu-dns",
        "gateway",
        "tsu",
        "web/index.html",
    ]
    .into_iter()
    .chain(units)
    {
        if !Path::new(f).is_file() {
            return Err(format!("missing {f}").into());
        }
    }
    let s = site("network.toml")?;
    let lan = s.lan;
    let ip = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "dev", "eth0"])
        .output()?;
    if !ip.status.success() || !String::from_utf8(ip.stdout)?.contains(&format!(" {}/24 ", s.host))
    {
        return Err("network.toml does not match eth0".into());
    }
    let tun_addr = crate::config::initial_tun_address(100, 254)?;
    let content = format!(
        r#"control = "127.0.0.1:19349"
tun = "yamabiko0"
tun-addr = "{tun_addr}"
tun-mtu = 1380
dns = []
[fec]
enabled = true
[route]
domestic = "cn"
[names]
remember = false
[gateway]
enabled = true
lan = ["{lan}", "172.29.239.2/32"]
"#
    );
    content.parse::<toml_edit::DocumentMut>()?;
    fs::DirBuilder::new().mode(0o700).create("/etc/tsu")?;
    save(CORE, &content)?;
    copy("network.toml", NETWORK, 0o600)?;
    for path in ["/opt/tsu", "/opt/tsu/web"] {
        fs::create_dir(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?
    }
    copy(core, "/opt/tsu/yamabiko", 0o755)?;
    copy("tsu-linux-arm64", UI, 0o755)?;
    call("cp", &["-a", "web/.", "/opt/tsu/web/"])?;
    for f in ["gateway", "tsu-dns"] {
        copy(f, &format!("/opt/tsu/{f}"), 0o755)?
    }
    copy("tsu", "/usr/local/bin/tsu", 0o755)?;
    for unit in units {
        copy(unit, &format!("/etc/systemd/system/{unit}"), 0o644)?
    }
    call("systemd-analyze", &[&["verify"][..], &units].concat())?;
    call("systemctl", &["daemon-reload"])?;
    call("systemctl", &["start", "tsu-web.socket"])
}
