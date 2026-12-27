//! 更新执行器：在待替换目录之外运行，完成文件切换、重启验证与回滚。

use super::{
    InstallContext, InstallPlan, Layout, PHASE_FAILED, Platform, TaskRecord, load_task_file,
    now_secs, read_json, save_task_file, state_dir, write_json_atomic,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_SINGLE_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_FILES: usize = 20000;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(super) struct SwapOp {
    pub target: String,
    pub backup: String,
    pub staged: String,
    pub kind: String,
    #[serde(default)]
    pub moved_old: bool,
    #[serde(default)]
    pub placed_new: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(super) struct SwapRecord {
    pub task_id: String,
    pub from: String,
    pub to: String,
    pub platform: String,
    pub install_root: String,
    pub web_dir: String,
    pub staging: String,
    pub backup_dir: String,
    pub state_dir: String,
    pub pid: u32,
    pub port: u16,
    pub base: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub elevated: bool,
    pub tray: bool,
    pub kernel_online: bool,
    #[serde(default)]
    pub verify_kernel: bool,
    /// prepared → swapping → verifying → done / failed
    pub phase: String,
    #[serde(default)]
    pub ops: Vec<SwapOp>,
    pub rollback: Option<String>,
    pub error: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

fn record_path() -> PathBuf {
    state_dir().join("record.json")
}

fn error_log_path() -> PathBuf {
    state_dir().join("update-error.log")
}

fn write_record(record: &SwapRecord) -> Result<(), String> {
    write_json_atomic(&record_path(), record)
}

fn read_record(path: &Path) -> Result<SwapRecord, String> {
    read_json(path).ok_or_else(|| format!("无法读取更新恢复记录 {}", path.display()))
}

fn append_error_log(message: &str) {
    use std::io::Write as _;
    let path = error_log_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[{}] {message}", now_secs());
    }
}

pub(super) fn log_error(message: &str) {
    append_error_log(message);
}

fn write_task_result(
    record: &SwapRecord,
    phase: &str,
    stage: Option<&str>,
    error: Option<&str>,
    rollback: Option<&str>,
) {
    let mut task = load_task_file().unwrap_or_default();
    task.id = record.task_id.clone();
    task.from = record.from.clone();
    task.to = record.to.clone();
    task.phase = phase.to_owned();
    task.stage = stage.map(str::to_owned);
    task.error = error.map(str::to_owned);
    task.rollback = rollback.map(str::to_owned);
    task.updated_at = now_secs();
    save_task_file(&task);
}

#[cfg(windows)]
fn write_resume(kernel_online: bool, target: &str) {
    let payload = serde_json::json!({
        "kernel_online": kernel_online,
        "target": target,
        "created_at": now_secs(),
    });
    let _ = write_json_atomic(&state_dir().join("resume.json"), &payload);
}

fn should_retry_rename(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        err.kind() == std::io::ErrorKind::PermissionDenied
            || matches!(err.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        let _ = err;
        false
    }
}

fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for attempt in 0..10 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let retry = should_retry_rename(&err);
                last = Some(err);
                if !retry || attempt == 9 {
                    break;
                }
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("重命名失败")))
}

fn apply_swap(record: &mut SwapRecord, path: &Path) -> Result<(), String> {
    for index in 0..record.ops.len() {
        let op = record.ops[index].clone();
        let target = PathBuf::from(&op.target);
        let backup = PathBuf::from(&op.backup);
        let staged = PathBuf::from(&op.staged);
        if !staged.exists() {
            return Err(format!("暂存区缺少待安装内容：{}", staged.display()));
        }
        if let Some(parent) = backup.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("无法创建备份目录 {}：{err}", parent.display()))?;
        }
        if target.exists() {
            rename_with_retry(&target, &backup).map_err(|err| {
                format!(
                    "无法备份 {}：{err}。请关闭占用该文件的程序后重试",
                    target.display()
                )
            })?;
            record.ops[index].moved_old = true;
            record.updated_at = now_secs();
            write_json_atomic(path, &*record)?;
        }
        rename_with_retry(&staged, &target).map_err(|err| {
            format!(
                "无法替换 {}：{err}。请关闭占用该文件的程序后重试",
                target.display()
            )
        })?;
        record.ops[index].placed_new = true;
        record.updated_at = now_secs();
        write_json_atomic(path, &*record)?;
    }
    Ok(())
}

fn rollback_ops(record: &mut SwapRecord, path: &Path) -> String {
    let mut errors = Vec::new();
    for index in (0..record.ops.len()).rev() {
        let op = record.ops[index].clone();
        // The executor may die between the backup rename and saving moved_old.
        if !op.moved_old
            && !op.placed_new
            && (Path::new(&op.target).exists() || !Path::new(&op.backup).exists())
        {
            continue;
        }
        let target = Path::new(&op.target);
        let backup = Path::new(&op.backup);
        if backup.exists() {
            if target.exists() {
                let removal = if op.kind == "dir" {
                    fs::remove_dir_all(target)
                } else {
                    fs::remove_file(target)
                };
                if let Err(err) = removal {
                    errors.push(format!("无法移除 {}：{err}", target.display()));
                    continue;
                }
            }
            if let Err(err) = fs::rename(backup, target) {
                errors.push(format!("无法恢复 {}：{err}", target.display()));
                continue;
            }
            record.ops[index].moved_old = false;
            record.ops[index].placed_new = false;
            record.updated_at = now_secs();
            let _ = write_json_atomic(path, &*record);
        } else if op.moved_old {
            // 备份已被 rename 回目标路径：记录可能没来得及落盘，只要目标存在就按已恢复处理，
            // 这样恢复入口重复执行也不会把已回滚的事务误报成失败。
            if target.exists() {
                record.ops[index].moved_old = false;
                record.ops[index].placed_new = false;
                record.updated_at = now_secs();
                let _ = write_json_atomic(path, &*record);
            } else {
                errors.push(format!("缺少备份：{}", backup.display()));
            }
        } else if op.placed_new {
            // 原先不存在的目标文件/目录：回滚时移除新放置的内容。
            if target.exists() {
                let removal = if op.kind == "dir" {
                    fs::remove_dir_all(target)
                } else {
                    fs::remove_file(target)
                };
                if let Err(err) = removal {
                    errors.push(format!("无法移除 {}：{err}", target.display()));
                    continue;
                }
            }
            record.ops[index].placed_new = false;
            record.updated_at = now_secs();
            let _ = write_json_atomic(path, &*record);
        }
    }
    if errors.is_empty() {
        "ok".into()
    } else {
        errors.join("；")
    }
}

fn cleanup_after_success(record: &SwapRecord) {
    let staging = Path::new(&record.staging);
    let _ = fs::remove_dir_all(staging);
    let backup_root = Path::new(&record.backup_dir)
        .parent()
        .map(Path::to_path_buf);
    if let Some(root) = backup_root
        && let Ok(entries) = fs::read_dir(&root)
    {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy() != record.task_id {
                let path = entry.path();
                if path.is_dir() {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
    if let Some(base) = staging.parent()
        && let Ok(mut entries) = fs::read_dir(base)
        && entries.next().is_none()
    {
        let _ = fs::remove_dir(base);
    }
}

fn health_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(300))
        .timeout(Duration::from_millis(900))
        .build()
}

fn kernel_reachable(agent: &ureq::Agent, base: &str) -> bool {
    let base = base.trim_end_matches('/');
    agent
        .get(&format!("{base}/config/fields"))
        .call()
        .is_ok_and(|response| response.status() == 200)
}

fn panel_reports(agent: &ureq::Agent, port: u16, version: &str) -> bool {
    let Ok(response) = agent
        .get(&format!("http://127.0.0.1:{port}/api/update"))
        .call()
    else {
        return false;
    };
    if response.status() != 200 {
        return false;
    }
    let mut body = String::new();
    response
        .into_reader()
        .take(256 * 1024)
        .read_to_string(&mut body)
        .is_ok()
        && serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .is_some_and(|value| value["current"].as_str() == Some(version))
}

fn verify_home(agent: &ureq::Agent, port: u16) -> Result<(), String> {
    let response = agent
        .get(&format!("http://127.0.0.1:{port}/"))
        .call()
        .map_err(|err| format!("首页不可访问：{err}"))?;
    if response.status() != 200 {
        return Err(format!("首页返回 HTTP {}", response.status()));
    }
    let mut html = String::new();
    response
        .into_reader()
        .take(512 * 1024)
        .read_to_string(&mut html)
        .map_err(|err| format!("首页读取失败：{err}"))?;
    let lower = html.to_ascii_lowercase();
    if !lower.contains("<html") && !lower.contains("<!doctype") {
        return Err("首页内容不是有效页面".into());
    }
    for reference in super::html_references(&html) {
        let path = reference.split(['?', '#']).next().unwrap_or("").trim();
        if !(path.ends_with(".js") || path.ends_with(".css")) {
            continue;
        }
        if path.starts_with("http://") || path.starts_with("https://") || path.starts_with("//") {
            continue;
        }
        let url = format!("http://127.0.0.1:{port}/{}", path.trim_start_matches('/'));
        let response = agent
            .get(&url)
            .call()
            .map_err(|err| format!("关键资源不可访问：{err}"))?;
        if response.status() != 200 {
            return Err(format!("关键资源返回 HTTP {}", response.status()));
        }
        break;
    }
    Ok(())
}

fn verify_panel(record: &SwapRecord, expected: &str, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let agent = health_agent();
    let mut last = String::from("面板尚未响应");
    while Instant::now() < deadline {
        if panel_reports(&agent, record.port, expected) {
            match verify_home(&agent, record.port) {
                Ok(()) => {
                    if !record.verify_kernel || kernel_reachable(&agent, &record.base) {
                        return Ok(());
                    }
                    last = "受管内核尚未恢复".into();
                }
                Err(err) => last = err,
            }
        } else {
            last = "后台 API 未报告目标版本".into();
        }
        thread::sleep(Duration::from_millis(500));
    }
    Err(format!(
        "新版未在 {} 秒内完成验证：{last}",
        timeout.as_secs()
    ))
}

fn command_path(path: &Path) -> String {
    path.display().to_string()
}

fn swap_record_base(
    task: &TaskRecord,
    layout: &Layout,
    ctx: &InstallContext,
    staging: &Path,
    staging_base: &Path,
    plan: &InstallPlan,
    platform: &str,
) -> SwapRecord {
    let backup_dir = staging_base.join("backup").join(&task.id);
    SwapRecord {
        task_id: task.id.clone(),
        from: task.from.clone(),
        to: plan.version.clone(),
        platform: platform.into(),
        install_root: layout.install_root.display().to_string(),
        web_dir: layout.web_dir.display().to_string(),
        staging: staging.display().to_string(),
        backup_dir: backup_dir.display().to_string(),
        state_dir: state_dir().display().to_string(),
        pid: std::process::id(),
        port: ctx.port,
        base: ctx.base.clone(),
        args: std::env::args().skip(1).collect(),
        cwd: std::env::current_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        elevated: false,
        tray: ctx.tray,
        kernel_online: false,
        verify_kernel: false,
        phase: "prepared".into(),
        ops: Vec::new(),
        rollback: None,
        error: None,
        created_at: now_secs(),
        updated_at: now_secs(),
    }
}

fn clean_relative(relative: &str) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    let mut any = false;
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(part) => {
                clean.push(part);
                any = true;
            }
            _ => return None,
        }
    }
    any.then_some(clean)
}

pub(super) fn extract_package(
    platform: Platform,
    archive: &Path,
    out: &Path,
    version: &str,
) -> Result<(), String> {
    let _ = version;
    fs::create_dir_all(out).map_err(|err| format!("无法创建解包目录 {}：{err}", out.display()))?;
    match platform {
        #[cfg(windows)]
        Platform::WindowsX64 => extract_windows(archive, out),
        #[cfg(target_os = "linux")]
        Platform::LinuxArm64 => extract_linux(archive, out),
        _ => Err("当前平台不支持在线安装".into()),
    }
}

pub(super) fn validate_binary(platform: Platform, path: &Path) -> Result<(), String> {
    let mut file =
        fs::File::open(path).map_err(|err| format!("无法读取程序 {}：{err}", path.display()))?;
    let mut header = vec![0u8; 4096];
    let read = file
        .read(&mut header)
        .map_err(|err| format!("无法读取程序 {}：{err}", path.display()))?;
    header.truncate(read);
    match platform {
        #[cfg(windows)]
        Platform::WindowsX64 => validate_pe(&header),
        #[cfg(target_os = "linux")]
        Platform::LinuxArm64 => validate_elf(&header),
        _ => Err("当前平台不支持在线安装".into()),
    }
}

#[cfg(windows)]
fn validate_pe(header: &[u8]) -> Result<(), String> {
    if !header.starts_with(b"MZ") {
        return Err("入口程序不是有效的 Windows 可执行文件".into());
    }
    let offset = header
        .get(60..64)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or("入口程序 PE 头不完整")? as usize;
    let signature = header
        .get(offset..offset + 6)
        .ok_or("入口程序 PE 头不完整")?;
    if &signature[..4] != b"PE\0\0" || signature[4..6] != [0x64, 0x86] {
        return Err("入口程序不是 Windows x64 可执行文件".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn validate_elf(header: &[u8]) -> Result<(), String> {
    if header.len() < 20 || &header[..4] != b"\x7fELF" {
        return Err("入口程序不是有效的 ELF 可执行文件".into());
    }
    if header[4] != 2 || header[5] != 1 || header[18..20] != [0xb7, 0x00] {
        return Err("入口程序不是 Linux ARM64 可执行文件".into());
    }
    Ok(())
}

#[cfg(windows)]
fn extract_windows(archive: &Path, out: &Path) -> Result<(), String> {
    use std::collections::HashSet;
    use zip::ZipArchive;
    let file = fs::File::open(archive).map_err(|err| format!("无法打开安装包：{err}"))?;
    let mut zip = ZipArchive::new(file).map_err(|err| format!("无法解析安装包：{err}"))?;
    let mut seen = HashSet::new();
    let mut count = 0usize;
    let mut total = 0u64;
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|err| format!("无法读取安装包条目：{err}"))?;
        count += 1;
        if count > MAX_FILES {
            return Err("安装包文件数量异常".into());
        }
        if entry.is_dir() {
            continue;
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err("安装包包含不允许的符号链接".into());
        }
        let name = entry
            .name()
            .map_err(|err| format!("安装包文件名无效：{err}"))?
            .replace('\\', "/");
        let mut parts = name.split('/');
        let Some(_top) = parts.next() else {
            continue;
        };
        let relative = parts.collect::<Vec<_>>().join("/");
        let selected = match relative.as_str() {
            "tsubasa-tui.exe" | "tsubasa-cli.exe" => relative.clone(),
            _ if relative.starts_with("web/") => relative.clone(),
            _ => continue,
        };
        let Some(clean) = clean_relative(&selected) else {
            return Err(format!("安装包包含无效路径：{name}"));
        };
        if !seen.insert(selected.clone()) {
            return Err(format!("安装包包含重复文件：{selected}"));
        }
        let size = entry.size();
        if size > MAX_SINGLE_FILE_BYTES {
            return Err(format!("安装包中的文件过大：{selected}"));
        }
        total = total.saturating_add(size);
        if total > MAX_UNPACKED_BYTES {
            return Err("安装包展开后体积超过限制".into());
        }
        let target = out.join(clean);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("无法创建目录 {}：{err}", parent.display()))?;
        }
        let mut output = fs::File::create(&target)
            .map_err(|err| format!("无法解包 {}：{err}", target.display()))?;
        let copied = std::io::copy(
            &mut entry.by_ref().take(size.saturating_add(1)),
            &mut output,
        )
        .map_err(|err| format!("无法解包 {}：{err}", target.display()))?;
        if copied != size {
            return Err(format!("安装包条目大小异常：{selected}"));
        }
    }
    for required in ["tsubasa-tui.exe", "tsubasa-cli.exe", "web/index.html"] {
        if !out.join(required).is_file() {
            return Err(format!("安装包缺少必要文件：{required}"));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn extract_linux(archive: &Path, out: &Path) -> Result<(), String> {
    use flate2::read::GzDecoder;
    use std::collections::HashSet;
    use std::os::unix::fs::PermissionsExt;
    use tar::Archive;
    let file = fs::File::open(archive).map_err(|err| format!("无法打开安装包：{err}"))?;
    let decoder = GzDecoder::new(file);
    let mut tar = Archive::new(decoder);
    let entries = tar
        .entries()
        .map_err(|err| format!("无法解析安装包：{err}"))?;
    let mut seen = HashSet::new();
    let mut count = 0usize;
    let mut total = 0u64;
    for entry in entries {
        let mut entry = entry.map_err(|err| format!("无法读取安装包条目：{err}"))?;
        count += 1;
        if count > MAX_FILES {
            return Err("安装包文件数量异常".into());
        }
        let entry_type = entry.header().entry_type();
        if !entry_type.is_file() {
            continue;
        }
        let path = entry
            .path()
            .map_err(|err| format!("安装包路径无效：{err}"))?
            .to_string_lossy()
            .replace('\\', "/");
        let mut parts = path.split('/');
        let Some(_top) = parts.next() else {
            continue;
        };
        let relative = parts.collect::<Vec<_>>().join("/");
        let normalized = match relative.as_str() {
            "tsu-linux-arm64" => "tsubasa-tui".to_owned(),
            "tsu-dns" => "tsu-dns".to_owned(),
            _ if relative.starts_with("web/") => relative.clone(),
            _ => continue,
        };
        let Some(clean) = clean_relative(&normalized) else {
            return Err(format!("安装包包含无效路径：{path}"));
        };
        if !seen.insert(normalized.clone()) {
            return Err(format!("安装包包含重复文件：{normalized}"));
        }
        let size = entry.size();
        if size > MAX_SINGLE_FILE_BYTES {
            return Err(format!("安装包中的文件过大：{normalized}"));
        }
        total = total.saturating_add(size);
        if total > MAX_UNPACKED_BYTES {
            return Err("安装包展开后体积超过限制".into());
        }
        let executable = matches!(normalized.as_str(), "tsubasa-tui" | "tsu-dns")
            || entry.header().mode().unwrap_or(0o644) & 0o111 != 0;
        let mode = if executable { 0o755 } else { 0o644 };
        let target = out.join(clean);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("无法创建目录 {}：{err}", parent.display()))?;
        }
        let mut output = fs::File::create(&target)
            .map_err(|err| format!("无法解包 {}：{err}", target.display()))?;
        std::io::copy(&mut entry, &mut output)
            .map_err(|err| format!("无法解包 {}：{err}", target.display()))?;
        fs::set_permissions(&target, fs::Permissions::from_mode(mode))
            .map_err(|err| format!("无法设置权限 {}：{err}", target.display()))?;
    }
    for required in ["tsubasa-tui", "web/index.html"] {
        if !out.join(required).is_file() {
            return Err(format!("安装包缺少必要文件：{required}"));
        }
    }
    Ok(())
}

pub(super) fn handoff(
    task: &TaskRecord,
    plan: &InstallPlan,
    layout: &Layout,
    staging: &Path,
    staging_base: &Path,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::handoff(task, plan, layout, staging, staging_base)
    }
    #[cfg(target_os = "linux")]
    {
        linux::handoff(task, plan, layout, staging, staging_base)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (task, plan, layout, staging, staging_base);
        Err("当前平台不支持在线安装".into())
    }
}

pub(super) fn startup_recover(ctx: &InstallContext) {
    #[cfg(windows)]
    {
        win::finish_interrupted_handoff(ctx);
    }
    #[cfg(target_os = "linux")]
    {
        let _ = ctx;
        linux::startup_recover();
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = ctx;
    }
}

pub(super) fn executor_entry(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::run_executor(path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::run_executor(path)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = path;
        Err("当前平台不支持在线安装".into())
    }
}

pub(super) fn recover_entry(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::recover_entry(path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::recover_entry(path)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = path;
        Err("当前平台不支持在线安装".into())
    }
}

#[cfg(windows)]
pub(super) fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

#[cfg(target_os = "linux")]
pub(super) fn free_space(path: &Path) -> Option<u64> {
    use std::ffi::{CString, c_char, c_int};
    use std::os::unix::ffi::OsStrExt;
    #[repr(C)]
    struct StatVfs {
        f_bsize: u64,
        f_frsize: u64,
        f_blocks: u64,
        f_bfree: u64,
        f_bavail: u64,
        _rest: [u64; 24],
    }
    unsafe extern "C" {
        fn statvfs(path: *const c_char, buf: *mut StatVfs) -> c_int;
    }
    let cpath = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut buf = StatVfs {
        f_bsize: 0,
        f_frsize: 0,
        f_blocks: 0,
        f_bfree: 0,
        f_bavail: 0,
        _rest: [0; 24],
    };
    let code = unsafe { statvfs(cpath.as_ptr(), &mut buf) };
    if code != 0 {
        return None;
    }
    let block = if buf.f_frsize > 0 {
        buf.f_frsize
    } else {
        buf.f_bsize
    };
    Some(buf.f_bavail.saturating_mul(block))
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(super) fn free_space(_path: &Path) -> Option<u64> {
    None
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::{
        os::windows::{
            io::{AsRawHandle, OwnedHandle},
            process::CommandExt,
        },
        process::{Child, Command},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::{
            Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegCreateKeyExW,
                RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
            },
            Threading::{OpenProcess, PROCESS_SYNCHRONIZE, TerminateProcess, WaitForSingleObject},
        },
    };

    const RUN_ONCE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
    const RUN_ONCE_VALUE: &str = "TSUIUpdateRecovery";
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn set_run_once(command: &str) -> Result<(), String> {
        if std::env::var_os("TSU_UPDATE_STATE").is_some() {
            return Ok(());
        }
        let key = wide(RUN_ONCE_KEY);
        let mut hkey: HKEY = std::ptr::null_mut();
        let result = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if result != 0 {
            return Err(format!("无法写入恢复启动项（错误 {result}）"));
        }
        let name = wide(RUN_ONCE_VALUE);
        let data = wide(command);
        let result = unsafe {
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast::<u8>(),
                (data.len() * 2) as u32,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }
        if result != 0 {
            Err(format!("无法写入恢复启动项（错误 {result}）"))
        } else {
            Ok(())
        }
    }

    fn clear_run_once() {
        if std::env::var_os("TSU_UPDATE_STATE").is_some() {
            return;
        }
        let key = wide(RUN_ONCE_KEY);
        let mut hkey: HKEY = std::ptr::null_mut();
        let result =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) };
        if result != 0 {
            return;
        }
        let name = wide(RUN_ONCE_VALUE);
        unsafe {
            RegDeleteValueW(hkey, name.as_ptr());
            RegCloseKey(hkey);
        }
    }

    fn spawn_detached(exe: &Path, args: &[String], cwd: &str) -> Result<Child, String> {
        let mut command = Command::new(exe);
        command.args(args);
        if !cwd.is_empty() {
            command.current_dir(cwd);
        }
        // Console detachment alone does not escape a kill-on-close job.
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
        match command
            .creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB)
            .spawn()
        {
            Ok(child) => return Ok(child),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                append_error_log("宿主不允许脱离作业，沿用原进程组启动方式");
            }
            Err(err) => return Err(format!("无法启动 {}：{err}", exe.display())),
        }
        command.creation_flags(flags);
        command
            .spawn()
            .map_err(|err| format!("无法启动 {}：{err}", exe.display()))
    }

    enum StartedPanel {
        Child(Child),
        Elevated(OwnedHandle),
    }

    impl StartedPanel {
        fn kill(&mut self) {
            match self {
                Self::Child(child) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                Self::Elevated(handle) => unsafe {
                    TerminateProcess(handle.as_raw_handle() as _, 1);
                },
            }
        }
    }

    fn spawn_panel(record: &SwapRecord) -> Result<StartedPanel, String> {
        let exe = Path::new(&record.install_root).join("tsubasa-tui.exe");
        if record.elevated {
            let args = record
                .args
                .iter()
                .map(|arg| crate::tray::command_arg(arg))
                .collect::<Vec<_>>()
                .join(" ");
            let handle = crate::tray::spawn_elevated(&exe, &args)?;
            Ok(StartedPanel::Elevated(handle))
        } else {
            let child = spawn_detached(&exe, &record.args, &record.cwd)?;
            Ok(StartedPanel::Child(child))
        }
    }

    fn wait_pid_exit(pid: u32, timeout: Duration) -> bool {
        if pid == 0 || pid == std::process::id() {
            return true;
        }
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            return true;
        }
        let wait = timeout.as_millis().min(60_000) as u32;
        let result = unsafe { WaitForSingleObject(handle, wait) };
        unsafe {
            CloseHandle(handle);
        }
        result == WAIT_OBJECT_0
    }

    pub(super) fn handoff(
        task: &TaskRecord,
        plan: &InstallPlan,
        layout: &Layout,
        staging: &Path,
        staging_base: &Path,
    ) -> Result<(), String> {
        let Some(ctx) = super::super::context() else {
            return Err("缺少面板运行上下文".into());
        };
        let unpacked = staging.join("unpacked");
        let mut record = swap_record_base(
            task,
            layout,
            &ctx,
            staging,
            staging_base,
            plan,
            "windows-x64",
        );
        record.elevated = crate::tray::is_elevated();
        let backup_dir = PathBuf::from(&record.backup_dir);
        record.ops = vec![
            SwapOp {
                target: command_path(&layout.install_root.join("tsubasa-tui.exe")),
                backup: command_path(&backup_dir.join("tsubasa-tui.exe")),
                staged: command_path(&unpacked.join("tsubasa-tui.exe")),
                kind: "file".into(),
                ..SwapOp::default()
            },
            SwapOp {
                target: command_path(&layout.install_root.join("tsubasa-cli.exe")),
                backup: command_path(&backup_dir.join("tsubasa-cli.exe")),
                staged: command_path(&unpacked.join("tsubasa-cli.exe")),
                kind: "file".into(),
                ..SwapOp::default()
            },
            SwapOp {
                target: command_path(&layout.web_dir),
                backup: command_path(&backup_dir.join("web")),
                staged: command_path(&unpacked.join("web")),
                kind: "dir".into(),
                ..SwapOp::default()
            },
        ];
        for op in &record.ops {
            if !Path::new(&op.staged).exists() {
                return Err(format!("暂存区缺少待安装内容：{}", op.staged));
            }
        }
        record.kernel_online = kernel_reachable(&health_agent(), &record.base);
        record.verify_kernel = record.kernel_online;
        let state = state_dir();
        fs::create_dir_all(&state)
            .map_err(|err| format!("无法创建更新状态目录 {}：{err}", state.display()))?;
        let path = record_path();
        write_record(&record)?;
        let exec_dir = state.join("executor");
        fs::create_dir_all(&exec_dir)
            .map_err(|err| format!("无法创建执行器目录 {}：{err}", exec_dir.display()))?;
        let exec_exe = exec_dir.join("tsubasa-tui.exe");
        let _ = fs::remove_file(&exec_exe);
        fs::copy(unpacked.join("tsubasa-tui.exe"), &exec_exe)
            .map_err(|err| format!("无法准备更新执行器：{err}"))?;
        let command = format!(
            "{} update-recover {}",
            crate::tray::command_arg(&command_path(&exec_exe)),
            crate::tray::command_arg(&command_path(&path))
        );
        if let Err(err) = set_run_once(&command) {
            clear_run_once();
            return Err(err);
        }
        let child = spawn_detached(
            &exec_exe,
            &["update-executor".to_owned(), command_path(&path)],
            &command_path(&state),
        );
        let mut child = match child {
            Ok(child) => child,
            Err(err) => {
                clear_run_once();
                return Err(format!("无法启动更新执行器：{err}"));
            }
        };
        let ready = staging.join("executor.ready");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut ready_ok = false;
        while Instant::now() < deadline {
            if ready.is_file() {
                ready_ok = true;
                break;
            }
            if let Ok(Some(status)) = child.try_wait() {
                clear_run_once();
                return Err(format!("更新执行器提前退出（{status}）"));
            }
            thread::sleep(Duration::from_millis(100));
        }
        if !ready_ok {
            let _ = child.kill();
            let _ = child.wait();
            clear_run_once();
            return Err("更新执行器未能就绪，未开始替换".into());
        }
        match crate::tray::prepare_update_exit() {
            Ok(online) => record.kernel_online = online || record.kernel_online,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                clear_run_once();
                return Err(err);
            }
        }
        record.verify_kernel = record.kernel_online;
        record.updated_at = now_secs();
        let _ = write_record(&record);
        write_resume(record.kernel_online, &record.to);
        std::process::exit(0);
    }

    fn finish_success(record: &mut SwapRecord, path: &Path) {
        record.phase = "done".into();
        record.error = None;
        record.rollback = None;
        record.updated_at = now_secs();
        let _ = write_json_atomic(path, &*record);
        write_task_result(record, "done", None, None, None);
        clear_run_once();
        cleanup_after_success(record);
        append_error_log(&format!("{}→{} 升级成功", record.from, record.to));
    }

    fn finalize_failure(
        record: &mut SwapRecord,
        path: &Path,
        reason: String,
        mut started: Option<StartedPanel>,
    ) {
        if let Some(panel) = started.as_mut() {
            panel.kill();
        }
        let rollback = if record.ops.iter().any(|op| op.moved_old || op.placed_new) {
            rollback_ops(record, path)
        } else {
            "ok".into()
        };
        record.rollback = Some(rollback.clone());
        record.error = Some(reason.clone());
        record.phase = "failed".into();
        record.updated_at = now_secs();
        let _ = write_json_atomic(path, &*record);
        write_task_result(
            record,
            "failed",
            Some("安装"),
            Some(&reason),
            Some(&rollback),
        );
        append_error_log(&format!(
            "{}→{} 失败：{reason}；回滚：{rollback}",
            record.from, record.to
        ));
        if rollback == "ok" {
            write_resume(record.kernel_online, &record.from);
            match spawn_panel(record) {
                Ok(mut panel) => {
                    if verify_panel(record, &record.from, Duration::from_secs(30)).is_err() {
                        panel.kill();
                        append_error_log("回滚后旧版面板健康检查失败");
                    }
                }
                Err(err) => append_error_log(&format!("回滚后启动旧版失败：{err}")),
            }
            clear_run_once();
        }
    }

    // A manual launch after both processes disappeared must not leave writes blocked.
    // Only reconcile an untouched installation. Never swap files under a running panel.
    pub(super) fn finish_interrupted_handoff(ctx: &InstallContext) {
        let Some(task) = load_task_file() else { return };
        if task.phase != super::super::PHASE_INSTALLING {
            return;
        }
        let Ok(_lock) = recovery_lock() else { return };
        let Ok(mut record) = read_record(&record_path()) else {
            return;
        };
        if record.task_id != task.id
            || record.phase != "prepared"
            || record.from != super::super::current_version()
            || record.port != ctx.port
            || fs::canonicalize(&record.web_dir).ok().as_ref() != Some(&ctx.web_root)
            || record.ops.iter().any(|op| op.moved_old || op.placed_new)
            || !wait_pid_exit(record.pid, Duration::ZERO)
        {
            return;
        }
        let reason = "更新在替换前中断，当前仍运行原版本";
        record.phase = PHASE_FAILED.into();
        record.rollback = Some("ok".into());
        record.error = Some(reason.into());
        record.updated_at = now_secs();
        if let Err(error) = write_record(&record) {
            append_error_log(&error);
            return;
        }
        if let Some(task) = super::super::update_task_record(&task.id, |t| {
            t.phase = PHASE_FAILED.into();
            t.error = record.error.clone();
            t.rollback = record.rollback.clone();
            t.stage = Some("准备切换".into());
        }) {
            save_task_file(&task);
        }
        clear_run_once();
        append_error_log(reason);
    }

    fn recovery_lock() -> Result<fs::File, String> {
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(state_dir().join("recovery.lock"))
            .map_err(|e| format!("无法打开更新恢复锁：{e}"))?;
        lock.try_lock()
            .map_err(|e| format!("无法取得更新恢复锁：{e}"))?;
        Ok(lock)
    }

    // The watcher holds a real process handle, so PID reuse cannot signal a false exit.
    fn watch(path: &Path, pid: u32) -> Result<(), String> {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let _lock = recovery_lock()?;
        let initial = read_record(path)?;
        if initial.phase != "prepared" || pid == 0 {
            return Err("更新任务已失效".into());
        }
        let raw = unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            )
        };
        if raw.is_null() {
            return Err(format!(
                "无法监护执行器：{}",
                std::io::Error::last_os_error()
            ));
        }
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let handle = process.as_raw_handle();
        append_error_log(&format!(
            "任务 {} 监护已启动，执行器 PID {pid}",
            initial.task_id
        ));
        fs::write(
            Path::new(&initial.staging).join("executor.ready"),
            pid.to_string(),
        )
        .map_err(|e| format!("无法通知旧面板：{e}"))?;
        if unsafe { WaitForSingleObject(handle, u32::MAX) } != WAIT_OBJECT_0 {
            return Err("等待更新执行器失败".into());
        }
        let mut code = 0;
        unsafe { GetExitCodeProcess(handle, &mut code) };
        let mut record = read_record(path)?;
        if record.task_id != initial.task_id || matches!(record.phase.as_str(), "done" | "failed") {
            return Ok(());
        }
        append_error_log(&format!(
            "任务 {} 执行器在 {} 阶段退出，退出码 {code}",
            record.task_id, record.phase
        ));
        // The old panel can cancel the handoff and terminate the executor deliberately.
        if !wait_pid_exit(record.pid, Duration::from_secs(40)) {
            return Ok(());
        }
        record = read_record(path)?;
        if record.task_id != initial.task_id
            || load_task_file()
                .is_some_and(|t| t.id != record.task_id || !super::super::task_active(&t.phase))
        {
            return Ok(());
        }
        if matches!(record.phase.as_str(), "prepared" | "swapping" | "verifying") {
            // The new panel can still be starting when its executor exits.
            recover(path, Duration::from_secs(30))?;
        }
        Ok(())
    }

    pub(super) fn run_executor(path: &Path) -> Result<(), String> {
        let mut record = read_record(path)?;
        if let Some(arg) = std::env::args().nth(3) {
            let pid = arg
                .strip_prefix("--watch=")
                .and_then(|s| s.parse().ok())
                .ok_or("无效的执行器 PID")?;
            return watch(path, pid);
        }
        if record.phase != "prepared" {
            return Err("仅可执行准备就绪的更新任务".into());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let pid = std::process::id().to_string();
        let mut watcher = spawn_detached(
            &exe,
            &[
                "update-executor".into(),
                command_path(path),
                format!("--watch={pid}"),
            ],
            &record.state_dir,
        )?;
        let ready = Path::new(&record.staging).join("executor.ready");
        let deadline = Instant::now() + Duration::from_secs(10);
        while fs::read_to_string(&ready).ok().as_ref() != Some(&pid) {
            if watcher.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Err("更新监护进程提前退出".into());
            }
            if Instant::now() >= deadline {
                let _ = watcher.kill();
                let _ = watcher.wait();
                return Err("更新监护进程未就绪".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
        if !wait_pid_exit(record.pid, Duration::from_secs(40)) {
            // 旧面板未退出，未开始替换：保留原进程继续运行，不能重复拉起托盘。
            let reason = "旧版 TSUI 未在预期时间内退出，未开始替换".to_owned();
            record.phase = "failed".into();
            record.rollback = Some("ok".into());
            record.error = Some(reason.clone());
            record.updated_at = now_secs();
            let _ = write_json_atomic(path, &record);
            write_task_result(&record, "failed", Some("安装"), Some(&reason), Some("ok"));
            append_error_log(&format!("{}→{} 失败：{reason}", record.from, record.to));
            clear_run_once();
            return Ok(());
        }
        let latest = read_record(path)?;
        if latest.task_id != record.task_id || latest.phase != "prepared" {
            return Err("更新交接记录已变化".into());
        }
        record = latest;
        append_error_log(&format!("任务 {} 旧面板已退出，开始替换", record.task_id));
        record.phase = "swapping".into();
        record.updated_at = now_secs();
        write_record(&record)?;
        if let Err(err) = apply_swap(&mut record, path) {
            finalize_failure(&mut record, path, err, None);
            return Ok(());
        }
        record.phase = "verifying".into();
        record.updated_at = now_secs();
        write_record(&record)?;
        append_error_log(&format!("任务 {} 替换完成，开始重启验证", record.task_id));
        write_task_result(
            &record,
            "restarting",
            Some("正在重启并验证新版"),
            None,
            None,
        );
        write_resume(record.kernel_online, &record.to);
        let started = match spawn_panel(&record) {
            Ok(panel) => panel,
            Err(err) => {
                finalize_failure(&mut record, path, err, None);
                return Ok(());
            }
        };
        match verify_panel(&record, &record.to, Duration::from_secs(60)) {
            Ok(()) => finish_success(&mut record, path),
            Err(err) => finalize_failure(&mut record, path, err, Some(started)),
        }
        Ok(())
    }

    pub(super) fn recover_entry(path: &Path) -> Result<(), String> {
        let _lock = recovery_lock()?;
        recover(path, Duration::from_secs(5))
    }

    fn recover(path: &Path, startup_grace: Duration) -> Result<(), String> {
        let mut record = match read_record(path) {
            Ok(record) => record,
            Err(err) => {
                clear_run_once();
                return Err(err);
            }
        };
        if record.phase == "done" {
            clear_run_once();
            return Ok(());
        }
        if !wait_pid_exit(record.pid, Duration::from_secs(15)) {
            return Err("原面板仍在运行，暂不回滚".into());
        }
        // A running executable cannot be rolled back in place. Rolling back just
        // the web directory would leave the new process serving the old UI.
        if record.phase == "verifying" {
            if verify_panel(&record, &record.to, startup_grace).is_ok() {
                finish_success(&mut record, path);
                return Ok(());
            }
            if panel_reports(&health_agent(), record.port, &record.to) {
                let reason = "新版面板仍在运行，但健康检查未通过。请检查内核并重新登录系统以恢复。";
                write_task_result(&record, PHASE_FAILED, Some("启动验证"), Some(reason), None);
                append_error_log(reason);
                return Ok(());
            }
        }
        let rollback = rollback_ops(&mut record, path);
        record.rollback = Some(rollback.clone());
        if record.error.is_none() {
            record.error = Some(if rollback == "ok" {
                "更新中断，已恢复原版本文件".into()
            } else {
                format!("更新中断，回滚未完成：{rollback}")
            });
        }
        record.phase = PHASE_FAILED.into();
        record.updated_at = now_secs();
        let _ = write_json_atomic(path, &record);
        write_task_result(
            &record,
            PHASE_FAILED,
            Some("安装"),
            record.error.as_deref(),
            Some(&rollback),
        );
        append_error_log(&format!(
            "恢复入口：{}→{} 回滚结果：{rollback}",
            record.from, record.to
        ));
        if rollback == "ok" {
            let agent = health_agent();
            if !panel_reports(&agent, record.port, &record.from) {
                write_resume(record.kernel_online, &record.from);
                match spawn_panel(&record) {
                    Ok(mut panel) => {
                        if verify_panel(&record, &record.from, Duration::from_secs(30)).is_err() {
                            panel.kill();
                            append_error_log("恢复旧版后面板健康检查失败");
                        }
                    }
                    Err(err) => append_error_log(&format!("恢复旧版失败：{err}")),
                }
            }
            clear_run_once();
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::process::Command;

    fn systemctl(args: &[&str]) -> Result<std::process::Output, String> {
        Command::new("systemctl")
            .args(args)
            .output()
            .map_err(|err| format!("无法执行 systemctl：{err}"))
    }

    fn wait_pid_exit(pid: u32, timeout: Duration) -> bool {
        if pid == 0 {
            return true;
        }
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !Path::new(&format!("/proc/{pid}")).exists() {
                return true;
            }
            thread::sleep(Duration::from_millis(200));
        }
        !Path::new(&format!("/proc/{pid}")).exists()
    }

    pub(super) fn handoff(
        task: &TaskRecord,
        plan: &InstallPlan,
        layout: &Layout,
        staging: &Path,
        staging_base: &Path,
    ) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        let Some(ctx) = super::super::context() else {
            return Err("缺少面板运行上下文".into());
        };
        let unpacked = staging.join("unpacked");
        let mut record = swap_record_base(
            task,
            layout,
            &ctx,
            staging,
            staging_base,
            plan,
            "linux-arm64",
        );
        let backup_dir = PathBuf::from(&record.backup_dir);
        record.ops = vec![SwapOp {
            target: command_path(&layout.install_root.join("tsubasa-tui")),
            backup: command_path(&backup_dir.join("tsubasa-tui")),
            staged: command_path(&unpacked.join("tsubasa-tui")),
            kind: "file".into(),
            ..SwapOp::default()
        }];
        if unpacked.join("tsu-dns").is_file() {
            record.ops.push(SwapOp {
                target: command_path(&layout.install_root.join("tsu-dns")),
                backup: command_path(&backup_dir.join("tsu-dns")),
                staged: command_path(&unpacked.join("tsu-dns")),
                kind: "file".into(),
                ..SwapOp::default()
            });
        }
        record.ops.push(SwapOp {
            target: command_path(&layout.web_dir),
            backup: command_path(&backup_dir.join("web")),
            staged: command_path(&unpacked.join("web")),
            kind: "dir".into(),
            ..SwapOp::default()
        });
        for op in &record.ops {
            if !Path::new(&op.staged).exists() {
                return Err(format!("暂存区缺少待安装内容：{}", op.staged));
            }
        }
        record.verify_kernel = false;
        let state = state_dir();
        fs::create_dir_all(&state)
            .map_err(|err| format!("无法创建更新状态目录 {}：{err}", state.display()))?;
        let path = record_path();
        write_record(&record)?;
        let exec_dir = state.join("executor");
        fs::create_dir_all(&exec_dir)
            .map_err(|err| format!("无法创建执行器目录 {}：{err}", exec_dir.display()))?;
        let exec_exe = exec_dir.join("tsubasa-tui");
        let _ = fs::remove_file(&exec_exe);
        fs::copy(unpacked.join("tsubasa-tui"), &exec_exe)
            .map_err(|err| format!("无法准备更新执行器：{err}"))?;
        fs::set_permissions(&exec_exe, fs::Permissions::from_mode(0o755))
            .map_err(|err| format!("无法设置执行器权限：{err}"))?;
        let output = Command::new("systemd-run")
            .args([
                "--unit=tsu-update",
                "--collect",
                "--no-block",
                "--quiet",
                &command_path(&exec_exe),
                "update-executor",
                &command_path(&path),
            ])
            .output()
            .map_err(|err| format!("无法启动更新执行器：{err}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(format!("无法启动更新执行器：{}", detail.trim()));
        }
        let ready = staging.join("executor.ready");
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if ready.is_file() {
                std::process::exit(0);
            }
            thread::sleep(Duration::from_millis(100));
        }
        let _ = systemctl(&["stop", "tsu-update.service"]);
        Err("更新执行器未能就绪，未开始替换".into())
    }

    fn finish_success(record: &mut SwapRecord, path: &Path) {
        record.phase = "done".into();
        record.error = None;
        record.rollback = None;
        record.updated_at = now_secs();
        let _ = write_json_atomic(path, &*record);
        write_task_result(record, "done", None, None, None);
        cleanup_after_success(record);
        append_error_log(&format!("{}→{} 升级成功", record.from, record.to));
    }

    fn restore_old_service(record: &SwapRecord) -> Result<(), String> {
        let output = systemctl(&["start", "tsu-web.service"])?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "systemctl start tsu-web.service 失败：{}",
                detail.trim()
            ));
        }
        verify_panel(record, &record.from, Duration::from_secs(30))
    }

    pub(super) fn run_executor(path: &Path) -> Result<(), String> {
        let mut record = read_record(path)?;
        let ready = Path::new(&record.staging).join("executor.ready");
        let _ = fs::write(&ready, b"ok");
        if !wait_pid_exit(record.pid, Duration::from_secs(40)) {
            write_task_result(
                &record,
                PHASE_FAILED,
                Some("安装"),
                Some("旧版面板未在预期时间内退出，未开始替换"),
                None,
            );
            return Ok(());
        }
        let _ = systemctl(&["stop", "tsu-web.service"]);
        record.phase = "swapping".into();
        record.updated_at = now_secs();
        write_record(&record)?;
        if let Err(err) = apply_swap(&mut record, path) {
            record.phase = "rolling_back".into();
            record.error = Some(err.clone());
            record.updated_at = now_secs();
            let _ = write_json_atomic(path, &record);
            let rollback = rollback_ops(&mut record, path);
            record.rollback = Some(rollback.clone());
            record.phase = "failed".into();
            record.updated_at = now_secs();
            let _ = write_json_atomic(path, &record);
            write_task_result(
                &record,
                PHASE_FAILED,
                Some("安装"),
                Some(&err),
                Some(&rollback),
            );
            append_error_log(&format!(
                "{}→{} 失败：{err}；回滚：{rollback}",
                record.from, record.to
            ));
            if rollback == "ok" {
                let _ = restore_old_service(&record);
            }
            return Ok(());
        }
        record.phase = "verifying".into();
        record.updated_at = now_secs();
        write_record(&record)?;
        write_task_result(
            &record,
            "restarting",
            Some("正在重启并验证新版"),
            None,
            None,
        );
        let started = match systemctl(&["start", "tsu-web.service"]) {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => Err(format!(
                "systemctl start tsu-web.service 失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            )),
            Err(err) => Err(err),
        };
        if let Err(err) =
            started.and_then(|()| verify_panel(&record, &record.to, Duration::from_secs(60)))
        {
            let _ = systemctl(&["stop", "tsu-web.service"]);
            record.phase = "rolling_back".into();
            record.error = Some(err.clone());
            record.updated_at = now_secs();
            let _ = write_json_atomic(path, &record);
            let rollback = rollback_ops(&mut record, path);
            record.rollback = Some(rollback.clone());
            record.phase = "failed".into();
            record.updated_at = now_secs();
            let _ = write_json_atomic(path, &record);
            write_task_result(
                &record,
                PHASE_FAILED,
                Some("安装"),
                Some(&err),
                Some(&rollback),
            );
            append_error_log(&format!(
                "{}→{} 失败：{err}；回滚：{rollback}",
                record.from, record.to
            ));
            if rollback == "ok"
                && let Err(old_err) = restore_old_service(&record)
            {
                append_error_log(&format!("回滚后旧版未通过健康检查：{old_err}"));
            }
            return Ok(());
        }
        finish_success(&mut record, path);
        Ok(())
    }

    pub(super) fn recover_entry(path: &Path) -> Result<(), String> {
        let mut record = read_record(path)?;
        if record.phase == "done" {
            return Ok(());
        }
        let pending = record.ops.iter().any(|op| op.moved_old || op.placed_new);
        if record.phase == "failed" && !pending {
            return Ok(());
        }
        // 正常升级时执行器写完替换文件后会以 verifying 阶段启动本服务；
        // 此时运行的是目标版本，不能按“中断回滚”处理。
        if record.phase == "verifying" && record.to == super::super::current_version() {
            return Ok(());
        }
        record.phase = "rolling_back".into();
        record.updated_at = now_secs();
        let _ = write_json_atomic(path, &record);
        let rollback = rollback_ops(&mut record, path);
        record.rollback = Some(rollback.clone());
        record.phase = "failed".into();
        if record.error.is_none() {
            record.error = Some("升级过程被中断，已恢复旧版".into());
        }
        record.updated_at = now_secs();
        let _ = write_json_atomic(path, &record);
        write_task_result(
            &record,
            PHASE_FAILED,
            Some("安装"),
            record.error.as_deref(),
            Some(&rollback),
        );
        Ok(())
    }

    /// 面板启动时检查上次是否留下了未完成事务：仅当替换完成后运行的是目标版本才补记为成功，
    /// 替换阶段中断（哪怕部分文件已是新版）一律按记录回滚，避免新旧文件混用。
    pub(super) fn startup_recover() {
        let path = record_path();
        let Ok(mut record) = read_record(&path) else {
            return;
        };
        if record.phase == "done" {
            return;
        }
        let pending = record.ops.iter().any(|op| op.moved_old || op.placed_new);
        if record.phase == "failed" && !pending {
            return;
        }
        if record.phase == "verifying" && record.to == super::super::current_version() {
            // 执行器仍可能在验证新面板（时限 60 秒）；只有记录已超过宽限期，
            // 才视为验证阶段断电/中断，直接补记成功。
            if now_secs().saturating_sub(record.updated_at) >= 90 {
                finish_success(&mut record, &path);
            }
            return;
        }
        if pending {
            record.phase = "rolling_back".into();
            record.updated_at = now_secs();
            let _ = write_json_atomic(&path, &record);
            let rollback = rollback_ops(&mut record, &path);
            record.rollback = Some(rollback.clone());
            record.phase = "failed".into();
            if record.error.is_none() {
                record.error = Some("升级过程被中断，已恢复旧版".into());
            }
            record.updated_at = now_secs();
            let _ = write_json_atomic(&path, &record);
            write_task_result(
                &record,
                PHASE_FAILED,
                Some("安装"),
                record.error.as_deref(),
                Some(&rollback),
            );
            append_error_log(&format!("启动恢复：回滚结果 {rollback}"));
        }
    }
}
