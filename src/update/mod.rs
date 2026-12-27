//! TSUI 项目在线升级：版本检查、签名清单校验、下载暂存与切换交接。

mod exec;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;

const LATEST_API: &str = "https://api.github.com/repos/cytusc/tsui/releases/latest";
const TAG_API: &str = "https://api.github.com/repos/cytusc/tsui/releases/tags/";
const MANIFEST_NAME: &str = "update.json";
const SIG_NAME: &str = "update.json.sig";
const LAYOUT_VERSION: u32 = 1;
const CHECK_INTERVAL: u64 = 6 * 3600;
const MANUAL_INTERVAL: u64 = 60;
const BACKOFF: [u64; 3] = [15 * 60, 3600, 6 * 3600];
const MAX_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 512 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 8 * 1024;

/// 内置的更新清单验签公钥（Ed25519，十六进制）。发布方持有对应私钥。
const DEFAULT_PUBLIC_KEY: &str = "9a2f209df721dbfbd006f1587c4396ff869d933689f518fd2f8005d5a9763bc8";

const PHASE_DOWNLOADING: &str = "downloading";
const PHASE_VERIFYING: &str = "verifying";
const PHASE_INSTALLING: &str = "installing";
const PHASE_RESTARTING: &str = "restarting";
const PHASE_FAILED: &str = "failed";
const PHASE_CANCELLED: &str = "cancelled";

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Platform {
    WindowsX64,
    LinuxArm64,
}

impl Platform {
    pub(super) fn current() -> Option<Self> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            return Some(Self::WindowsX64);
        }
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        {
            return Some(Self::LinuxArm64);
        }
        #[allow(unreachable_code)]
        None
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::WindowsX64 => "windows-x64",
            Self::LinuxArm64 => "linux-arm64",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::WindowsX64 => "Windows x64",
            Self::LinuxArm64 => "Linux ARM64",
        }
    }

    pub(super) fn asset_name(self, version: &str) -> String {
        match self {
            Self::WindowsX64 => format!("tsui-v{version}-windows-x64.zip"),
            Self::LinuxArm64 => format!("tsui-v{version}-linux-arm64.tar.gz"),
        }
    }

    /// 暂存目录中统一后的入口程序名称。
    pub(super) fn binary_name(self) -> &'static str {
        match self {
            Self::WindowsX64 => "tsubasa-tui.exe",
            Self::LinuxArm64 => "tsubasa-tui",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Version(pub u64, pub u64, pub u64);

impl Version {
    pub(super) fn text(self) -> String {
        format!("{}.{}.{}", self.0, self.1, self.2)
    }
}

/// 严格解析稳定版本：可带一个 `v` 前缀，1–3 段十进制数字，拒绝预发布、构建元数据和前导零。
pub(super) fn parse_version(raw: &str) -> Option<Version> {
    let raw = raw.trim();
    let raw = raw.strip_prefix('v').unwrap_or(raw);
    if raw.is_empty() {
        return None;
    }
    let mut nums = [0u64; 3];
    let mut count = 0usize;
    for part in raw.split('.') {
        if count == 3 || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if part.len() > 1 && part.starts_with('0') {
            return None;
        }
        nums[count] = part.parse().ok()?;
        count += 1;
    }
    (count > 0).then_some(Version(nums[0], nums[1], nums[2]))
}

/// 候选版本是否严格高于当前版本；拒绝降级和同版本重装。
pub(super) fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

pub fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[derive(Clone, Debug)]
pub(super) struct Layout {
    pub platform: Option<Platform>,
    pub install_root: PathBuf,
    pub web_dir: PathBuf,
    pub supported: bool,
    pub reason: Option<String>,
    pub dev: bool,
}

impl Layout {
    fn install_supported(&self) -> bool {
        self.supported && !self.dev
    }

    fn block_reason(&self) -> Option<String> {
        if self.supported && !self.dev {
            None
        } else {
            Some(
                self.reason
                    .clone()
                    .unwrap_or_else(|| "当前环境不支持在线安装".into()),
            )
        }
    }
}

pub(super) fn current_layout() -> Layout {
    let dev = cfg!(debug_assertions);
    let exe = std::env::current_exe().ok();
    let platform = Platform::current();
    let mut layout = Layout {
        platform,
        install_root: PathBuf::new(),
        web_dir: PathBuf::new(),
        supported: false,
        reason: None,
        dev,
    };
    match platform {
        Some(Platform::WindowsX64) => {
            let root = exe
                .as_ref()
                .and_then(|path| path.parent().map(Path::to_path_buf))
                .unwrap_or_default();
            layout.web_dir = root.join("web");
            layout.install_root = root;
            let exe_ok = exe
                .as_ref()
                .and_then(|path| path.file_name())
                .is_some_and(|name| name.eq_ignore_ascii_case("tsubasa-tui.exe"));
            let ok = exe_ok
                && layout.web_dir.join("index.html").is_file()
                && layout.install_root.join("tsubasa-cli.exe").is_file();
            if ok {
                layout.supported = true;
            } else {
                layout.reason =
                    Some("当前为源码运行或自定义目录布局，仅展示版本信息，不能在线安装".into());
            }
        }
        Some(Platform::LinuxArm64) => {
            let root = PathBuf::from("/opt/tsu");
            layout.web_dir = root.join("web");
            layout.install_root = root;
            let exe_ok = exe
                .as_ref()
                .is_some_and(|path| path == Path::new("/opt/tsu/tsubasa-tui"));
            let ok = exe_ok
                && layout.web_dir.join("index.html").is_file()
                && Path::new("/usr/local/bin/tsu").is_file();
            if ok {
                layout.supported = true;
            } else {
                layout.reason = Some(
                    "未检测到标准 Linux 安装布局（/opt/tsu 与 /usr/local/bin/tsu），仅展示版本信息，不能在线安装"
                        .into(),
                );
            }
        }
        _ => {
            layout.reason = Some(format!(
                "当前平台（{} {}）不支持在线安装，仅展示版本信息",
                std::env::consts::OS,
                std::env::consts::ARCH
            ));
        }
    }
    if dev && layout.supported {
        layout.reason = Some("开发版仅展示版本信息，不能在线安装".into());
    }
    layout
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(super) struct ManifestPlatform {
    pub asset: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub unpacked_bytes: u64,
    #[serde(default)]
    pub min_version: Option<String>,
    #[serde(default)]
    pub layout: Option<u32>,
    #[serde(default)]
    pub restart: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Manifest {
    pub version: String,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub min_version: Option<String>,
    #[serde(default)]
    pub layout: Option<u32>,
    #[serde(default)]
    pub via: Option<String>,
    pub platforms: BTreeMap<String, ManifestPlatform>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(super) struct CandidateInfo {
    pub version: String,
    pub tag: String,
    pub published_at: String,
    pub notes: String,
    pub release_url: String,
    pub asset_name: String,
    #[serde(default)]
    pub asset_url: String,
    #[serde(default)]
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub unpacked_bytes: u64,
    pub min_version: String,
    pub layout: u32,
    pub restart: Vec<String>,
    pub installable: bool,
    pub blocked_reason: Option<String>,
    #[serde(default)]
    pub transition: Option<Box<CandidateInfo>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct TaskRecord {
    pub id: String,
    pub from: String,
    pub to: String,
    pub phase: String,
    pub downloaded: u64,
    pub total: u64,
    pub started_at: u64,
    pub updated_at: u64,
    pub error: Option<String>,
    pub stage: Option<String>,
    pub rollback: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct StoredState {
    last_attempt: u64,
    last_success: u64,
    last_error: Option<String>,
    etag: Option<String>,
    candidate: Option<CandidateInfo>,
    failures: u32,
    next_allowed: u64,
    rate_limit_until: u64,
}

#[derive(Clone, Debug)]
pub struct InstallContext {
    pub base: String,
    pub web_root: PathBuf,
    pub port: u16,
    pub local_config: Option<PathBuf>,
    pub tray: bool,
}

#[derive(Clone, Debug)]
pub(super) struct InstallPlan {
    pub version: String,
    pub asset_url: String,
    pub size: u64,
    pub sha256: String,
    pub unpacked_bytes: u64,
}

struct CheckGate {
    running: bool,
    last_manual: u64,
}

struct Engine {
    state: Mutex<StoredState>,
    task: Mutex<Option<TaskRecord>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    check: Mutex<CheckGate>,
    check_done: Condvar,
    install_lock: Mutex<Option<File>>,
    owns_task: Mutex<Option<String>>,
    ctx: Mutex<Option<InstallContext>>,
    task_stamp: Mutex<Option<SystemTime>>,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();
static LAST_PROGRESS_SAVE: AtomicU64 = AtomicU64::new(0);

fn engine() -> &'static Engine {
    ENGINE.get_or_init(|| {
        let dir = state_dir();
        let state = read_json::<StoredState>(&dir.join("state.json")).unwrap_or_default();
        let task_path = dir.join("task.json");
        let task = read_json::<TaskRecord>(&task_path);
        let stamp = fs::metadata(&task_path)
            .and_then(|meta| meta.modified())
            .ok();
        Engine {
            state: Mutex::new(state),
            task: Mutex::new(task),
            cancel: Mutex::new(None),
            check: Mutex::new(CheckGate {
                running: false,
                last_manual: 0,
            }),
            check_done: Condvar::new(),
            install_lock: Mutex::new(None),
            owns_task: Mutex::new(None),
            ctx: Mutex::new(None),
            task_stamp: Mutex::new(stamp),
        }
    })
}

pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

pub(super) fn state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("TSU_UPDATE_STATE") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local).join("TSUI").join("update");
        }
    }
    #[cfg(target_os = "linux")]
    {
        return PathBuf::from("/var/lib/tsu/update");
    }
    #[allow(unreachable_code)]
    std::env::temp_dir().join("tsui-update")
}

pub(super) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    write_json_inner(path, value, true)
}

fn write_json_fast<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    write_json_inner(path, value, false)
}

fn write_json_inner<T: Serialize>(path: &Path, value: &T, durable: bool) -> Result<(), String> {
    let data = serde_json::to_vec(value).map_err(|err| err.to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("无法创建目录 {}：{err}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file =
        File::create(&tmp).map_err(|err| format!("无法写入 {}：{err}", tmp.display()))?;
    let result = file
        .write_all(&data)
        .and_then(|_| if durable { file.sync_all() } else { Ok(()) });
    drop(file);
    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("无法写入 {}：{err}", tmp.display()));
    }
    fs::rename(&tmp, path).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        format!("无法写入 {}：{err}", path.display())
    })
}

pub(super) fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

pub(super) fn task_file() -> PathBuf {
    state_dir().join("task.json")
}

pub(super) fn load_task_file() -> Option<TaskRecord> {
    read_json(&task_file())
}

pub(super) fn save_task_file(task: &TaskRecord) {
    let _ = write_json_atomic(&task_file(), task);
    let engine = engine();
    if let Ok(stamp) = fs::metadata(task_file()).and_then(|meta| meta.modified()) {
        *engine
            .task_stamp
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = Some(stamp);
    }
}

fn task_active(phase: &str) -> bool {
    matches!(
        phase,
        PHASE_DOWNLOADING | PHASE_VERIFYING | PHASE_INSTALLING | PHASE_RESTARTING
    )
}

/// 本进程是否正在执行更新任务（下载、校验或准备切换）。
fn owns_active_task() -> bool {
    engine()
        .owns_task
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .is_some()
}

/// 更新进行中或新面板等待验证时禁止配置写入与内核重启。
pub fn writes_blocked() -> bool {
    if owns_active_task() {
        return true;
    }
    let active = engine()
        .task
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .as_ref()
        .is_some_and(|task| task_active(&task.phase));
    if active {
        sync_task_from_disk();
    }
    engine()
        .task
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .as_ref()
        .is_some_and(|task| task_active(&task.phase))
}

/// 只从磁盘刷新任务记录，反映独立执行器写入的最新阶段与结果。
fn sync_task_from_disk() {
    if owns_active_task() {
        return;
    }
    let path = task_file();
    let Ok(stamp) = fs::metadata(&path).and_then(|meta| meta.modified()) else {
        return;
    };
    let engine = engine();
    {
        let known = engine
            .task_stamp
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        if known.is_some_and(|known| stamp <= known) {
            return;
        }
    }
    if let Some(task) = read_json::<TaskRecord>(&path) {
        *engine.task.lock().unwrap_or_else(|err| err.into_inner()) = Some(task);
        *engine
            .task_stamp
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = Some(stamp);
    }
}

/// 记录面板上下文并核对上次中断的更新任务。
pub fn configure(ctx: InstallContext) {
    let engine = engine();
    *engine.ctx.lock().unwrap_or_else(|err| err.into_inner()) = Some(ctx.clone());
    exec::startup_recover(&ctx);
}

pub(super) fn context() -> Option<InstallContext> {
    engine()
        .ctx
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
}

/// 面板服务启动后调度自动检查：首次延迟 30–90 秒，此后每 6 小时（带随机延迟），
/// 重启时仅在到期后检查，失败按 15 分钟、1 小时、6 小时退避。
pub fn start_scheduler() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    let _ = thread::Builder::new()
        .name("tsui-update-check".into())
        .spawn(|| {
            let seed = (std::process::id() as u64)
                .wrapping_mul(6364136223846793005)
                .wrapping_add(now_secs());
            let first = 30 + seed % 61;
            thread::sleep(Duration::from_secs(first));
            loop {
                if !owns_active_task() && !writes_blocked() {
                    let due = {
                        let state = engine().state.lock().unwrap_or_else(|err| err.into_inner());
                        let now = now_secs();
                        if state.last_error.is_some() {
                            state.next_allowed.max(state.rate_limit_until) <= now
                        } else if state.last_attempt == 0 {
                            true
                        } else {
                            let jitter = state.last_attempt.wrapping_mul(2654435761) % 301;
                            state
                                .last_attempt
                                .saturating_add(CHECK_INTERVAL)
                                .saturating_add(jitter)
                                <= now
                        }
                    };
                    if due {
                        run_auto_check();
                    }
                }
                thread::sleep(Duration::from_secs(60));
            }
        });
}

fn run_auto_check() {
    let engine = engine();
    let mut gate = engine.check.lock().unwrap_or_else(|err| err.into_inner());
    if gate.running {
        return;
    }
    gate.running = true;
    drop(gate);
    finish_check(false);
}

fn finish_check(manual: bool) {
    let engine = engine();
    {
        let mut state = engine.state.lock().unwrap_or_else(|err| err.into_inner());
        let _ = perform_check(&mut state, manual);
        let _ = write_json_atomic(&state_dir().join("state.json"), &*state);
    }
    let mut gate = engine.check.lock().unwrap_or_else(|err| err.into_inner());
    gate.running = false;
    engine.check_done.notify_all();
}

/// 手动检查：与正在执行的请求合并，最短间隔 60 秒；受限流约束时返回下次允许时间。
pub fn request_check() -> Value {
    let now = now_secs();
    let engine = engine();
    let mut gate = engine.check.lock().unwrap_or_else(|err| err.into_inner());
    if gate.running {
        return json!({"accepted": true, "coalesced": true});
    }
    let blocked_until = {
        let state = engine.state.lock().unwrap_or_else(|err| err.into_inner());
        let manual_until = if gate.last_manual == 0 {
            0
        } else {
            gate.last_manual.saturating_add(MANUAL_INTERVAL)
        };
        state.rate_limit_until.max(manual_until)
    };
    if now < blocked_until {
        return json!({"accepted": false, "retry_at": blocked_until});
    }
    gate.running = true;
    gate.last_manual = now;
    drop(gate);
    let _ = thread::Builder::new()
        .name("tsui-update-manual".into())
        .spawn(|| finish_check(true));
    json!({"accepted": true})
}

/// 同步重新检查发布；安装前用于确认目标版本与签名清单没有变化。
fn recheck_blocking() -> Result<(), String> {
    let engine = engine();
    {
        let mut gate = engine.check.lock().unwrap_or_else(|err| err.into_inner());
        while gate.running {
            gate = engine
                .check_done
                .wait(gate)
                .unwrap_or_else(|err| err.into_inner());
        }
        gate.running = true;
    }
    let result = {
        let mut state = engine.state.lock().unwrap_or_else(|err| err.into_inner());
        let result = perform_check(&mut state, true);
        let _ = write_json_atomic(&state_dir().join("state.json"), &*state);
        result
    };
    let mut gate = engine.check.lock().unwrap_or_else(|err| err.into_inner());
    gate.running = false;
    engine.check_done.notify_all();
    result
}

fn perform_check(state: &mut StoredState, _manual: bool) -> Result<(), String> {
    let now = now_secs();
    state.last_attempt = now;
    let agent = metadata_agent();
    match check_inner(state, &agent) {
        Ok(()) => {
            state.last_success = now;
            state.last_error = None;
            state.failures = 0;
            state.next_allowed = 0;
            state.rate_limit_until = 0;
            Ok(())
        }
        Err(failure) => {
            state.failures = state.failures.saturating_add(1);
            let (message, until) = failure.into_parts(now, state.failures);
            state.last_error = Some(message.clone());
            if let Some(until) = until {
                state.rate_limit_until = until;
                state.next_allowed = state.next_allowed.max(until);
            } else {
                state.next_allowed = now.saturating_add(backoff(state.failures));
            }
            Err(message)
        }
    }
}

fn backoff(failures: u32) -> u64 {
    let index = failures.saturating_sub(1).min(BACKOFF.len() as u32 - 1) as usize;
    BACKOFF[index]
}

#[derive(Debug)]
enum CheckFailure {
    Network(String),
    RateLimited { until: Option<u64>, message: String },
    Invalid(String),
}

impl CheckFailure {
    fn network(message: String) -> Self {
        Self::Network(message)
    }

    fn into_parts(self, now: u64, failures: u32) -> (String, Option<u64>) {
        match self {
            Self::RateLimited { until, message } => (
                message,
                Some(until.unwrap_or_else(|| now.saturating_add(backoff(failures)))),
            ),
            Self::Network(message) | Self::Invalid(message) => (message, None),
        }
    }
}

fn metadata_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(10))
        .timeout_write(Duration::from_secs(10))
        .user_agent(&format!("TSUI/{}", current_version()))
        .build()
}

fn download_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .timeout_write(Duration::from_secs(20))
        .user_agent(&format!("TSUI/{}", current_version()))
        .build()
}

struct HttpResult {
    status: u16,
    etag: Option<String>,
    retry_after: Option<u64>,
    rate_reset: Option<u64>,
    rate_remaining: Option<u64>,
    body: Vec<u8>,
}

fn fetch_small(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(&str, &str)],
    limit: u64,
) -> Result<HttpResult, String> {
    let mut current = url.to_owned();
    for _ in 0..6 {
        let parsed = validate_trusted_url(&current)?;
        let mut request = agent.get(parsed.as_str());
        for (name, value) in headers {
            request = request.set(name, value);
        }
        let response = match request.call() {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(error) => return Err(format!("无法连接 GitHub：{error}")),
        };
        let status = response.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = response
                .header("Location")
                .ok_or_else(|| "重定向缺少目标地址".to_owned())?;
            current = parsed
                .join(location)
                .map_err(|_| "重定向地址无效".to_owned())?
                .to_string();
            continue;
        }
        let etag = response.header("ETag").map(str::to_owned);
        let retry_after = response
            .header("Retry-After")
            .and_then(|value| value.trim().parse::<u64>().ok());
        let rate_reset = response
            .header("x-ratelimit-reset")
            .and_then(|value| value.trim().parse::<u64>().ok());
        let rate_remaining = response
            .header("x-ratelimit-remaining")
            .and_then(|value| value.trim().parse::<u64>().ok());
        let mut body = Vec::new();
        response
            .into_reader()
            .take(limit.saturating_add(1))
            .read_to_end(&mut body)
            .map_err(|err| format!("读取 GitHub 响应失败：{err}"))?;
        if body.len() as u64 > limit {
            return Err("GitHub 响应超过大小限制".into());
        }
        return Ok(HttpResult {
            status,
            etag,
            retry_after,
            rate_reset,
            rate_remaining,
            body,
        });
    }
    Err("GitHub 重定向次数过多".into())
}

fn validate_trusted_url(raw: &str) -> Result<Url, String> {
    let parsed = Url::parse(raw).map_err(|_| "下载地址格式无效".to_owned())?;
    if parsed.scheme() != "https" {
        return Err("仅允许通过 HTTPS 下载更新".into());
    }
    let host = parsed.host_str().unwrap_or("");
    let trusted = match host {
        "api.github.com" => parsed.path().starts_with("/repos/cytusc/tsui/"),
        "github.com" => parsed.path().starts_with("/cytusc/tsui/releases/download/"),
        "objects.githubusercontent.com"
        | "release-assets.githubusercontent.com"
        | "github-releases.githubusercontent.com" => true,
        _ => false,
    };
    if !trusted {
        return Err(format!("下载地址不在受信任的 GitHub 域名内：{host}"));
    }
    Ok(parsed)
}

fn http_failure(res: &HttpResult) -> CheckFailure {
    let code = res.status;
    if code == 403 || code == 429 {
        let limited = res.rate_remaining == Some(0) || res.retry_after.is_some() || code == 429;
        if limited {
            let until = res
                .rate_reset
                .filter(|value| *value > 0)
                .or_else(|| res.retry_after.map(|secs| now_secs().saturating_add(secs)));
            return CheckFailure::RateLimited {
                until,
                message: "GitHub 接口请求受限，请稍后再试".into(),
            };
        }
    }
    CheckFailure::Network(format!("GitHub 返回 HTTP {code}"))
}

struct ReleaseAsset {
    name: String,
    url: String,
    size: u64,
}

struct ReleaseMeta {
    tag: String,
    version: String,
    published_at: String,
    notes: String,
    release_url: String,
    assets: Vec<ReleaseAsset>,
}

fn check_inner(state: &mut StoredState, agent: &ureq::Agent) -> Result<(), CheckFailure> {
    let mut headers: Vec<(&str, &str)> = vec![("Accept", "application/vnd.github+json")];
    if let Some(etag) = state.etag.as_deref() {
        headers.push(("If-None-Match", etag));
    }
    let res =
        fetch_small(agent, LATEST_API, &headers, 1024 * 1024).map_err(CheckFailure::network)?;
    if res.status == 304 {
        return Ok(());
    }
    if res.status != 200 {
        return Err(http_failure(&res));
    }
    let release: Value = serde_json::from_slice(&res.body)
        .map_err(|_| CheckFailure::Invalid("无法解析上游发布信息".into()))?;
    if release["draft"].as_bool() == Some(true) || release["prerelease"].as_bool() == Some(true) {
        state.candidate = None;
        state.etag = res.etag;
        return Ok(());
    }
    let meta = parse_release_meta(&release)?;
    let candidate = evaluate_release(agent, &meta, &current_version(), 0)?;
    state.candidate = Some(candidate);
    state.etag = res.etag;
    Ok(())
}

fn parse_release_meta(release: &Value) -> Result<ReleaseMeta, CheckFailure> {
    let tag = release["tag_name"]
        .as_str()
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .ok_or_else(|| CheckFailure::Invalid("上游发布信息缺少版本标签".into()))?;
    let version = parse_version(tag)
        .ok_or_else(|| CheckFailure::Invalid(format!("上游发布标签 {tag} 不是有效的稳定版本")))?;
    let assets = release["assets"]
        .as_array()
        .ok_or_else(|| CheckFailure::Invalid("上游发布信息缺少下载列表".into()))?;
    let assets = assets
        .iter()
        .filter_map(|asset| {
            Some(ReleaseAsset {
                name: asset["name"].as_str()?.to_owned(),
                url: asset["browser_download_url"].as_str()?.to_owned(),
                size: asset["size"].as_u64().unwrap_or(0),
            })
        })
        .collect();
    Ok(ReleaseMeta {
        tag: tag.to_owned(),
        version: version.text(),
        published_at: release["published_at"].as_str().unwrap_or("").to_owned(),
        notes: release["body"].as_str().unwrap_or("").to_owned(),
        release_url: release["html_url"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://github.com/cytusc/tsui/releases/tag/{tag}")),
        assets,
    })
}

fn fetch_release_by_tag(agent: &ureq::Agent, tag: &str) -> Result<ReleaseMeta, CheckFailure> {
    let res = fetch_small(
        agent,
        &format!("{TAG_API}{tag}"),
        &[("Accept", "application/vnd.github+json")],
        1024 * 1024,
    )
    .map_err(CheckFailure::network)?;
    if res.status != 200 {
        return Err(CheckFailure::Invalid(format!(
            "无法读取过渡版本 {tag}（HTTP {}）",
            res.status
        )));
    }
    let release: Value = serde_json::from_slice(&res.body)
        .map_err(|_| CheckFailure::Invalid("无法解析过渡版本信息".into()))?;
    if release["draft"].as_bool() == Some(true) || release["prerelease"].as_bool() == Some(true) {
        return Err(CheckFailure::Invalid("过渡版本不是稳定版".into()));
    }
    parse_release_meta(&release)
}

fn fetch_asset_small(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, CheckFailure> {
    let res = fetch_small(agent, url, &[], limit).map_err(CheckFailure::network)?;
    if res.status != 200 {
        return Err(CheckFailure::Network(format!(
            "下载更新清单失败（HTTP {}）",
            res.status
        )));
    }
    Ok(res.body)
}

fn evaluate_release(
    agent: &ureq::Agent,
    meta: &ReleaseMeta,
    current: &str,
    depth: u8,
) -> Result<CandidateInfo, CheckFailure> {
    let platform = Platform::current();
    let expected_asset = platform
        .map(|platform| platform.asset_name(&meta.version))
        .unwrap_or_default();
    let manifest_asset = meta.assets.iter().find(|asset| asset.name == MANIFEST_NAME);
    let sig_asset = meta.assets.iter().find(|asset| asset.name == SIG_NAME);
    let (Some(manifest_asset), Some(sig_asset)) = (manifest_asset, sig_asset) else {
        return Ok(blocked_candidate(
            meta,
            platform,
            &expected_asset,
            "该发布缺少 update.json 或 update.json.sig 签名清单，已禁用安装",
        ));
    };
    let manifest_bytes = fetch_asset_small(agent, &manifest_asset.url, MAX_MANIFEST_BYTES)?;
    let sig_bytes = fetch_asset_small(agent, &sig_asset.url, MAX_SIGNATURE_BYTES)?;
    let Some(signature) = decode_signature(&sig_bytes) else {
        return Ok(blocked_candidate(
            meta,
            platform,
            &expected_asset,
            "更新清单签名格式无效，已禁用安装",
        ));
    };
    if !verify_with_default_key(&manifest_bytes, &signature) {
        return Ok(blocked_candidate(
            meta,
            platform,
            &expected_asset,
            "更新清单签名校验失败，已禁用安装",
        ));
    }
    let Ok(manifest) = serde_json::from_slice::<Manifest>(&manifest_bytes) else {
        return Ok(blocked_candidate(
            meta,
            platform,
            &expected_asset,
            "更新清单格式无效，已禁用安装",
        ));
    };
    let manifest_version = parse_version(&manifest.version).map(Version::text);
    if manifest_version.as_deref() != Some(meta.version.as_str()) {
        return Ok(blocked_candidate(
            meta,
            platform,
            &expected_asset,
            "更新清单版本与发布版本不一致，已禁用安装",
        ));
    }
    let Some(platform) = platform else {
        return Ok(blocked_candidate(
            meta,
            None,
            &expected_asset,
            "当前平台不支持在线安装",
        ));
    };
    let Some(entry) = manifest.platforms.get(platform.id()) else {
        return Ok(blocked_candidate(
            meta,
            Some(platform),
            &expected_asset,
            &format!("该版本未提供 {} 安装包", platform.label()),
        ));
    };
    let asset = meta
        .assets
        .iter()
        .find(|asset| asset.name == expected_asset);
    let mut block: Option<String> = None;
    if entry.asset != expected_asset {
        block = Some("更新清单中的安装包名称与约定不一致".into());
    } else if asset.is_none() {
        block = Some("发布中缺少当前平台的安装包".into());
    }
    if entry.size == 0 || entry.size > MAX_PACKAGE_BYTES {
        block = Some("安装包大小异常".into());
    }
    let sha256 = entry.sha256.trim().to_ascii_lowercase();
    if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        block = Some("安装包摘要格式无效".into());
    }
    let min_version = entry
        .min_version
        .clone()
        .or_else(|| manifest.min_version.clone())
        .unwrap_or_else(|| "0.0.0".into());
    let Some(min) = parse_version(&min_version) else {
        block = Some("最低可升级版本格式无效".into());
        return Ok(blocked_candidate(
            meta,
            Some(platform),
            &expected_asset,
            block.as_deref().unwrap_or("更新清单无效"),
        ));
    };
    let layout = entry.layout.or(manifest.layout).unwrap_or(LAYOUT_VERSION);
    if layout != LAYOUT_VERSION {
        block = Some(format!(
            "安装布局版本不兼容（清单需要 {layout}，当前支持 {LAYOUT_VERSION}）"
        ));
    }
    let asset_url = asset.map(|asset| asset.url.clone()).unwrap_or_default();
    if asset.is_some() && validate_trusted_url(&asset_url).is_err() {
        block = Some("安装包下载地址不受信任".into());
    }
    if let Some(asset) = asset
        && entry.size > 0
        && asset.size > 0
        && asset.size != entry.size
    {
        block = Some("发布资产大小与更新清单不一致".into());
    }
    let unpacked_bytes = if entry.unpacked_bytes > 0 {
        entry.unpacked_bytes
    } else {
        entry.size.saturating_mul(4)
    };
    let mut transition = None;
    let current_ver = parse_version(current);
    let below_min = current_ver.is_some_and(|current| current < min);
    if block.is_none() && below_min {
        if depth == 0
            && let Some(via) = manifest.via.as_deref().and_then(parse_version)
            && let Some(main_ver) = parse_version(&meta.version)
            && current_ver.is_some_and(|current| via > current)
            && via < main_ver
            && let Ok(transition_meta) = fetch_release_by_tag(agent, &format!("v{}", via.text()))
            && transition_meta.version == via.text()
            && let Ok(mut candidate) = evaluate_release(agent, &transition_meta, current, 1)
            && candidate.installable
        {
            candidate.blocked_reason = None;
            transition = Some(Box::new(candidate));
        }
        block = Some(match &transition {
            Some(candidate) => format!(
                "当前版本低于最低可直接升级版本 v{min_version}，需先升级到 v{}",
                candidate.version
            ),
            None => format!("当前版本低于最低可直接升级版本 v{min_version}，无法直接升级"),
        });
    }
    let installable = block.is_none();
    Ok(CandidateInfo {
        version: meta.version.clone(),
        tag: meta.tag.clone(),
        published_at: meta.published_at.clone(),
        notes: meta.notes.clone(),
        release_url: meta.release_url.clone(),
        asset_name: expected_asset,
        asset_url,
        sha256,
        size: entry.size,
        unpacked_bytes,
        min_version,
        layout,
        restart: entry.restart.clone(),
        installable,
        blocked_reason: block,
        transition,
    })
}

fn blocked_candidate(
    meta: &ReleaseMeta,
    platform: Option<Platform>,
    asset_name: &str,
    reason: &str,
) -> CandidateInfo {
    let asset = meta.assets.iter().find(|asset| asset.name == asset_name);
    let asset_url = asset.map(|asset| asset.url.clone()).unwrap_or_default();
    let _ = platform;
    CandidateInfo {
        version: meta.version.clone(),
        tag: meta.tag.clone(),
        published_at: meta.published_at.clone(),
        notes: meta.notes.clone(),
        release_url: meta.release_url.clone(),
        asset_name: asset_name.to_owned(),
        asset_url,
        sha256: String::new(),
        size: asset.map(|asset| asset.size).unwrap_or(0),
        unpacked_bytes: 0,
        min_version: "0.0.0".into(),
        layout: LAYOUT_VERSION,
        restart: Vec::new(),
        installable: false,
        blocked_reason: Some(reason.to_owned()),
        transition: None,
    }
}

fn public_key() -> Vec<u8> {
    let hex = option_env!("TSUI_UPDATE_PUBKEY").unwrap_or(DEFAULT_PUBLIC_KEY);
    decode_hex(hex.trim()).unwrap_or_default()
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(text.get(index..index + 2)?, 16).ok())
        .collect()
}

fn decode_signature(bytes: &[u8]) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let text = std::str::from_utf8(bytes).ok()?.trim();
    if let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(text)
        && raw.len() == 64
    {
        return Some(raw);
    }
    decode_hex(text).filter(|raw| raw.len() == 64)
}

fn verify_with_default_key(message: &[u8], signature: &[u8]) -> bool {
    verify_with_key(message, signature, &public_key())
}

fn verify_with_key(message: &[u8], signature: &[u8], key: &[u8]) -> bool {
    if key.len() != 32 || signature.len() != 64 {
        return false;
    }
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(message, signature)
        .is_ok()
}

/// 只读缓存快照，供 `GET /api/update` 使用。
pub fn snapshot() -> Value {
    sync_task_from_disk();
    let engine = engine();
    let layout = current_layout();
    let current = current_version();
    let state = engine
        .state
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    let task = engine
        .task
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    let candidate = state
        .candidate
        .as_ref()
        .filter(|candidate| is_newer(&candidate.version, &current))
        .map(public_candidate);
    let needs_recheck = candidate.is_some() && state.last_error.is_some();
    let now = now_secs();
    let next_check_at = if state.last_error.is_some() {
        state.next_allowed.max(state.rate_limit_until)
    } else if state.last_attempt == 0 {
        now
    } else {
        let jitter = state.last_attempt.wrapping_mul(2654435761) % 301;
        state
            .last_attempt
            .saturating_add(CHECK_INTERVAL)
            .saturating_add(jitter)
    };
    let gate = engine.check.lock().unwrap_or_else(|err| err.into_inner());
    let checking = gate.running;
    let manual_retry_at = if gate.running || gate.last_manual == 0 {
        None
    } else {
        Some(
            gate.last_manual
                .saturating_add(MANUAL_INTERVAL)
                .max(state.rate_limit_until),
        )
    };
    drop(gate);
    json!({
        "current": current,
        "platform": layout.platform.map(Platform::id).unwrap_or("unsupported"),
        "platform_label": layout.platform.map(Platform::label).unwrap_or("未知平台"),
        "install_supported": layout.install_supported(),
        "blocked_reason": layout.block_reason(),
        "dev": layout.dev,
        "checked_at": state.last_attempt,
        "succeeded_at": state.last_success,
        "last_error": state.last_error,
        "needs_recheck": needs_recheck,
        "checking": checking,
        "next_check_at": next_check_at,
        "manual_retry_at": manual_retry_at,
        "candidate": candidate,
        "task": task,
    })
}

fn public_candidate(candidate: &CandidateInfo) -> Value {
    json!({
        "version": candidate.version,
        "tag": candidate.tag,
        "published_at": candidate.published_at,
        "notes": candidate.notes,
        "release_url": candidate.release_url,
        "asset_name": candidate.asset_name,
        "size": candidate.size,
        "unpacked_bytes": candidate.unpacked_bytes,
        "min_version": candidate.min_version,
        "layout": candidate.layout,
        "restart": candidate.restart,
        "installable": candidate.installable,
        "blocked_reason": candidate.blocked_reason,
        "transition": candidate.transition.as_deref().map(public_candidate),
    })
}

fn find_target(
    candidate: Option<&CandidateInfo>,
    version: &str,
    current: &str,
) -> Option<CandidateInfo> {
    let candidate = candidate?;
    if candidate.version == version && is_newer(&candidate.version, current) {
        return Some(candidate.clone());
    }
    if let Some(transition) = &candidate.transition
        && transition.version == version
        && transition.installable
        && is_newer(&transition.version, current)
    {
        return Some((**transition).clone());
    }
    None
}

fn plan_from_candidate(candidate: &CandidateInfo) -> Result<InstallPlan, String> {
    if !candidate.installable {
        return Err(candidate
            .blocked_reason
            .clone()
            .unwrap_or_else(|| "该版本不能直接安装".into()));
    }
    if candidate.asset_url.is_empty() || candidate.size == 0 || candidate.sha256.is_empty() {
        return Err("更新清单缺少安装包信息".into());
    }
    Ok(InstallPlan {
        version: candidate.version.clone(),
        asset_url: candidate.asset_url.clone(),
        size: candidate.size,
        sha256: candidate.sha256.clone(),
        unpacked_bytes: candidate.unpacked_bytes,
    })
}

struct Preflight {
    staging: PathBuf,
    staging_base: PathBuf,
    task_id: String,
}

fn release_install_lock() {
    let engine = engine();
    *engine
        .install_lock
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = None;
}

fn finish_task_resources() {
    let engine = engine();
    *engine.cancel.lock().unwrap_or_else(|err| err.into_inner()) = None;
    *engine
        .owns_task
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = None;
    release_install_lock();
}

fn new_task_id() -> String {
    let mut bytes = [0u8; 4];
    let _ = getrandom::getrandom(&mut bytes);
    let suffix = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("{}-{suffix}", now_secs())
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn installed_size(layout: &Layout) -> u64 {
    let Some(platform) = layout.platform else {
        return 0;
    };
    let mut total = 0u64;
    let binaries: &[&str] = match platform {
        Platform::WindowsX64 => &["tsubasa-tui.exe", "tsubasa-cli.exe"],
        Platform::LinuxArm64 => &["tsubasa-tui", "tsu-dns"],
    };
    for name in binaries {
        if let Ok(meta) = fs::metadata(layout.install_root.join(name)) {
            total = total.saturating_add(meta.len());
        }
    }
    total.saturating_add(dir_size(&layout.web_dir))
}

fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_dir() {
            total = total.saturating_add(dir_size(&entry.path()));
        } else if meta.file_type().is_file() {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

fn preflight(layout: &Layout, plan: &InstallPlan) -> Result<Preflight, (u16, String)> {
    let engine = engine();
    let dir = state_dir();
    fs::create_dir_all(&dir).map_err(|err| {
        (
            503,
            format!("无法创建更新状态目录 {}：{err}", dir.display()),
        )
    })?;
    let lock_path = dir.join("install.lock");
    let lock_file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|err| {
            (
                503,
                format!("无法打开更新锁文件 {}：{err}", lock_path.display()),
            )
        })?;
    if lock_file.try_lock().is_err() {
        return Err((409, "已有另一个更新任务正在进行".into()));
    }
    *engine
        .install_lock
        .lock()
        .unwrap_or_else(|err| err.into_inner()) = Some(lock_file);
    let staging_base = layout.install_root.join(".tsui-update");
    let task_id = new_task_id();
    let staging = staging_base.join(&task_id);
    if let Err(err) = fs::create_dir_all(&staging) {
        release_install_lock();
        return Err((
            409,
            format!(
                "无法写入安装目录 {}：{err}。请确认当前用户对该目录有写入权限，或以管理员身份运行 TSUI",
                layout.install_root.display()
            ),
        ));
    }
    let need = plan
        .size
        .saturating_add(plan.unpacked_bytes)
        .saturating_add(installed_size(layout));
    if let Some(free) = exec::free_space(&layout.install_root)
        && free < need.saturating_add(16 * 1024 * 1024)
    {
        let _ = fs::remove_dir_all(&staging);
        let _ = fs::remove_dir(&staging_base);
        release_install_lock();
        return Err((
            409,
            format!(
                "磁盘空间不足：需要约 {}，当前可用 {}",
                human_bytes(need.saturating_add(16 * 1024 * 1024)),
                human_bytes(free)
            ),
        ));
    }
    Ok(Preflight {
        staging,
        staging_base,
        task_id,
    })
}

/// 接受用户确认后的安装请求：重查发布、校验目标、预检并转入后台任务。
pub fn start_install(version: &str) -> Result<(u16, Value), (u16, String)> {
    #[cfg(any(windows, target_os = "linux"))]
    if crate::kernel::busy() {
        return Err((409, "请等待内核切换完成".into()));
    }
    let version = version.trim().trim_start_matches('v');
    if parse_version(version).is_none() {
        return Err((400, "无效的目标版本".into()));
    }
    let layout = current_layout();
    if let Some(reason) = layout.block_reason() {
        return Err((409, reason));
    }
    if layout.platform.is_none() {
        return Err((409, "当前平台不支持在线安装".into()));
    }
    {
        let engine = engine();
        let task = engine.task.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(task) = task.as_ref().filter(|task| task_active(&task.phase)) {
            if task.to == version {
                return Ok((202, json!({"task_id": task.id, "phase": task.phase})));
            }
            return Err((
                409,
                format!("已有其他更新任务（{} → {}）正在进行", task.from, task.to),
            ));
        }
    }
    if let Err(error) = recheck_blocking() {
        return Err((502, format!("重新检查发布信息失败：{error}")));
    }
    let current = current_version();
    let candidate = {
        let engine = engine();
        let state = engine.state.lock().unwrap_or_else(|err| err.into_inner());
        find_target(state.candidate.as_ref(), version, &current)
    };
    let Some(candidate) = candidate else {
        return Err((409, "目标版本已变化，请重新确认更新".into()));
    };
    let plan = match plan_from_candidate(&candidate) {
        Ok(plan) => plan,
        Err(reason) => return Err((409, reason)),
    };
    {
        let engine = engine();
        let task = engine.task.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(task) = task.as_ref().filter(|task| task_active(&task.phase)) {
            if task.to == version {
                return Ok((202, json!({"task_id": task.id, "phase": task.phase})));
            }
            return Err((409, "已有另一个更新任务正在进行".into()));
        }
    }
    let preflight = preflight(&layout, &plan)?;
    let task = TaskRecord {
        id: preflight.task_id.clone(),
        from: current,
        to: plan.version.clone(),
        phase: PHASE_DOWNLOADING.into(),
        downloaded: 0,
        total: plan.size,
        started_at: now_secs(),
        updated_at: now_secs(),
        error: None,
        stage: Some("正在下载安装包".into()),
        rollback: None,
    };
    {
        let engine = engine();
        *engine.task.lock().unwrap_or_else(|err| err.into_inner()) = Some(task.clone());
        *engine.cancel.lock().unwrap_or_else(|err| err.into_inner()) =
            Some(Arc::new(AtomicBool::new(false)));
        *engine
            .owns_task
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = Some(task.id.clone());
    }
    save_task_file(&task);
    let task_id = task.id.clone();
    let spawn = thread::Builder::new()
        .name("tsui-update-install".into())
        .spawn(move || run_install_task(task_id, plan, layout, preflight));
    if let Err(err) = spawn {
        if let Some(task) = update_task_record(&task.id, |task| {
            task.phase = PHASE_FAILED.into();
            task.stage = Some("安装".into());
            task.error = Some(format!("无法启动更新任务：{err}"));
        }) {
            let _ = write_json_atomic(&task_file(), &task);
        }
        finish_task_resources();
        return Err((503, format!("无法启动更新任务：{err}")));
    }
    Ok((202, json!({"task_id": task.id, "phase": task.phase})))
}

fn update_task_record(task_id: &str, update: impl FnOnce(&mut TaskRecord)) -> Option<TaskRecord> {
    let engine = engine();
    let mut guard = engine.task.lock().unwrap_or_else(|err| err.into_inner());
    let task = guard.as_mut().filter(|task| task.id == task_id)?;
    update(task);
    task.updated_at = now_secs();
    Some(task.clone())
}

fn set_phase(task_id: &str, phase: &str, stage: Option<&str>) -> Option<TaskRecord> {
    let task = update_task_record(task_id, |task| {
        task.phase = phase.to_owned();
        task.stage = stage.map(str::to_owned);
    })?;
    save_task_file(&task);
    Some(task)
}

fn run_install_task(task_id: String, plan: InstallPlan, layout: Layout, preflight: Preflight) {
    let end = execute_install(&task_id, &plan, &layout, &preflight);
    match end {
        TaskEnd::Cancelled => {
            if let Some(task) = update_task_record(&task_id, |task| {
                task.phase = PHASE_CANCELLED.into();
                task.stage = None;
                task.error = None;
            }) {
                save_task_file(&task);
            }
            cleanup_staging(&preflight.staging, &preflight.staging_base);
            finish_task_resources();
        }
        TaskEnd::Failed { stage, message } => {
            if let Some(task) = update_task_record(&task_id, |task| {
                task.phase = PHASE_FAILED.into();
                task.stage = Some(stage);
                task.error = Some(message);
            }) {
                save_task_file(&task);
            }
            cleanup_staging(&preflight.staging, &preflight.staging_base);
            finish_task_resources();
        }
        TaskEnd::HandedOff => {}
    }
}

enum TaskEnd {
    HandedOff,
    Cancelled,
    Failed { stage: String, message: String },
}

enum DownloadError {
    Cancelled,
    Failed(String),
}

fn execute_install(
    task_id: &str,
    plan: &InstallPlan,
    layout: &Layout,
    preflight: &Preflight,
) -> TaskEnd {
    let staging = &preflight.staging;
    let package = staging.join("package");
    let cancel = {
        let engine = engine();
        let guard = engine.cancel.lock().unwrap_or_else(|err| err.into_inner());
        guard.clone()
    };
    let flag = cancel.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let download = download_asset(&plan.asset_url, &package, plan.size, &flag, &|downloaded| {
        let engine = engine();
        if let Some(task) = engine
            .task
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .as_mut()
            .filter(|task| task.id == task_id)
        {
            task.downloaded = downloaded;
            task.updated_at = now_secs();
        }
        let now = now_ms();
        let last = LAST_PROGRESS_SAVE.load(Ordering::Relaxed);
        if now.saturating_sub(last) >= 400
            && LAST_PROGRESS_SAVE
                .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            let snapshot = engine
                .task
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .clone();
            if let Some(task) = snapshot {
                let _ = write_json_fast(&task_file(), &task);
            }
        }
    });
    if let Err(error) = download {
        let _ = fs::remove_file(&package);
        return match error {
            DownloadError::Cancelled => TaskEnd::Cancelled,
            DownloadError::Failed(message) => TaskEnd::Failed {
                stage: "下载".into(),
                message,
            },
        };
    }
    set_phase(task_id, PHASE_VERIFYING, Some("校验下载内容"));
    if let Err(message) = verify_file(&package, plan.size, &plan.sha256) {
        return TaskEnd::Failed {
            stage: "校验".into(),
            message,
        };
    }
    let Some(platform) = layout.platform else {
        return TaskEnd::Failed {
            stage: "校验".into(),
            message: "当前平台不支持在线安装".into(),
        };
    };
    let unpacked = staging.join("unpacked");
    if let Err(message) = exec::extract_package(platform, &package, &unpacked, &plan.version) {
        return TaskEnd::Failed {
            stage: "校验".into(),
            message,
        };
    }
    let _ = fs::remove_file(&package);
    if let Err(message) = validate_web_dir(&unpacked.join("web")) {
        return TaskEnd::Failed {
            stage: "校验".into(),
            message,
        };
    }
    if let Err(message) = exec::validate_binary(platform, &unpacked.join(platform.binary_name())) {
        return TaskEnd::Failed {
            stage: "校验".into(),
            message,
        };
    }
    if let Err(message) = crate::web::switch_idle() {
        return TaskEnd::Failed {
            stage: "安装".into(),
            message: format!("切换前检查未通过：{message}"),
        };
    }
    set_phase(task_id, PHASE_INSTALLING, Some("准备切换"));
    let Some(task) = update_task_record(task_id, |task| {
        task.stage = Some("准备切换".into());
    }) else {
        return TaskEnd::Failed {
            stage: "安装".into(),
            message: "更新任务状态丢失".into(),
        };
    };
    save_task_file(&task);
    match exec::handoff(&task, plan, layout, staging, &preflight.staging_base) {
        Ok(()) => TaskEnd::HandedOff,
        Err(message) => TaskEnd::Failed {
            stage: "安装".into(),
            message,
        },
    }
}

fn cleanup_staging(staging: &Path, staging_base: &Path) {
    let _ = fs::remove_dir_all(staging);
    if let Ok(mut entries) = fs::read_dir(staging_base)
        && entries.next().is_none()
    {
        let _ = fs::remove_dir(staging_base);
    }
}

/// 取消下载阶段的任务；进入校验后返回 409。
pub fn cancel_install(task_id: &str) -> Result<Value, (u16, String)> {
    let engine = engine();
    let guard = engine.task.lock().unwrap_or_else(|err| err.into_inner());
    let Some(task) = guard.as_ref() else {
        return Err((409, "没有正在进行的更新任务".into()));
    };
    if task.id != task_id {
        return Err((409, "更新任务编号不匹配".into()));
    }
    match task.phase.as_str() {
        PHASE_DOWNLOADING => {
            if let Some(flag) = engine
                .cancel
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .as_ref()
            {
                flag.store(true, Ordering::SeqCst);
            }
            Ok(json!({"ok": true}))
        }
        PHASE_VERIFYING | PHASE_INSTALLING | PHASE_RESTARTING => {
            Err((409, "更新已进入校验或安装阶段，无法取消".into()))
        }
        _ => Err((409, "更新任务已结束".into())),
    }
}

fn download_asset(
    url: &str,
    dest: &Path,
    expected: u64,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64),
) -> Result<(), DownloadError> {
    let agent = download_agent();
    let mut current = url.to_owned();
    for _ in 0..6 {
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadError::Cancelled);
        }
        let parsed = validate_trusted_url(&current).map_err(DownloadError::Failed)?;
        let response = match agent.get(parsed.as_str()).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(error) => {
                return Err(DownloadError::Failed(format!(
                    "无法连接下载服务器：{error}"
                )));
            }
        };
        let status = response.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = response
                .header("Location")
                .ok_or_else(|| DownloadError::Failed("下载重定向缺少目标地址".into()))?;
            current = parsed
                .join(location)
                .map_err(|_| DownloadError::Failed("下载重定向地址无效".into()))?
                .to_string();
            continue;
        }
        if status != 200 {
            return Err(DownloadError::Failed(format!(
                "下载安装包失败（HTTP {status}）"
            )));
        }
        let file = File::create(dest)
            .map_err(|err| DownloadError::Failed(format!("无法创建暂存文件：{err}")))?;
        let mut writer = std::io::BufWriter::new(file);
        let mut reader = response.into_reader();
        let mut buffer = [0u8; 32 * 1024];
        let mut total = 0u64;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(DownloadError::Cancelled);
            }
            let read = match reader.read(&mut buffer) {
                Ok(read) => read,
                Err(err) => {
                    return Err(DownloadError::Failed(format!("下载中断：{err}")));
                }
            };
            if read == 0 {
                break;
            }
            total = total.saturating_add(read as u64);
            if total > expected {
                return Err(DownloadError::Failed("安装包超过签名清单声明的大小".into()));
            }
            writer
                .write_all(&buffer[..read])
                .map_err(|err| DownloadError::Failed(format!("写入暂存文件失败：{err}")))?;
            progress(total);
        }
        let file = writer
            .into_inner()
            .map_err(|err| DownloadError::Failed(format!("写入暂存文件失败：{err}")))?;
        file.sync_all()
            .map_err(|err| DownloadError::Failed(format!("写入暂存文件失败：{err}")))?;
        if total != expected {
            return Err(DownloadError::Failed(format!(
                "下载未完成：已获取 {total} 字节，预期 {expected} 字节"
            )));
        }
        return Ok(());
    }
    Err(DownloadError::Failed("下载重定向次数过多".into()))
}

fn verify_file(path: &Path, expected_size: u64, expected_sha: &str) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|err| format!("无法读取下载的安装包：{err}"))?;
    if meta.len() != expected_size {
        return Err("安装包大小与签名清单不一致".into());
    }
    let mut file = File::open(path).map_err(|err| format!("无法读取下载的安装包：{err}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| format!("读取安装包失败：{err}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if actual != expected_sha.to_ascii_lowercase() {
        return Err("安装包 SHA-256 摘要与签名清单不一致".into());
    }
    Ok(())
}

fn validate_web_dir(web: &Path) -> Result<(), String> {
    let index = web.join("index.html");
    let html = fs::read_to_string(&index)
        .map_err(|_| "安装包中的 web/index.html 缺失或不可读".to_owned())?;
    for reference in html_references(&html) {
        let reference = reference.trim();
        if reference.is_empty()
            || reference.starts_with('#')
            || reference.starts_with("http://")
            || reference.starts_with("https://")
            || reference.starts_with("//")
            || reference.starts_with("data:")
            || reference.starts_with("mailto:")
            || reference.starts_with("javascript:")
        {
            continue;
        }
        let path = reference.split(['?', '#']).next().unwrap_or("");
        let relative = path.trim_start_matches('/');
        if relative.is_empty() {
            continue;
        }
        let mut clean = PathBuf::new();
        for component in Path::new(relative).components() {
            match component {
                Component::Normal(part) => clean.push(part),
                _ => {
                    return Err(format!("web/index.html 引用了无效资源路径：{reference}"));
                }
            }
        }
        if !clean.as_os_str().is_empty() && !web.join(&clean).is_file() {
            return Err(format!("安装包中的 Web 资源不完整：缺少 {relative}"));
        }
    }
    Ok(())
}

pub(super) fn html_references(html: &str) -> Vec<String> {
    let mut references = Vec::new();
    for name in ["src", "href"] {
        for quote in ['"', '\''] {
            let needle = format!("{name}={quote}");
            let mut rest = html;
            while let Some(position) = rest.find(&needle) {
                let after = &rest[position + needle.len()..];
                let Some(end) = after.find(quote) else {
                    break;
                };
                references.push(after[..end].to_owned());
                rest = &after[end + quote.len_utf8()..];
            }
        }
    }
    references
}

pub fn executor_entry(record: &str) -> Result<(), String> {
    exec::executor_entry(Path::new(record))
}

pub fn recover_entry(record: &str) -> Result<(), String> {
    exec::recover_entry(Path::new(record))
}

pub fn log_executor_error(message: &str) {
    exec::log_error(message);
}

/// 新版托盘启动时读取一次升级前内核状态；仅在目标版本匹配且文件较新时生效。
#[cfg(windows)]
pub fn take_kernel_resume() -> Option<bool> {
    let path = state_dir().join("resume.json");
    let value: Value = read_json(&path)?;
    let _ = fs::remove_file(&path);
    if value["target"].as_str() != Some(current_version().as_str()) {
        return None;
    }
    let created = value["created_at"].as_u64().unwrap_or(0);
    if now_secs().saturating_sub(created) > 600 {
        return None;
    }
    value["kernel_online"].as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_stable_versions() {
        assert!(is_newer("0.2.10", "0.2.9"));
        assert!(is_newer("v0.2.2", "0.2.1"));
        assert!(!is_newer("0.2.1", "0.2.1"));
        assert!(!is_newer("0.2.0", "0.2.1"));
        assert!(!is_newer("0.2.1-beta", "0.2.0"));
        assert!(!is_newer("next", "0.2.0"));
        assert!(parse_version("v0.2.2").is_some());
        assert!(parse_version("0.2").is_some());
        assert!(parse_version("01.2.3").is_none());
        assert!(parse_version("0.2.3-rc1").is_none());
    }

    #[test]
    fn validates_web_references() {
        let dir = std::env::temp_dir().join(format!("tsui-web-ref-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(
            dir.join("index.html"),
            r#"<script src="/assets/app.js"></script><link href="https://x.invalid/a.css"><img src="data:image/png;base64,AA">"#,
        )
        .unwrap();
        assert!(validate_web_dir(&dir).is_err());
        fs::write(dir.join("assets/app.js"), "console.log(1)").unwrap();
        assert!(validate_web_dir(&dir).is_ok());
        fs::write(
            dir.join("index.html"),
            r#"<script src="/../secret.js"></script>"#,
        )
        .unwrap();
        assert!(validate_web_dir(&dir).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verifies_package_size_and_contents() {
        let path = std::env::temp_dir().join(format!("tsui-package-{}", std::process::id()));
        let expected = format!("{:x}", Sha256::digest(b"package"));
        fs::write(&path, b"package").unwrap();
        verify_file(&path, 7, &expected).unwrap();
        assert!(verify_file(&path, 8, &expected).is_err());
        fs::write(&path, b"changed").unwrap();
        assert!(verify_file(&path, 7, &expected).is_err());
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn verifies_manifest_signature() {
        use ring::signature::KeyPair;
        let seed = [7u8; 32];
        let pair = ring::signature::Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let message = b"{\"version\":\"0.2.2\"}";
        let signature = pair.sign(message);
        assert!(verify_with_key(
            message,
            signature.as_ref(),
            pair.public_key().as_ref()
        ));
        assert!(!verify_with_key(
            b"tampered",
            signature.as_ref(),
            pair.public_key().as_ref()
        ));
    }

    #[test]
    fn parses_release_metadata() {
        let release = json!({
            "tag_name": "v0.2.10",
            "published_at": "2026-12-25T00:00:00Z",
            "body": "notes",
            "html_url": "https://github.com/cytusc/tsui/releases/tag/v0.2.10",
            "assets": [
                {"name": "tsui-v0.2.10-windows-x64.zip", "browser_download_url": "https://github.com/cytusc/tsui/releases/download/v0.2.10/tsui-v0.2.10-windows-x64.zip", "size": 123},
                {"name": "update.json", "browser_download_url": "https://github.com/cytusc/tsui/releases/download/v0.2.10/update.json", "size": 10}
            ]
        });
        let meta = parse_release_meta(&release).unwrap();
        assert_eq!(meta.version, "0.2.10");
        assert_eq!(meta.assets.len(), 2);
        assert!(parse_release_meta(&json!({"tag_name": "v0.2.10-rc1", "assets": []})).is_err());
    }

    #[test]
    fn rejects_untrusted_download_urls() {
        assert!(
            validate_trusted_url("https://github.com/cytusc/tsui/releases/download/v0.2.2/a.zip")
                .is_ok()
        );
        assert!(validate_trusted_url("https://objects.githubusercontent.com/x").is_ok());
        assert!(
            validate_trusted_url("http://github.com/cytusc/tsui/releases/download/v0.2.2/a.zip")
                .is_err()
        );
        assert!(
            validate_trusted_url("https://github.com/other/repo/releases/download/v1/a.zip")
                .is_err()
        );
        assert!(validate_trusted_url("https://evil.invalid/a.zip").is_err());
    }
}
