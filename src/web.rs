use crate::{
    api::{self, Job, Readout},
    config::{self, Edit, Field},
    dns, home, offline,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};
use tiny_http::{Header, Method, Request, Response, Server};

type ResultJson = Result<Value, String>;

struct Asset {
    resolved: PathBuf,
    stamp: (u64, Option<SystemTime>),
    mime: &'static str,
    data: Vec<u8>,
}

pub fn serve(base: &str, root: &Path, port: u16, tray: bool) -> Result<(), String> {
    let root = root
        .canonicalize()
        .map_err(|_| "Web 构建目录不存在，请先运行 npm run build")?;
    if !root.join("index.html").is_file() {
        return Err("Web 构建目录没有 index.html".into());
    }
    #[cfg(target_os = "linux")]
    let socket = std::env::var_os("TSU_WEB_SOCKET");
    #[cfg(target_os = "linux")]
    let listener = match socket.as_deref() {
        Some(path) => Server::http_unix(Path::new(path)),
        None => Server::http(("127.0.0.1", port)),
    };
    #[cfg(not(target_os = "linux"))]
    let listener = Server::http(("127.0.0.1", port));
    let server = match listener {
        Ok(server) => server,
        Err(err) => {
            #[cfg(windows)]
            if tray && port != 0 && panel_already_running(port) {
                crate::tray::open_url(&format!("http://127.0.0.1:{port}"));
                return Ok(());
            }
            return Err(format!("无法监听 127.0.0.1:{port}：{err}"));
        }
    };
    let port = server
        .server_addr()
        .to_ip()
        .map_or(port, |addr| addr.port());
    let host = format!("127.0.0.1:{port}");
    let localhost = format!("localhost:{port}");
    let agent = api::agent();
    let assets: Mutex<HashMap<String, Asset>> = Mutex::new(HashMap::new());
    #[cfg(windows)]
    let local = tray.then(crate::tray::config_path).flatten();
    #[cfg(target_os = "linux")]
    let local = socket
        .as_ref()
        .and(std::env::var_os("TSU_GATEWAY_CONFIG"))
        .map(std::path::PathBuf::from);
    #[cfg(not(any(windows, target_os = "linux")))]
    let local: Option<std::path::PathBuf> = None;
    let local = local.as_deref();
    println!("TSUI Web http://{host}");
    #[cfg(windows)]
    if tray {
        crate::tray::start(base, &format!("http://{host}"), &root, port);
    }
    #[cfg(not(windows))]
    let _ = tray;
    #[cfg(target_os = "linux")]
    let probe_port = if socket.is_some() { 8787 } else { port };
    #[cfg(not(target_os = "linux"))]
    let probe_port = port;
    crate::update::configure(crate::update::InstallContext {
        base: base.to_owned(),
        web_root: root.clone(),
        port: probe_port,
        local_config: local.map(Path::to_path_buf),
        tray,
    });
    crate::update::start_scheduler();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for request in server.incoming_requests() {
                    respond(
                        request,
                        &root,
                        &[&host, &localhost],
                        &agent,
                        base,
                        &assets,
                        local,
                    );
                }
            });
        }
    });
    Ok(())
}

#[cfg(windows)]
pub(crate) fn panel_already_running(port: u16) -> bool {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_millis(300))
        .timeout(std::time::Duration::from_millis(800))
        .build();
    let Ok(response) = agent
        .get(&format!("http://127.0.0.1:{port}/api/host"))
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
        .take(4096)
        .read_to_string(&mut body)
        .is_ok()
        && serde_json::from_str::<Value>(&body)
            .ok()
            .is_some_and(|value| value.get("strategies").is_some())
}

#[cfg(windows)]
fn restart_needs_admin(local: Option<&Path>) -> bool {
    !crate::tray::is_elevated()
        && local
            .and_then(|path| fs::read_to_string(path).ok())
            .is_some_and(|raw| !config::is_proxy_config(&raw))
}

#[cfg(not(windows))]
fn restart_needs_admin(_local: Option<&Path>) -> bool {
    false
}

fn respond(
    mut request: Request,
    root: &Path,
    hosts: &[&str],
    agent: &ureq::Agent,
    base: &str,
    assets: &Mutex<HashMap<String, Asset>>,
    local: Option<&Path>,
) {
    let header = |name: &str| {
        request
            .headers()
            .iter()
            .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
            .map(|h| h.value.as_str())
    };
    if !header("Host").is_some_and(|host| hosts.contains(&host)) {
        send(request, 403, "text/plain", b"Forbidden".to_vec());
        return;
    }
    let path = request.url().to_owned();
    let path = path.split('?').next().unwrap_or(&path);
    if let Some(route) = path.strip_prefix("/api/") {
        let read = request.method() == &Method::Get;
        if !read && (request.method() != &Method::Post || header("X-TSUI") != Some("panel")) {
            send(
                request,
                403,
                "application/json",
                br#"{"error":"Forbidden"}"#.to_vec(),
            );
            return;
        }
        let result = if read {
            get(route, request.url(), agent, base, local)
        } else if route.starts_with("update/") || route.starts_with("kernel/") {
            let mut body = Vec::new();
            let parsed = request
                .as_reader()
                .take(32 * 1024 + 1)
                .read_to_end(&mut body)
                .ok()
                .filter(|_| body.len() <= 32 * 1024)
                .and_then(|_| serde_json::from_slice::<Value>(&body).ok());
            let Some(body) = parsed else {
                send(
                    request,
                    400,
                    "application/json; charset=utf-8",
                    json!({"error":"无效的请求内容"}).to_string().into_bytes(),
                );
                return;
            };
            #[cfg(any(windows, target_os = "linux"))]
            let (code, value) = if route.starts_with("kernel/") {
                let source = body["channel"].as_str().unwrap_or_default();
                let result = match route {
                    #[cfg(windows)]
                    "kernel/select" if local.is_some() => {
                        crate::tray::select_kernel(source).map(|()| json!({"ok":true}))
                    }
                    #[cfg(windows)]
                    "kernel/stop" if local.is_some() => lock_kernel_switch().and_then(|_guard| {
                        crate::tray::pilot_post("stop", &body)
                            .unwrap_or_else(|| Err("TsuLab 未被选中".into()))
                    }),
                    "kernel/check" => {
                        crate::kernel::check(source).map(|version| json!({"version":version}))
                    }
                    "kernel/download" if local.is_some() => {
                        crate::kernel::manage(source, base, crate::kernel::Action::Download)
                    }
                    "kernel/confirm" if local.is_some() => crate::kernel::manage(
                        source,
                        base,
                        crate::kernel::Action::Confirm {
                            from: body["from"].as_str().unwrap_or_default(),
                            tag: body["version"].as_str().unwrap_or_default(),
                            hash: body["hash"].as_str().unwrap_or_default(),
                        },
                    ),
                    "kernel/install" if local.is_some() => crate::kernel::install(
                        source,
                        body["version"].as_str().unwrap_or_default(),
                        base,
                    ),
                    _ => Err("仅受管客户端可切换内核".into()),
                };
                match result {
                    Ok(v) => (200, v),
                    Err(e) => (409, json!({"error":e})),
                }
            } else {
                post_update(route, &body)
            };
            #[cfg(not(any(windows, target_os = "linux")))]
            let (code, value) = post_update(route, &body);
            send(
                request,
                code,
                "application/json; charset=utf-8",
                value.to_string().into_bytes(),
            );
            return;
        } else if crate::update::writes_blocked() {
            send(
                request,
                423,
                "application/json; charset=utf-8",
                json!({"error":"项目更新进行中，请稍候完成或取消更新后再操作"})
                    .to_string()
                    .into_bytes(),
            );
            return;
        } else {
            let max_body = if route == "nodes/add" && local.is_some() {
                256 * 1024
            } else {
                32 * 1024
            };
            let mut body = Vec::new();
            let parsed = request
                .as_reader()
                .take(max_body as u64 + 1)
                .read_to_end(&mut body)
                .ok()
                .filter(|_| body.len() <= max_body)
                .and_then(|_| serde_json::from_slice::<Value>(&body).ok());
            match parsed {
                Some(body) => post(route, &body, agent, base, local),
                None => Err("无效的请求内容".into()),
            }
        };
        let (code, value) = match result {
            Ok(value) => (200, value),
            Err(error) => {
                let code = if read || error.starts_with("控制接口不可达") {
                    502
                } else {
                    400
                };
                (code, json!({"error":error}))
            }
        };
        send(
            request,
            code,
            "application/json; charset=utf-8",
            value.to_string().into_bytes(),
        );
        return;
    }
    if request.method() != &Method::Get {
        send(request, 405, "text/plain", Vec::new());
        return;
    }
    let file = Path::new(path.strip_prefix('/').unwrap_or(path));
    let file = if file.as_os_str().is_empty() {
        Path::new("index.html")
    } else {
        file
    };
    if file
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        send(request, 404, "text/plain", Vec::new());
        return;
    }
    let key = file.to_string_lossy().into_owned();
    let resolved = root
        .join(file)
        .canonicalize()
        .ok()
        .filter(|file| file.starts_with(root));
    let Some(resolved) = resolved else {
        assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
        send(request, 404, "text/plain", Vec::new());
        return;
    };
    let hit = {
        let cache = assets.lock().unwrap_or_else(|e| e.into_inner());
        cache.get(&key).and_then(|entry| {
            if entry.resolved != resolved {
                return None;
            }
            let meta = fs::metadata(&entry.resolved).ok()?;
            let stamp = (meta.len(), meta.modified().ok());
            (stamp == entry.stamp).then(|| (entry.mime, entry.data.clone()))
        })
    };
    if let Some((mime, data)) = hit {
        send(request, 200, mime, data);
        return;
    }
    assets
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    let mime = match resolved
        .extension()
        .and_then(|extension| extension.to_str())
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("json") => "application/json; charset=utf-8",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    match fs::read(&resolved) {
        Ok(data) => {
            if data.len() <= 4 * 1024 * 1024
                && let Ok(meta) = fs::metadata(&resolved)
            {
                let mut cache = assets.lock().unwrap_or_else(|e| e.into_inner());
                if cache.len() >= 64
                    && let Some(old) = cache.keys().next().cloned()
                {
                    cache.remove(&old);
                }
                cache.insert(
                    key,
                    Asset {
                        resolved,
                        stamp: (meta.len(), meta.modified().ok()),
                        mime,
                        data: data.clone(),
                    },
                );
            }
            send(request, 200, mime, data)
        }
        Err(_) => send(request, 404, "text/plain", Vec::new()),
    }
}

fn send(request: Request, status: u16, mime: &str, data: Vec<u8>) {
    let _ = request.respond(
        Response::from_data(data)
            .with_status_code(status)
            .with_header(Header::from_bytes("Content-Type", mime).unwrap())
            .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
            .with_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap())
            .with_header(Header::from_bytes("X-Frame-Options", "DENY").unwrap()),
    );
}

pub(crate) fn query(url: &str, key: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(hex);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn unreachable(error: &str) -> bool {
    error.starts_with("控制接口不可达")
}

fn local_or_control<T>(
    online: Result<T, String>,
    local: Option<&Path>,
    offline: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    match online {
        Err(error) if unreachable(&error) => match local {
            Some(path) if path.is_file() => offline(path),
            _ => Err(error),
        },
        other => other,
    }
}

fn needs_setup(path: &Path) -> bool {
    fs::read_to_string(path)
        .ok()
        .is_some_and(|raw| matches!(config::has_endpoints(&raw), Ok(false)))
}

#[derive(Clone)]
struct ApplyTask {
    from: String,
    phase: &'static str,
    start_at: Instant,
    error: Option<String>,
}

static WEB_WRITES: Mutex<()> = Mutex::new(());
static APPLY_TASK: Mutex<Option<ApplyTask>> = Mutex::new(None);

fn request_local_restart(local: Option<&Path>) -> Result<String, String> {
    let path = local.ok_or("当前面板无法从本机重新加载内核")?;
    let raw = fs::read_to_string(path).map_err(|_| "无法读取 yamabiko.toml")?;
    if !config::has_endpoints(&raw)? {
        return Err("尚未配置代理节点，请先在订阅页导入".into());
    }
    let mut current = APPLY_TASK.lock().expect("restart state");
    if let Some(task) = current.as_mut() {
        match task.phase {
            "queued" => {
                task.start_at = Instant::now() + Duration::from_millis(900);
                return Ok(task.from.clone());
            }
            "running" => return Ok(task.from.clone()),
            _ => {}
        }
    }
    let from = runtime_id();
    *current = Some(ApplyTask {
        from: from.clone(),
        phase: "queued",
        start_at: Instant::now() + Duration::from_millis(900),
        error: None,
    });
    std::thread::spawn(|| {
        let start_at = loop {
            let wait = {
                let _writes = WEB_WRITES.lock().expect("Web write lock");
                let mut current = APPLY_TASK.lock().expect("restart state");
                let task = current.as_mut().expect("queued restart");
                let wait = task.start_at.saturating_duration_since(Instant::now());
                if wait.is_zero() {
                    task.phase = "running";
                    break task.start_at;
                }
                wait
            };
            std::thread::sleep(wait);
        };
        let result = perform_restart();
        let mut current = APPLY_TASK.lock().expect("restart state");
        let Some(task) = current
            .as_mut()
            .filter(|task| task.start_at == start_at && task.phase == "running")
        else {
            return;
        };
        match result {
            #[cfg(windows)]
            Ok(()) => task.phase = "applied",
            #[cfg(not(windows))]
            Ok(()) => {}
            Err(error) => {
                #[cfg(windows)]
                let cancelled = error == crate::tray::CANCEL_MESSAGE;
                #[cfg(not(windows))]
                let cancelled = false;
                task.phase = if cancelled { "cancelled" } else { "failed" };
                task.error = Some(error);
            }
        }
    });
    Ok(from)
}

fn perform_restart() -> Result<(), String> {
    #[cfg(windows)]
    return crate::tray::restart_for_web();
    #[cfg(target_os = "linux")]
    {
        let status = std::process::Command::new("/bin/systemctl")
            .args(["--no-block", "restart", "tsu-gateway.service"])
            .status()
            .map_err(|err| format!("无法启动 Linux 网关：{err}"))?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| "systemd 未能接受网关重启请求".into())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    Err("当前平台不支持从面板启动内核".into())
}

#[cfg(target_os = "linux")]
fn gateway_failed() -> bool {
    std::process::Command::new("/bin/systemctl")
        .args(["is-failed", "--quiet", "tsu-gateway.service"])
        .status()
        .is_ok_and(|status| status.success())
}

fn apply_status(url: &str) -> Value {
    let from = query(url, "from");
    let task = APPLY_TASK.lock().expect("restart state").clone();
    if let Some(task) = task.filter(|task| from.as_ref().is_none_or(|id| id == &task.from)) {
        #[cfg(target_os = "linux")]
        if task.phase == "running" && task.start_at.elapsed() > Duration::from_secs(2) {
            let error = if gateway_failed() {
                Some("Linux 网关启动失败，请查看 tsu-gateway.service 日志")
            } else if task.start_at.elapsed() > Duration::from_secs(40) {
                Some("Linux 网关重启后，Web 面板仍连接旧内核。请检查 systemd 日志后重试")
            } else {
                None
            };
            if let Some(error) = error
                && let Some(current) = APPLY_TASK.lock().expect("restart state").as_mut()
                && current.start_at == task.start_at
                && current.phase == "running"
            {
                current.phase = "failed";
                current.error = Some(error.into());
                return json!({"from":current.from,"phase":current.phase,"error":current.error});
            }
        }
        return json!({"from":task.from,"phase":task.phase,"error":task.error});
    }
    #[cfg(target_os = "linux")]
    if from.is_some() && gateway_failed() {
        return json!({"from":from,"phase":"failed","error":"Linux 网关启动失败，请查看 tsu-gateway.service 日志"});
    }
    json!(null)
}

fn save_local_node_config(path: &Path, save: impl FnOnce() -> ResultJson) -> ResultJson {
    let first_setup = needs_setup(path);
    #[cfg(windows)]
    {
        let side = path.with_extension("tsui-nodes.toml");
        let original = fs::read(path).map_err(|_| "无法备份主配置")?;
        let previous = match fs::read(&side) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err("无法备份节点文件".into()),
        };
        let mut saved = save()?;
        let from = runtime_id();
        if let Err(error) = perform_restart() {
            fs::write(path, original).map_err(|_| "恢复主配置失败")?;
            match previous {
                Some(bytes) => fs::write(side, bytes),
                None if side.exists() => fs::remove_file(side),
                None => Ok(()),
            }
            .map_err(|_| "恢复节点文件失败")?;
            if !first_setup && error != crate::tray::CANCEL_MESSAGE && perform_restart().is_err() {
                return Err("原配置已恢复，内核恢复失败".into());
            }
            return Err(error);
        }
        saved["restart_from"] = json!(from);
        saved["starting"] = json!(first_setup);
        Ok(saved)
    }
    #[cfg(not(windows))]
    {
        let mut saved = save()?;
        if first_setup {
            match request_local_restart(Some(path)) {
                Ok(from) => {
                    saved["starting"] = json!(true);
                    saved["restart_from"] = json!(from);
                }
                Err(error) => saved["start_error"] = json!(error),
            }
        } else {
            return apply_saved(saved, Some(path));
        }
        Ok(saved)
    }
}

fn post_update(route: &str, body: &Value) -> (u16, Value) {
    match route {
        "update/check" => (200, crate::update::request_check()),
        "update/install" => {
            let Some(version) = body.get("version").and_then(Value::as_str) else {
                return (400, json!({"error":"缺少目标版本"}));
            };
            if let Err(error) = switch_idle() {
                return (409, json!({"error":error}));
            }
            match crate::update::start_install(version) {
                Ok((code, value)) => (code, value),
                Err((code, error)) => (code, json!({"error":error})),
            }
        }
        "update/cancel" => {
            let Some(task_id) = body.get("task_id").and_then(Value::as_str) else {
                return (400, json!({"error":"缺少任务编号"}));
            };
            match crate::update::cancel_install(task_id) {
                Ok(value) => (200, value),
                Err((code, error)) => (code, json!({"error":error})),
            }
        }
        _ => (404, json!({"error":"未知的更新接口"})),
    }
}

fn get(
    route: &str,
    url: &str,
    agent: &ureq::Agent,
    base: &str,
    local: Option<&Path>,
) -> ResultJson {
    #[cfg(any(windows, target_os = "linux"))]
    if route == "kernel" {
        #[cfg(windows)]
        if local.is_some() && query(url, "preview").as_deref() == Some("lab") {
            return crate::tray::pilot_preview();
        }
        let snapshot = crate::kernel::snapshot(base, local.is_some());
        #[cfg(windows)]
        if local.is_some()
            && let Some(pilot) = crate::tray::pilot_snapshot()
        {
            let mut result = snapshot.unwrap_or_else(|_| {
                json!({
                    "version":"","channel":null,"managed":true,"installed":{},
                    "arch":std::env::consts::ARCH,"os":"windows","busy":crate::kernel::busy(),
                })
            });
            if pilot["selected"] == true {
                result["running"] = if pilot["running"] == true {
                    json!("tsu-lab")
                } else {
                    Value::Null
                };
                result["selected"] = json!("tsu-lab");
            } else {
                result["running"] = result["channel"].clone();
                result["selected"] = result["channel"].clone();
            }
            result["pilot"] = pilot;
            return Ok(result);
        }
        return snapshot;
    }
    #[cfg(windows)]
    if route == "nodes"
        && local.is_some()
        && let Some(index) = query(url, "probe")
    {
        return crate::tray::pilot_probe(
            index.parse().map_err(|_| "无效节点")?,
            query(url, "id").as_deref(),
            query(url, "mode").as_deref(),
        );
    }
    #[cfg(windows)]
    if local.is_some()
        && matches!(
            route,
            "status"
                | "connections"
                | "fields"
                | "nodes"
                | "provider"
                | "preview"
                | "dns"
                | "logs"
                | "names"
        )
        && let Some(result) = crate::tray::pilot_get(route, url)
    {
        return result;
    }
    #[cfg(windows)]
    if route == "provider"
        && let Some(path) = local
    {
        return offline::provider(path);
    }
    if route == "update" {
        return Ok(crate::update::snapshot());
    }
    let readout = match route {
        "status" => Readout::Status,
        "connections" => Readout::Connections,
        "apply" => return Ok(apply_status(url)),
        "names" => Readout::Names,
        "fields" => Readout::Fields,
        "provider" => Readout::Provider,
        "nodes" => Readout::Nodes,
        "logs" => {
            let since = query(url, "since")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            return api::request(agent, base, Job::Logs(since)).1;
        }
        "preview" => {
            let addr = query(url, "addr").unwrap_or_default();
            let fields = api::request(agent, base, Job::Get(Readout::Fields)).1?;
            let status = api::request(agent, base, Job::Get(Readout::Status)).1?;
            let gateway_cn = cfg!(target_os = "linux").then_some(|| {
                crate::geo::load("geosite", "cn", "direct")
                    .map(|(rules, _)| rules)
                    .unwrap_or_else(|_| std::sync::Arc::new([]))
            });
            let preview = crate::preview::build(&addr, &fields, &status, gateway_cn)
                .map_err(str::to_owned)?;
            return Ok(json!({
                "address": preview.address,
                "rule": preview.rule,
                "target": preview.target,
                "group": preview.group,
                "configured": preview.configured,
                "running": preview.active,
                "dns": preview.dns,
                "caveat": preview.caveat,
                "lines": preview.lines,
                "row": preview.row,
            }));
        }
        "host" => {
            return Ok(json!({
                "gateway": std::env::var_os("TSU_HOST_DNS").is_some(),
                "gateway_mode": cfg!(target_os = "linux"),
                "strategies": home::strategies(),
                "local": local.is_some(),
                "restart_needs_admin": restart_needs_admin(local),
            }));
        }
        "devices" => {
            let mut devices: Vec<Value> = Vec::new();
            if let Ok(raw) = fs::read_to_string("/run/tsu/devices")
                && let Ok(map) = serde_json::from_str::<serde_json::Map<String, Value>>(&raw)
            {
                for (mac, ip) in map {
                    if let Some(ip) = ip.as_str() {
                        devices.push(json!({"ip": ip, "mac": mac}));
                    }
                }
            }
            devices.sort_by(|a, b| {
                a["ip"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b["ip"].as_str().unwrap_or(""))
            });
            return Ok(json!({
                "gateway": std::env::var_os("TSU_HOST_DNS").is_some(),
                "devices": devices,
            }));
        }
        "events" if std::env::var_os("TSU_HOST_DNS").is_some() => {
            let events = match fs::read_to_string("/run/tsu/events") {
                Ok(events) => events,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(_) => return Err("无法读取网关事件".into()),
            };
            let rows = events
                .lines()
                .rev()
                .take(100)
                .filter_map(|line| {
                    let (date, rest) = line.split_once(' ')?;
                    let (time, message) = rest.split_once(' ')?;
                    Some(json!({"time":format!("{date} {time}"),"text":message}))
                })
                .collect::<Vec<_>>();
            return Ok(json!(rows));
        }
        "events" => return Ok(json!([])),
        "dns" => return dns::run(dns::Task::Read),
        _ => return Err("未知的面板接口".into()),
    };
    if readout == Readout::Nodes
        && query(url, "list").as_deref() == Some("1")
        && let Some(path) = local
    {
        return offline::node_list(path);
    }
    let online = api::request(agent, base, Job::Get(readout)).1;
    if readout == Readout::Status
        && let Ok(mut status) = online
    {
        status["runtime"] = json!(runtime_id());
        return Ok(status);
    }
    if readout == Readout::Status
        && online.as_ref().is_err_and(|error| unreachable(error))
        && local.is_some_and(needs_setup)
    {
        return Ok(json!({"setup_required":true}));
    }
    if readout == Readout::Fields {
        let mut fields = online?;
        let meta = crate::groups::read_meta(local);
        fields["lane_labels"] = json!(meta.labels);
        fields["group_order"] = json!(meta.order);
        return Ok(fields);
    }
    if readout == Readout::Provider {
        return local_or_control(online, local, offline::provider);
    }
    if readout == Readout::Nodes {
        let probed = online.is_ok();
        let nodes = local_or_control(online, local, offline::node_list)?;
        return Ok(if query(url, "details").as_deref() == Some("1") {
            json!({"nodes": nodes, "probed": probed})
        } else {
            nodes
        });
    }
    online
}

fn text<'a>(body: &'a Value, key: &str) -> Result<&'a str, String> {
    body[key].as_str().ok_or_else(|| format!("无效参数 {key}"))
}

fn runtime_id() -> String {
    #[cfg(target_os = "linux")]
    if let Ok(namespace) = fs::read_link("/proc/self/ns/net") {
        return namespace.to_string_lossy().into_owned();
    }
    #[cfg(windows)]
    return format!("{}:{}", std::process::id(), crate::tray::kernel_restarts());
    #[cfg(not(windows))]
    std::process::id().to_string()
}

fn apply_saved(mut saved: Value, local: Option<&Path>) -> ResultJson {
    match request_local_restart(local) {
        Ok(from) => saved["restart_from"] = json!(from),
        Err(error) => saved["apply_error"] = json!(error),
    }
    Ok(saved)
}

fn finish_config_save(
    result: config::ConfigSave,
    local: Option<&Path>,
    allow_restart: bool,
) -> ResultJson {
    let restart = allow_restart && (result.restart_required || result.warning.is_some());
    let saved = json!({"ok":true,"note":result.report,"warning":result.warning});
    if restart {
        apply_saved(saved, local)
    } else {
        Ok(saved)
    }
}

fn check_restart_idle() -> Result<(), String> {
    if crate::update::writes_blocked() {
        return Err("项目更新进行中，请稍候完成或取消更新后再操作".into());
    }
    switch_idle()
}

#[cfg(windows)]
pub(crate) fn lock_kernel_switch() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    let guard = WEB_WRITES
        .try_lock()
        .map_err(|_| "面板正在保存配置，请稍后重试")?;
    check_restart_idle()?;
    Ok(guard)
}

/// 供项目更新在下载前和切换前检查内核重启冲突；不把更新自身算作冲突。
pub(crate) fn switch_idle() -> Result<(), String> {
    let current = APPLY_TASK.lock().expect("restart state");
    if current.as_ref().is_some_and(|task| task.phase == "running") {
        return Err("内核正在重新加载，请稍后提交".into());
    }
    if let Some(task) = current.as_ref().filter(|task| task.phase == "queued") {
        return Err(format!("内核配置变更正在排队（{}），请稍后重试", task.from));
    }
    Ok(())
}

pub(crate) fn field_edit(body: &Value) -> Result<Edit, String> {
    let field = field(text(body, "field")?).ok_or("不可编辑的配置项")?;
    let value = match &body["value"] {
        Value::Bool(value) => value.to_string(),
        Value::String(value) => value.clone(),
        _ => return Err("无效的配置值".into()),
    };
    Ok(Edit::Set(field, value))
}

pub(crate) fn display_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("请输入组名".into());
    }
    if name.chars().count() > 32 {
        return Err("组名限 1–32 个字符".into());
    }
    if name.chars().any(|ch| ch.is_control() || ch == ',') {
        return Err("组名不能包含逗号或换行".into());
    }
    Ok(name.to_owned())
}

pub(crate) fn valid_lane_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        && !matches!(id, "direct" | "proxy" | "block" | "reject" | "smart")
}

fn lane_names(
    agent: &ureq::Agent,
    base: &str,
    local: Option<&Path>,
) -> Result<Vec<String>, String> {
    if let Ok(fields) = api::request(agent, base, Job::Get(Readout::Fields)).1 {
        if let Some(lanes) = fields["lanes"].as_object() {
            return Ok(lanes.keys().cloned().collect());
        }
        if fields.get("supports_lanes").is_some() {
            return Ok(Vec::new());
        }
    }
    if let Some(path) = local
        && let Ok(raw) = fs::read_to_string(path)
        && let Ok(doc) = raw.parse::<toml_edit::DocumentMut>()
        && let Some(lanes) = doc.get("lanes").and_then(|item| item.as_table())
    {
        return Ok(lanes.iter().map(|(id, _)| id.to_owned()).collect());
    }
    Err("无法读取当前分流组".into())
}

pub(crate) fn check_group_name_free(
    name: &str,
    ignore_id: Option<&str>,
    lanes: &[String],
    meta: &crate::groups::LaneMeta,
) -> Result<(), String> {
    let lower = name.to_lowercase();
    if matches!(
        lower.as_str(),
        "direct" | "proxy" | "block" | "reject" | "smart" | "domestic"
    ) || crate::groups::id_for_label(name).is_some()
    {
        return Err("不能使用内置分流组或保留名称".into());
    }
    if lanes
        .iter()
        .any(|lane| Some(lane.as_str()) != ignore_id && lane.to_lowercase() == lower)
    {
        return Err("组名已存在".into());
    }
    if meta
        .labels
        .iter()
        .any(|(id, label)| Some(id.as_str()) != ignore_id && label.to_lowercase() == lower)
    {
        return Err("组名已存在".into());
    }
    Ok(())
}

fn create_group(body: &Value, agent: &ureq::Agent, base: &str, local: Option<&Path>) -> ResultJson {
    let raw = body["name"]
        .as_str()
        .or_else(|| body["id"].as_str())
        .ok_or("请输入组名")?;
    let name = display_name(raw)?;
    let lanes = lane_names(agent, base, local)?;
    let meta = crate::groups::read_meta(local);
    let simple = valid_lane_id(&name);
    let id = if simple {
        check_group_name_free(&name, None, &lanes, &meta)?;
        name.clone()
    } else {
        if local.is_none() {
            return Err("当前面板未连接本地配置，无法保存中文组名".into());
        }
        check_group_name_free(&name, None, &lanes, &meta)?;
        let mut number = 1usize;
        loop {
            let candidate = format!("g{number}");
            if valid_lane_id(&candidate)
                && !lanes
                    .iter()
                    .any(|lane| lane.eq_ignore_ascii_case(&candidate))
            {
                break candidate;
            }
            number += 1;
        }
    };
    let result = config::save_many(agent, base, &[Edit::Set(Field::Group, id.clone())])?;
    if !simple {
        let path = local.ok_or("当前面板未连接本地配置，无法保存中文组名")?;
        let mut next = meta;
        next.labels.insert(id.clone(), name.clone());
        if let Err(error) = crate::groups::write_meta(path, &next) {
            return Err(format!("分流组 {id} 已创建，但名称保存失败：{error}"));
        }
    }
    let mut saved = finish_config_save(result, local, true)?;
    saved["id"] = json!(id);
    saved["name"] = json!(name);
    Ok(saved)
}

fn rename_group(body: &Value, agent: &ureq::Agent, base: &str, local: Option<&Path>) -> ResultJson {
    let path = local.ok_or("当前面板未连接本地配置，无法保存分流组名称")?;
    rename_local_group(path, body, &lane_names(agent, base, local)?)
}

pub(crate) fn rename_local_group(path: &Path, body: &Value, lanes: &[String]) -> ResultJson {
    let id = text(body, "id")?.trim();
    if id.is_empty() {
        return Err("缺少分流组".into());
    }
    if crate::groups::is_builtin(id)
        || matches!(
            id,
            "direct" | "proxy" | "block" | "reject" | "smart" | "domestic"
        )
    {
        return Err("内置分流组不能重命名".into());
    }
    let name = display_name(text(body, "name")?)?;
    if !lanes.iter().any(|lane| lane == id) {
        return Err("分流组不存在，请刷新重试".into());
    }
    let mut meta = crate::groups::read_meta(Some(path));
    check_group_name_free(&name, Some(id), lanes, &meta)?;
    if name == id {
        meta.labels.remove(id);
    } else {
        meta.labels.insert(id.to_owned(), name.clone());
    }
    crate::groups::write_meta(path, &meta)?;
    Ok(json!({"ok":true,"id":id,"name":name}))
}

fn post(
    route: &str,
    body: &Value,
    agent: &ureq::Agent,
    base: &str,
    local: Option<&Path>,
) -> ResultJson {
    #[cfg(windows)]
    if local.is_some() && crate::tray::pilot_selected() {
        let _guard = lock_kernel_switch()?;
        if let Some(result) = crate::tray::pilot_post(route, body) {
            return result;
        }
    }
    match route {
        "switch" => {
            let exit = text(body, "exit")?.to_owned();
            let job = match body["lane"].as_str() {
                Some(lane) => Job::SwitchLane(lane.into(), exit),
                None => Job::Switch(exit),
            };
            let _guard = WEB_WRITES.lock().expect("Web write lock");
            check_restart_idle()?;
            let saved = api::request(agent, base, job).1?;
            if saved["restart"] == true && local.is_some() {
                return apply_saved(saved, local);
            }
            return Ok(saved);
        }
        "subscribe" => {
            let url = text(body, "url")?.to_owned();
            let _guard = WEB_WRITES.lock().expect("Web write lock");
            check_restart_idle()?;
            #[cfg(windows)]
            if let Some(path) = local {
                return save_local_node_config(path, || offline::subscribe(path, Some(&url)));
            }
            let online = api::request(agent, base, Job::Subscribe(url.clone())).1;
            if online.as_ref().is_err_and(|error| unreachable(error)) {
                return local_or_control(online, local, |path| {
                    save_local_node_config(path, || offline::subscribe(path, Some(url.as_str())))
                });
            }
            return apply_saved(online?, local);
        }
        "dns/test" => {
            return dns::run(dns::Task::Test(text(body, "domain")?.into()));
        }
        _ => {}
    }
    let _guard = WEB_WRITES.lock().expect("Web write lock");
    if !matches!(route, "restart" | "strategy") {
        check_restart_idle()?;
    }
    match route {
        "subscribe/remove" => {
            let path = local.ok_or("当前面板未连接本地 yamabiko.toml，无法删除订阅")?;
            if !path.is_file() {
                return Err("找不到 yamabiko.toml".into());
            }
            return save_local_node_config(path, || offline::remove_subscription(path));
        }
        "nodes/add" => {
            let path = local.ok_or("当前面板未连接本地 yamabiko.toml，无法添加节点")?;
            if !path.is_file() {
                return Err("找不到 yamabiko.toml".into());
            }
            let uri = text(body, "uri")?;
            return save_local_node_config(path, || offline::add_node(path, uri));
        }
        "nodes/remove" => {
            let path = local.ok_or("当前面板未连接本地 yamabiko.toml，无法删除节点")?;
            if !path.is_file() {
                return Err("找不到 yamabiko.toml".into());
            }
            let name = text(body, "name")?;
            return save_local_node_config(path, || offline::remove_node(path, name));
        }
        "groups/defaults" | "groups/refresh" => {
            let path = local
                .filter(|_| cfg!(windows))
                .ok_or("仅 Windows 托盘模式支持管理默认规则源")?;
            if route == "groups/defaults" {
                let mut saved = offline::install_default_rules(path)?;
                match config::save_many(agent, base, &[Edit::ReloadNames]) {
                    Ok(result) if result.warning.is_none() => return Ok(saved),
                    Ok(result) => saved["warning"] = json!(result.warning),
                    Err(error) => saved["warning"] = json!(error),
                }
                return apply_saved(saved, local);
            }
            offline::expire_default_rule_cache(path)?;
            let result = config::save_many(agent, base, &[Edit::ReloadNames])?;
            return finish_config_save(result, local, false);
        }
        "restart" => {
            let from = request_local_restart(local)?;
            return Ok(json!({"ok":true,"restart_from":from}));
        }
        "strategy" => {
            let mode = match text(body, "mode")? {
                "manual" => 0,
                "auto" => 1,
                "failover" => 2,
                _ => return Err("无效的选点策略".into()),
            };
            home::save_strategy(text(body, "lane")?, mode)?;
            return Ok(json!({"ok":true}));
        }
        "dns/save" => {
            let saved = dns::run(dns::Task::Save(text(body, "addr")?.into()))?;
            return apply_saved(saved, local);
        }
        "fields" => {
            let fields = body["fields"].as_array().ok_or("无效的配置列表")?;
            if fields.is_empty() || fields.len() > 64 {
                return Err("无效的配置项数量".into());
            }
            let edits = fields
                .iter()
                .map(field_edit)
                .collect::<Result<Vec<_>, _>>()?;
            let result = config::save_many(agent, base, &edits)?;
            return finish_config_save(result, local, true);
        }
        "group" => return create_group(body, agent, base, local),
        "groups/rename" => return rename_group(body, agent, base, local),
        "groups/order" => {
            let order = body["order"].as_array().ok_or("无效的分流组顺序")?;
            let order = order
                .iter()
                .map(|value| value.as_str().map(str::to_owned).ok_or("无效的分流组 ID"))
                .collect::<Result<Vec<_>, _>>()?;
            let result = config::save_many(agent, base, &[Edit::ReorderGroups(order.clone())])?;
            if let Some(path) = local {
                let mut meta = crate::groups::read_meta(Some(path));
                meta.order = order;
                crate::groups::write_meta(path, &meta)?;
            }
            return finish_config_save(result, local, true);
        }
        "rule" => {
            let spec = text(body, "spec")?.to_owned();
            let labels = crate::groups::read_meta(local).labels;
            let result = config::save_many_with_labels(
                agent,
                base,
                &[Edit::Set(Field::Rule, spec)],
                &labels,
            )?;
            return finish_config_save(result, local, true);
        }
        _ => {}
    }
    let edit = match route {
        "field" => field_edit(body)?,
        "mode" => Edit::Mode(match text(body, "mode")? {
            "off" => 0,
            "rule" => 1,
            "global" => 2,
            _ => return Err("无效的运行模式".into()),
        }),
        "entry" => Edit::Set(entry_field(body)?, text(body, "value")?.into()),
        "entry/remove" => Edit::Remove(entry_field(body)?, text(body, "value")?.into()),
        "reload" => Edit::ReloadNames,
        _ => return Err("未知的面板操作".into()),
    };
    let result = config::save_many(agent, base, &[edit])?;
    finish_config_save(result, local, route != "reload")
}

pub(crate) fn entry_field(body: &Value) -> Result<Field, String> {
    match text(body, "kind")? {
        "direct" => Ok(Field::Direct),
        "app" => Ok(Field::App),
        "rule" => Ok(Field::Rule),
        _ => Err("无效的规则类型".into()),
    }
}

fn field(name: &str) -> Option<Field> {
    use Field::*;
    Some(match name {
        "mtu" => Mtu,
        "tun_mtu" => TunMtu,
        "china_direct" => China,
        "fec_enabled" => Fec,
        "gateway_enabled" => Gateway,
        "apps_enabled" => Apps,
        "dns" => Dns,
        "transport" => Transport,
        "tcp_sni" => TcpSni,
        "tcp_insecure" => TcpInsecure,
        "max_rate" => MaxRate,
        "socks_listen" => SocksListen,
        "window" => Window,
        "policy" => Policy,
        "calibrate" => Calibrate,
        "pmtu" => Pmtu,
        "keepalive" => Keepalive,
        "hop" => Hop,
        "reorder" => Reorder,
        "reorder_hold" => ReorderHold,
        "reorder_depth" => ReorderDepth,
        "conn_window" => ConnWindow,
        "paths" => Paths,
        "fec_gen" => FecGen,
        "fec_min" => FecMin,
        "fec_target" => FecTarget,
        "fec_harq" => FecHarq,
        "cc_enabled" => CcEnabled,
        "cc_compete" => CcCompete,
        "obfs_enabled" => ObfsEnabled,
        "obfs_prefix" => ObfsPrefix,
        "look" => Look,
        "look_name" => LookName,
        "tun_addr" => TunAddr,
        "tun" => TunName,
        "domestic" => Domestic,
        "route_ipv6" => RouteIpv6,
        "route_split" => RouteSplit,
        "route_refresh" => RouteRefresh,
        "names_enabled" => NamesEnabled,
        "names_auto" => NamesAuto,
        "names_remember" => NamesRemember,
        "names_domestic" => NamesDomestic,
        "names_probe" => NamesProbe,
        "names_subnet" => NamesSubnet,
        "names_serve_stale" => NamesServeStale,
        "streams_tcp" => StreamsTcp,
        "streams_udp" => StreamsUdp,
        "apps_smart_dns" => AppsSmartDns,
        "control" => Control,
        "metrics" => Metrics,
        "socks_allow" => SocksAllow,
        "socks_no_key" => SocksNoKey,
        "verbose" => Verbose,
        _ => return None,
    })
}
