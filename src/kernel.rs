//! 内核只从两个固定 GitHub Release 渠道下载。面板不能指定文件路径或 URL。
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path, sync::Mutex, time::Duration};

type Result<T> = std::result::Result<T, String>;
const LIMIT: u64 = 64 << 20;
// Keep one verified binary in memory. A dismissed dialog never leaves a .next file.
struct Prepared {
    from: String,
    tag: String,
    hash: String,
    data: Vec<u8>,
}
static PREPARED: Mutex<Option<Prepared>> = Mutex::new(None);

pub fn busy() -> bool {
    #[cfg(target_os = "linux")]
    if Path::new(PENDING).exists() {
        return true;
    }
    PREPARED.try_lock().is_err()
}

fn version(v: &str) -> Option<(Vec<u32>, Option<u32>)> {
    let v = v.strip_prefix('v').unwrap_or(v);
    let (base, rev) = match v.split_once("-perf.") {
        Some((base, r)) if !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit()) => {
            (base, Some(r.parse().ok()?))
        }
        Some(_) => return None,
        None => (v, None),
    };
    if !base.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        return None;
    }
    let mut parts = base
        .split('.')
        .map(str::parse)
        .collect::<std::result::Result<Vec<u32>, _>>()
        .ok()?;
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    parts.resize(3, 0);
    Some((parts, rev))
}

pub fn channel(v: &str) -> Result<&'static str> {
    match version(v) {
        Some((_, Some(_))) => Ok("custom"),
        Some((_, None)) => Ok("official"),
        None => Err("无法识别运行内核版本".into()),
    }
}

pub fn newer(candidate: &str, current: &str) -> bool {
    matches!((version(candidate),version(current)),(Some(a),Some(b)) if a.1.is_some()==b.1.is_some() && a>b)
}

fn repo(source: &str) -> Result<&'static str> {
    match source {
        "official" => Ok("AFK-in-RL/yamabiko"),
        "custom" => Ok("cytusc/yamabiko"),
        _ => Err("未知内核渠道".into()),
    }
}

fn get(url: &str, limit: u64) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    ureq::get(url)
        .set("User-Agent", "TSUI-kernel")
        .timeout(Duration::from_secs(90))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => "当前渠道没有可用的正式发行包".to_string(),
            ureq::Error::Status(code, _) => format!("获取发行文件失败（HTTP {code}）"),
            _ => "无法连接 GitHub，请检查网络".to_string(),
        })?
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "读取发行文件失败")?;
    if buf.len() as u64 > limit {
        return Err("发行文件过大".into());
    }
    Ok(buf)
}

struct Release {
    tag: String,
    url: String,
    hash: String,
}

fn release(source: &str, value: &Value) -> Result<Release> {
    let repo = repo(source)?;
    let tag = value["tag_name"].as_str().ok_or("缺少版本标签")?;
    if channel(tag)? != source || value["draft"] != false || value["prerelease"] != false {
        return Err("发行渠道或状态不匹配".into());
    }
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-amd64.zip",
        ("linux", "x86_64") => "linux-amd64.tar.gz",
        ("linux", "aarch64") => "linux-arm64.tar.gz",
        _ => return Err("不支持当前平台".into()),
    };
    let name = format!("yamabiko-{}-{platform}", tag.trim_start_matches('v'));
    let asset = value["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == name))
        .ok_or("缺少当前架构的内核")?;
    let hash = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("发行包缺少 SHA256")?;
    Ok(Release {
        tag: tag.into(),
        url: format!("https://github.com/{repo}/releases/download/{tag}/{name}"),
        hash: hash.into(),
    })
}

fn latest(source: &str) -> Result<Release> {
    let url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        repo(source)?
    );
    let data = get(&url, 2 << 20)?;
    release(
        source,
        &serde_json::from_slice(&data).map_err(|_| "发行信息无效")?,
    )
}

pub fn check(source: &str) -> Result<String> {
    Ok(latest(source)?.tag)
}

fn binary(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        let mut zip =
            zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| "ZIP 格式错误")?;
        for i in 0..zip.len() {
            let entry = zip.by_index(i).map_err(|_| "ZIP 条目无效")?;
            if entry
                .name()
                .map_err(|_| "无效的 ZIP 文件名")?
                .rsplit('/')
                .next()
                == Some("yamabiko.exe")
            {
                entry
                    .take(LIMIT + 1)
                    .read_to_end(&mut out)
                    .map_err(|_| "解压失败")?;
                break;
            }
        }
        if !out.starts_with(b"MZ") {
            return Err("找不到 Windows 内核".into());
        }
    }
    #[cfg(target_os = "linux")]
    {
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes).take(2 * LIMIT));
        for entry in archive.entries().map_err(|_| "归档无效")? {
            let e = entry.map_err(|_| "归档条目错误")?;
            if e.header().entry_type().is_file()
                && e.path().map_err(|_| "路径无效")?.ends_with("yamabiko")
            {
                e.take(LIMIT + 1)
                    .read_to_end(&mut out)
                    .map_err(|_| "解压失败")?;
                break;
            }
        }
        if !out.starts_with(b"\x7fELF") {
            return Err("找不到 Linux 内核".into());
        }
    }
    if out.is_empty() || out.len() as u64 > LIMIT {
        return Err("内核大小无效".into());
    }
    Ok(out)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn io(e: std::io::Error) -> String {
    e.to_string()
}

fn download(release: &Release) -> Result<Vec<u8>> {
    let archive = get(&release.url, LIMIT)?;
    if digest(&archive) != release.hash {
        return Err("内核归档摘要不符".into());
    }
    binary(&archive)
}

fn stage(core: &Path, data: &[u8]) -> Result<()> {
    let next = core.with_extension("next");
    if core.with_extension("previous").exists() {
        return Err("检测到上次未完成的切换，已保留恢复文件".into());
    }
    let mut file = fs::File::create_new(&next).map_err(io)?;
    let res = (|| {
        use std::io::Write;
        file.write_all(data).map_err(io)?;
        file.sync_all().map_err(io)?;
        drop(file);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&next, fs::Permissions::from_mode(0o755)).map_err(io)?;
        }
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(next);
    }
    res
}

// The caller owns process lifecycle. Keep the original file until the new
// process reports the expected version and a live path.
fn switch(
    core: &Path,
    tag: &str,
    mut stop: impl FnMut() -> Result<()>,
    mut start: impl FnMut(Option<&str>) -> Result<()>,
) -> Result<()> {
    let next = core.with_extension("next");
    let old = core.with_extension("previous");
    let marker = core.with_file_name("yamabiko.version");
    if old.exists() || !next.is_file() {
        return Err("内核暂存状态异常".into());
    }
    stop()?;
    if let Err(e) = fs::rename(core, &old) {
        start(None)?;
        return Err(io(e));
    }
    let result = fs::rename(&next, core)
        .map_err(io)
        .and_then(|_| start(Some(tag)))
        .and_then(|_| {
            let tmp = marker.with_extension("version.tmp");
            fs::write(&tmp, format!("{tag}\n")).map_err(io)?;
            fs::rename(tmp, &marker).map_err(io)
        });
    if let Err(e) = result {
        if core.exists() {
            stop().map_err(|s| format!("{e}，停止失败：{s}，旧文件已保留"))?;
        }
        fs::rename(&old, core).map_err(|s| format!("恢复文件失败：{s}"))?;
        start(None).map_err(|s| format!("已恢复旧文件，但启动失败：{s}"))?;
        return Err(format!("{e}，已恢复旧内核"));
    }
    fs::remove_file(old).map_err(|e| format!("新内核已运行，清理失败：{e}"))
}

fn live(base: &str) -> Result<Value> {
    let (_, v) = crate::api::request(
        &crate::api::agent(),
        base,
        crate::api::Job::Get(crate::api::Readout::Status),
    );
    v.map_err(|_| "无法读取正在运行的内核".to_string())
}
pub fn snapshot(base: &str, managed: bool) -> Result<Value> {
    let status = live(base)?;
    let v = status["version"].as_str().ok_or("缺少运行版本")?;
    Ok(
        json!({"version":v,"channel":channel(v)?,"managed":managed,"busy":busy(),"arch":std::env::consts::ARCH,"os":std::env::consts::OS}),
    )
}

fn healthy(v: &Value, tag: &str) -> bool {
    v["version"]
        .as_str()
        .is_some_and(|s| s.trim_start_matches('v') == tag.trim_start_matches('v'))
        && (v["stats"]["rtt_ms"].as_f64().is_some_and(|r| r > 0.)
            || v["paths"].as_array().is_some_and(|a| {
                a.iter()
                    .any(|p| p["active"] == true && p["received"].as_u64().unwrap_or(0) > 0)
            }))
}

#[cfg(windows)]
pub fn windows_switch(
    core: &Path,
    base: &str,
    tag: &str,
    stop: impl FnMut() -> Result<()>,
    mut start: impl FnMut() -> Result<()>,
) -> Result<()> {
    switch(core, tag, stop, |expected| {
        start()?;
        if let Some(tag) = expected {
            for _ in 0..25 {
                if live(base).is_ok_and(|v| healthy(&v, tag)) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            return Err("版本或路径验证超时".into());
        }
        Ok(())
    })
}

#[cfg(target_os = "linux")]
const CORE: &str = "/opt/tsu/yamabiko";
#[cfg(target_os = "linux")]
const PENDING: &str = "/run/tsu-kernel.pending";

#[cfg(target_os = "linux")]
fn launch(tag: &str) -> Result<()> {
    use std::io::Write;
    let mut f = fs::File::create_new(PENDING).map_err(io)?;
    let result = (|| {
        f.write_all(tag.as_bytes()).map_err(io)?;
        let result = std::process::Command::new("systemd-run")
            .args([
                "--collect",
                "--unit=tsu-kernel-switch",
                "--on-active=2s",
                "/opt/tsu/tsubasa-tui",
                "kernel-switch",
            ])
            .status()
            .map_err(io)?;
        if !result.success() {
            return Err("无法启动独立切换任务".into());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(PENDING);
    }
    result
}

#[cfg(target_os = "linux")]
pub fn executor() -> Result<()> {
    use std::process::Command;
    let tag = fs::read_to_string(PENDING).map_err(io)?;
    channel(&tag)?;
    let service = |op: &str| {
        if Command::new("systemctl")
            .args([op, "tsu-gateway.service"])
            .status()
            .map_err(io)?
            .success()
        {
            Ok(())
        } else {
            Err(format!("网关操作失败：{op}"))
        }
    };
    let core = Path::new(CORE);
    let result = switch(
        core,
        &tag,
        || service("stop"),
        |expected| {
            service("start")?;
            for _ in 0..45 {
                std::thread::sleep(Duration::from_secs(1));
                if !fs::read_to_string("/run/tsu/state")
                    .is_ok_and(|s| matches!(s.trim(), "active" | "ready"))
                {
                    continue;
                }
                let Ok(out) = Command::new("ip")
                    .args([
                        "netns",
                        "exec",
                        "tsu-gw",
                        "curl",
                        "--noproxy",
                        "*",
                        "-fsS",
                        "--max-time",
                        "2",
                        "http://127.0.0.1:19349/status",
                    ])
                    .output()
                else {
                    continue;
                };
                if out.status.success()
                    && serde_json::from_slice::<Value>(&out.stdout)
                        .is_ok_and(|v| expected.is_none_or(|t| healthy(&v, t)))
                {
                    return Ok(());
                }
            }
            Err("网关健康检查未通过".into())
        },
    );
    let _ = fs::remove_file(core.with_extension("next"));
    fs::remove_file(PENDING).map_err(io)?;
    result
}

pub enum Action<'a> {
    Download,
    Confirm { tag: &'a str, hash: &'a str },
    Install(&'a str),
}

fn take_download(
    slot: &mut Option<Prepared>,
    current: &str,
    tag: &str,
    hash: &str,
) -> Result<Vec<u8>> {
    slot.take_if(|p| p.from == current && p.tag == tag && p.hash == hash)
        .map(|p| p.data)
        .ok_or_else(|| "运行版本或下载内容已变化，请重新下载".into())
}

pub fn install(source: &str, tag: &str, base: &str) -> Result<Value> {
    manage(source, base, Action::Install(tag))
}

pub fn manage(source: &str, base: &str, action: Action<'_>) -> Result<Value> {
    let mut slot = PREPARED.try_lock().map_err(|_| "内核操作正在进行")?;
    if crate::update::writes_blocked() {
        return Err("应用升级正在进行".into());
    }
    #[cfg(windows)]
    let core = crate::tray::managed_core()?;
    #[cfg(target_os = "linux")]
    let core = Path::new(CORE).to_owned();
    #[cfg(target_os = "linux")]
    if Path::new(PENDING).exists() || base != "http://127.0.0.1:19349" {
        return Err("需要已启动的受管网关".into());
    }
    let status = live(base)?;
    let current = status["version"].as_str().ok_or("缺少运行版本")?;
    let active = channel(current)?;
    let (tag, data) = match action {
        Action::Confirm { tag, hash } => {
            if channel(tag)? != source {
                return Err("内核渠道与版本不匹配".into());
            }
            (tag, take_download(&mut slot, current, tag, hash)?)
        }
        Action::Download | Action::Install(_) => {
            let release = latest(source)?;
            if matches!(action, Action::Install(tag) if release.tag != tag) {
                return Err("发行版本已变化，请重新检查".into());
            }
            if active == source && !newer(&release.tag, current) {
                return Err("当前渠道没有更高版本".into());
            }
            if let Action::Install(tag) = action {
                (tag, download(&release)?)
            } else {
                // Reuse a cancelled download only after rechecking the published digest.
                let response = json!({"version":release.tag,"hash":release.hash,"from":current});
                if !slot.as_ref().is_some_and(|p| {
                    p.from == current && p.tag == release.tag && p.hash == release.hash
                }) {
                    let data = download(&release)?;
                    *slot = Some(Prepared {
                        from: current.to_owned(),
                        tag: release.tag,
                        hash: release.hash,
                        data,
                    });
                }
                return Ok(response);
            }
        }
    };
    *slot = None;
    stage(&core, &data)?;
    #[cfg(windows)]
    let result = crate::tray::switch_core(tag);
    #[cfg(target_os = "linux")]
    let result = launch(tag);
    if result.is_err() {
        let _ = fs::remove_file(core.with_extension("next"));
    }
    result?;
    Ok(json!({"version":tag,"pending":cfg!(target_os="linux")}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirmation_consumes_only_matching_download_once() {
        let mut slot = Some(Prepared {
            from: "310.34".into(),
            tag: "v310.34-perf.1".into(),
            hash: "abc".into(),
            data: vec![42],
        });
        let tag = "v310.34-perf.1";
        assert!(take_download(&mut slot, "310.35", tag, "abc").is_err());
        assert!(take_download(&mut slot, "310.34", "v310.35", "abc").is_err());
        assert!(take_download(&mut slot, "310.34", tag, "def").is_err());
        assert_eq!(
            take_download(&mut slot, "310.34", tag, "abc").unwrap(),
            vec![42]
        );
        assert!(take_download(&mut slot, "310.34", tag, "abc").is_err());
    }

    #[test]
    fn release_requires_matching_channel_platform_and_digest() {
        let assets=["linux-arm64.tar.gz","windows-amd64.zip","linux-amd64.tar.gz"].map(|suffix|json!({
                "name":format!("yamabiko-310.34-perf.10-{suffix}"),"digest":format!("sha256:{}","a".repeat(64))
            }));
        let mut data =
            json!({"tag_name":"v310.34-perf.10","draft":false,"prerelease":false,"assets":assets});
        assert!(release("official", &data).is_err());
        let candidate = release("custom", &data).unwrap();
        assert!(
            candidate
                .url
                .starts_with("https://github.com/cytusc/yamabiko/releases/download/")
        );
        data["prerelease"] = json!(true);
        assert!(release("custom", &data).is_err());
        data["prerelease"] = json!(false);
        for asset in data["assets"].as_array_mut().unwrap() {
            asset["digest"] = json!(null);
        }
        assert!(release("custom", &data).is_err());
        data["assets"] = json!([]);
        assert!(release("custom", &data).is_err());
    }
    #[test]
    fn revisions_and_channels() {
        assert!(newer("v310.34.1", "v310.34"));
        assert!(newer("v310.34-perf.10", "310.34-perf.9"));
        assert!(newer("v310.35-perf.1", "310.34-perf.10"));
        assert!(!newer("v310.35", "310.34-perf.9"));
        assert!(!newer("v310.34-perf.9", "310.34-perf.10"));
        assert!(channel("../v310.34").is_err());
        assert!(repo("https://example.com").is_err());
        assert!(binary(b"bad").is_err());
    }
    #[test]
    fn require_expected_live_path() {
        let mut v = json!({"version":"310.34","stats":{"rtt_ms":0}});
        assert!(!healthy(&v, "310.34"));
        v["stats"]["rtt_ms"] = json!(100);
        assert!(!healthy(&v, "310.34-perf.9"));
        assert!(healthy(&v, "v310.34"));
    }
    #[test]
    fn failure_restores_binary_and_marker() {
        let dir = std::env::temp_dir().join(format!("tsui-switch-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let core = dir.join("yamabiko.exe");
        let marker = core.with_extension("version");
        fs::write(&core, b"old").unwrap();
        fs::write(&marker, "old").unwrap();
        fs::write(core.with_extension("next"), b"candidate").unwrap();
        let mut restored = false;
        let err = switch(
            &core,
            "v310.34",
            || Ok(()),
            |expected| {
                if expected.is_some() {
                    return Err("probe failed".into());
                }
                restored = true;
                Ok(())
            },
        );
        assert!(err.is_err() && restored);
        assert_eq!(fs::read(&core).unwrap(), b"old");
        assert_eq!(fs::read(&marker).unwrap(), b"old");
        fs::write(core.with_extension("next"), b"candidate").unwrap();
        switch(&core, "v310.34", || Ok(()), |_| Ok(())).unwrap();
        assert_eq!(fs::read(&core).unwrap(), b"candidate");
        assert!(!core.with_extension("previous").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
