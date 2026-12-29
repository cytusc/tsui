//! 内核只从两个固定 GitHub Release 渠道下载。面板不能指定文件路径或 URL。
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path, sync::Mutex, time::Duration};

type Result<T> = std::result::Result<T, String>;
const LIMIT: u64 = 64 << 20;
static BUSY: Mutex<()> = Mutex::new(());

pub fn busy() -> bool {
    #[cfg(target_os = "linux")]
    if Path::new(PENDING).exists() {
        return true;
    }
    BUSY.try_lock().is_err()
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
    write_binary(&next, data)
}

fn write_binary(next: &Path, data: &[u8]) -> Result<()> {
    let mut file = fs::File::create_new(next).map_err(io)?;
    let res = (|| {
        use std::io::Write;
        file.write_all(data).map_err(io)?;
        file.sync_all().map_err(io)?;
        drop(file);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(next, fs::Permissions::from_mode(0o755)).map_err(io)?;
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
    stop: impl FnMut() -> Result<()>,
    start: impl FnMut(Option<&str>) -> Result<()>,
) -> Result<()> {
    switch_transaction(core, tag, stop, start, None)
}

fn switch_transaction(
    core: &Path,
    tag: &str,
    mut stop: impl FnMut() -> Result<()>,
    mut start: impl FnMut(Option<&str>) -> Result<()>,
    mut commit: Option<&mut dyn FnMut() -> Result<()>>,
) -> Result<()> {
    let next = core.with_extension("next");
    let old = core.with_extension("previous");
    let marker = core.with_file_name("yamabiko.version");
    if old.exists() || !next.is_file() {
        return Err("内核暂存状态异常".into());
    }
    let previous_marker = if commit.is_some() {
        match fs::read(&marker) {
            Ok(bytes) => Some(bytes),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(io(err)),
        }
    } else {
        None
    };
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
            fs::rename(&tmp, &marker).map_err(io)?;
            if let Some(commit) = commit.as_mut()
                && let Err(error) = commit()
            {
                let restore = if let Some(bytes) = &previous_marker {
                    fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, &marker))
                } else {
                    fs::remove_file(&marker)
                };
                restore.map_err(|err| format!("{error}，恢复原版本标记失败：{err}"))?;
                return Err(error);
            }
            Ok(())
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
fn runtime_version(base: &str) -> Result<String> {
    #[cfg(windows)]
    if crate::tray::pilot_selected() {
        return crate::tray::pilot_legacy_version().ok_or("缺少上一个 Yamabiko 版本".into());
    }
    live(base)?["version"]
        .as_str()
        .map(str::to_owned)
        .ok_or("缺少运行版本".into())
}

pub fn snapshot(base: &str, managed: bool) -> Result<Value> {
    let version = runtime_version(base)?;
    let v = version.as_str();
    let mut local = serde_json::Map::new();
    if managed {
        let core = managed_core()?;
        #[cfg(windows)]
        let include_all = crate::tray::pilot_selected();
        #[cfg(not(windows))]
        let include_all = false;
        for source in ["official", "custom"] {
            if let Some(info) =
                installed(&core, source).filter(|s| include_all || !newer(v, &s.version))
            {
                local.insert(source.to_owned(), json!(info));
            }
        }
    }
    Ok(json!({
        "version":v, "channel":channel(v)?, "managed":managed, "busy":busy(),
        "arch":std::env::consts::ARCH, "os":std::env::consts::OS, "installed":local
    }))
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
        expected.map_or(Ok(()), |tag| wait_healthy(base, tag))
    })
}

#[cfg(windows)]
fn wait_healthy(base: &str, tag: &str) -> Result<()> {
    for _ in 0..25 {
        if live(base).is_ok_and(|v| healthy(&v, tag)) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err("版本或路径验证超时".into())
}

#[cfg(windows)]
pub(crate) fn windows_switch_from_pilot(
    core: &Path,
    base: &str,
    tag: &str,
    stop: impl FnMut() -> Result<()>,
    mut start: impl FnMut() -> Result<()>,
    mut commit: impl FnMut() -> Result<()>,
) -> Result<()> {
    switch_transaction(
        core,
        tag,
        stop,
        |expected| {
            if let Some(tag) = expected {
                start()?;
                wait_healthy(base, tag)?;
            }
            Ok(())
        },
        Some(&mut commit),
    )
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
    Confirm {
        from: &'a str,
        tag: &'a str,
        hash: &'a str,
    },
    Install(&'a str),
}

#[derive(serde::Serialize, serde::Deserialize)]
struct LocalKernel {
    version: String,
    hash: String,
}

fn managed_core() -> Result<std::path::PathBuf> {
    #[cfg(windows)]
    return crate::tray::managed_core();
    #[cfg(target_os = "linux")]
    return Ok(Path::new(CORE).to_owned());
}

fn local_dir(core: &Path, source: &str) -> std::path::PathBuf {
    core.with_file_name("kernels").join(source)
}

fn installed(core: &Path, source: &str) -> Option<LocalKernel> {
    repo(source).ok()?;
    let dir = local_dir(core, source);
    let info: LocalKernel = crate::update::read_json(&dir.join("current.json"))?;
    (channel(&info.version).ok()? == source
        && info.hash.len() == 64
        && info.hash.bytes().all(|b| b.is_ascii_hexdigit())
        && dir.join(&info.hash).is_file())
    .then_some(info)
}

// Publish the new binary before changing the pointer, so an interrupted
// download never invalidates the previously installed version.
fn save_local(core: &Path, tag: &str, data: &[u8]) -> Result<LocalKernel> {
    let source = channel(tag)?;
    let dir = local_dir(core, source);
    let old = installed(core, source);
    let info = LocalKernel {
        version: format!("v{}", tag.trim_start_matches('v')),
        hash: digest(data),
    };
    fs::create_dir_all(&dir).map_err(io)?;
    let tmp = dir.join(format!("{}.tmp", std::process::id()));
    let path = dir.join(&info.hash);
    write_binary(&tmp, data)?;
    if let Err(err) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(io(err));
    }
    crate::update::write_json_atomic(&dir.join("current.json"), &info)?;
    if let Some(old) = old.filter(|old| old.hash != info.hash) {
        let _ = fs::remove_file(dir.join(old.hash));
    }
    Ok(info)
}

fn local_data(core: &Path, source: &str, tag: &str, hash: &str) -> Result<Vec<u8>> {
    let info = installed(core, source)
        .filter(|info| info.version == tag && info.hash == hash)
        .ok_or("本地内核已变化，请刷新后重试")?;
    let data = fs::read(local_dir(core, source).join(info.hash)).map_err(io)?;
    if digest(&data) != hash {
        return Err("本地内核校验失败，请重新下载安装".into());
    }
    Ok(data)
}

fn prepare_switch(core: &Path, current: &str, tag: &str, data: &[u8]) -> Result<()> {
    let active = channel(current)?;
    if active == channel(tag)? {
        if !newer(tag, current) {
            return Err("当前渠道没有更高版本".into());
        }
    } else {
        // Import the original kernel before stopping it. Keep any newer local upgrade.
        let saved = installed(core, active);
        let reusable = saved.is_some_and(|s| {
            !newer(current, &s.version) && local_data(core, active, &s.version, &s.hash).is_ok()
        });
        if !reusable {
            save_local(core, current, &fs::read(core).map_err(io)?)?;
        }
    }
    stage(core, data)
}

#[cfg(windows)]
pub(crate) fn select_installed(source: &str, base: &str) -> Result<()> {
    let current = runtime_version(base)?;
    let core = managed_core()?;
    let target = installed(&core, source).ok_or("该渠道尚无已缓存版本，请先在 Web 面板下载安装")?;
    manage(
        source,
        base,
        Action::Confirm {
            from: &current,
            tag: &target.version,
            hash: &target.hash,
        },
    )?;
    Ok(())
}

pub fn install(source: &str, tag: &str, base: &str) -> Result<Value> {
    manage(source, base, Action::Install(tag))
}

pub fn manage(source: &str, base: &str, action: Action<'_>) -> Result<Value> {
    let _guard = BUSY.try_lock().map_err(|_| "内核操作正在进行")?;
    if crate::update::writes_blocked() {
        return Err("应用升级正在进行".into());
    }
    let core = managed_core()?;
    #[cfg(target_os = "linux")]
    if Path::new(PENDING).exists() || base != "http://127.0.0.1:19349" {
        return Err("需要已启动的受管网关".into());
    }
    let version = runtime_version(base)?;
    let current = version.as_str();
    let active = channel(current)?;
    let (tag, data) = match action {
        Action::Confirm { from, tag, hash } => {
            if current != from {
                return Err("运行版本已变化，请刷新后重试".into());
            }
            (tag, local_data(&core, source, tag, hash)?)
        }
        Action::Download | Action::Install(_) => {
            let release = latest(source)?;
            if matches!(action, Action::Install(tag) if release.tag != tag) {
                return Err("发行版本已变化，请重新检查".into());
            }
            if active == source && !newer(&release.tag, current) {
                return Err("当前渠道没有更高版本".into());
            }
            let saved = installed(&core, source);
            if saved
                .as_ref()
                .is_some_and(|s| newer(&s.version, &release.tag))
            {
                return Err("已安装的内核版本高于当前发行版".into());
            }
            let existing = saved
                .as_ref()
                .filter(|s| s.version == release.tag)
                .and_then(|s| local_data(&core, source, &s.version, &s.hash).ok());
            let (data, info) = if let (Some(data), Some(info)) = (existing, saved) {
                (data, info)
            } else {
                let data = download(&release)?;
                let info = save_local(&core, &release.tag, &data)?;
                (data, info)
            };
            if let Action::Install(tag) = action {
                (tag, data)
            } else {
                return Ok(json!({"version":info.version,"hash":info.hash,"from":current}));
            }
        }
    };
    prepare_switch(&core, current, tag, &data)?;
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
    fn sidecar_commit_failure_restores_either_resident_channel() {
        let dir = std::env::temp_dir().join(format!("tsui-pilot-rollback-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let core = dir.join("yamabiko.exe");
        let marker = dir.join("yamabiko.version");
        for (resident, target) in [("v310.34", "v310.34-perf.1"), ("v310.34-perf.1", "v310.34")] {
            fs::write(&core, resident).unwrap();
            fs::write(&marker, resident).unwrap();
            fs::write(core.with_extension("next"), target).unwrap();
            let started = std::cell::RefCell::new(Vec::new());
            let result = switch_transaction(
                &core,
                target,
                || Ok(()),
                |tag| {
                    started.borrow_mut().push(tag.map(str::to_owned));
                    Ok(())
                },
                Some(&mut || Err("test write failure".into())),
            );
            assert!(result.unwrap_err().contains("test write failure"));
            assert_eq!(fs::read_to_string(&core).unwrap(), resident);
            assert_eq!(fs::read_to_string(&marker).unwrap(), resident);
            assert_eq!(*started.borrow(), [Some(target.to_owned()), None]);
            assert!(!core.with_extension("previous").exists());
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn local_switch_survives_restart_and_round_trip() {
        let dir = std::env::temp_dir().join(format!("tsui-local-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let core = dir.join("yamabiko.exe");
        fs::write(&core, b"official").unwrap();
        let tag = "v310.34-perf.1";
        save_local(&core, tag, b"custom").unwrap();
        assert!(!core.with_extension("next").exists());
        assert_eq!(fs::read(&core).unwrap(), b"official");
        for (from, source, expected) in [
            ("310.34", "custom", "custom"),
            ("310.34-perf.1", "official", "official"),
            ("310.34", "custom", "custom"),
        ] {
            let saved = installed(&core, source).unwrap();
            let data = local_data(&core, source, &saved.version, &saved.hash).unwrap();
            prepare_switch(&core, from, &saved.version, &data).unwrap();
            switch(&core, &saved.version, || Ok(()), |_| Ok(())).unwrap();
            assert_eq!(fs::read(&core).unwrap(), expected.as_bytes());
        }
        let old = installed(&core, "official").unwrap();
        let bytes = local_data(&core, "official", &old.version, &old.hash).unwrap();
        prepare_switch(&core, tag, &old.version, &bytes).unwrap();
        let failed = switch(
            &core,
            &old.version,
            || Ok(()),
            |v| {
                if v.is_some() {
                    return Err("probe failed".into());
                }
                Ok(())
            },
        );
        assert!(failed.is_err());
        assert_eq!(fs::read(&core).unwrap(), b"custom");
        assert!(local_data(&core, "official", &old.version, &old.hash).is_ok());
        let new = save_local(&core, "v310.35", b"new").unwrap();
        assert!(local_data(&core, "official", &old.version, &old.hash).is_err());
        assert!(local_data(&core, "custom", &new.version, &new.hash).is_err());
        fs::write(local_dir(&core, "official").join(&new.hash), b"bad").unwrap();
        assert!(local_data(&core, "official", &new.version, &new.hash).is_err());
        assert!(installed(&core, "../custom").is_none());
        fs::remove_dir_all(dir).unwrap();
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
