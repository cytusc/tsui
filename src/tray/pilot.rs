use super::{
    Shared,
    lab_process::{self, Plan, Process},
};
use crate::{
    lab::{self, Selection},
    offline,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

pub(super) struct Pilot {
    pub(super) selected: Selection,
    process: Option<Process>,
    error: Option<String>,
}

impl Pilot {
    pub(super) fn new(config: Option<&Path>) -> Self {
        Self {
            selected: lab_process::load(config),
            process: None,
            error: None,
        }
    }

    pub(super) fn stop(&mut self) -> Result<bool, String> {
        if let Some(process) = self.process.as_mut() {
            process.stop()?;
            self.process = None;
            return Ok(true);
        }
        Ok(false)
    }

    fn online(&mut self) -> Option<&Process> {
        if let Some(exit) = self
            .process
            .as_mut()
            .and_then(|p| p.child.try_wait().ok().flatten())
        {
            self.error = Some(format!("TsuLab 已退出（退出状态 {exit}）"));
            self.process = None;
        }
        self.process.as_ref().filter(|p| p.online())
    }

    pub(super) fn is_online(&mut self) -> bool {
        self.online().is_some()
    }

    fn previous(&mut self) -> Option<Plan> {
        self.online().map(|p| p.plan.clone())
    }

    fn restore(&mut self, previous: Option<Plan>, shared: &Shared, error: String) -> String {
        self.error = Some(error.clone());
        let Some(plan) = previous else { return error };
        match plan.launch(&exe(shared)) {
            Ok(process) => {
                self.process = Some(process);
                format!("{error}，已恢复先前运行的 TsuLab")
            }
            Err(restore) => {
                let error = format!("{error}，TsuLab 恢复失败：{restore}");
                self.error = Some(error.clone());
                error
            }
        }
    }
}

pub(super) fn exe(shared: &Shared) -> PathBuf {
    shared.exe.with_file_name("tsu-lab.exe")
}

fn config(shared: &Shared) -> Result<&Path, String> {
    shared
        .config
        .as_deref()
        .ok_or_else(|| "找不到本地节点配置".into())
}

fn plan(shared: &Shared, active: &str) -> Result<Plan, String> {
    Plan::prepare(
        &exe(shared),
        &offline::managed_source(config(shared)?)?,
        active,
    )
}

pub(super) fn selected(shared: &Shared) -> bool {
    shared.pilot.lock().expect("pilot state").selected.lab()
}

pub(super) fn legacy_version(shared: &Shared) -> Option<String> {
    let state = shared.pilot.lock().expect("pilot state");
    (state.selected.lab() && !state.selected.legacy_version.is_empty())
        .then(|| state.selected.legacy_version.clone())
}

fn save(shared: &Shared, selection: &Selection) -> Result<(), String> {
    lab_process::save(config(shared)?, selection)
}

pub(super) fn auto_start(shared: &Shared) -> Result<(), String> {
    let mut state = shared.pilot.lock().expect("pilot state");
    let result = (|| {
        if std::net::TcpListener::bind(legacy_address(shared)?).is_err() {
            return Err("Yamabiko 控制地址已有实例，请先关闭该实例".into());
        }
        let process = plan(shared, &state.selected.active)?.launch(&exe(shared))?;
        state.process = Some(process);
        Ok(())
    })();
    state.error = result.as_ref().err().cloned();
    result
}

pub(super) fn activate(shared: &Shared) -> Result<(), String> {
    let _ = config(shared)?;
    if selected(shared) {
        if shared.pilot.lock().expect("pilot state").online().is_some() {
            return Ok(());
        }
        return auto_start(shared);
    }
    let legacy_listening = std::net::TcpListener::bind(legacy_address(shared)?).is_err();
    if legacy_listening && super::probe_tun(&shared.base) {
        return Err("请先关闭 TUN 并将配置设为代理模式，再切换至 TsuLab".into());
    }
    let mut selection = shared.pilot.lock().expect("pilot state").selected.clone();
    let attempt = (|| {
        let plan = plan(shared, &selection.active)?;
        let live_version = if legacy_listening {
            lab_process::read(super::probe_agent(), &shared.base, "status")
                .ok()
                .and_then(|status| status["version"].as_str().map(str::to_owned))
        } else {
            None
        };
        let legacy_version = live_version.unwrap_or_else(|| {
            shared
                .core
                .as_deref()
                .and_then(|path| fs::read_to_string(path.with_file_name("yamabiko.version")).ok())
                .map(|tag| tag.trim().to_owned())
                .unwrap_or_default()
        });
        let was_running = stop_legacy(shared)?;
        if legacy_listening && !was_running {
            return Err("Yamabiko 控制地址已由其他实例占用，请先关闭该实例".into());
        }
        selection.kernel = lab::ID.to_owned();
        selection.legacy_version = legacy_version;
        selection.active = plan.selection_key(&plan.active);
        let result = plan.launch(&exe(shared)).and_then(|mut process| {
            if let Err(error) = save(shared, &selection) {
                let _ = process.stop();
                return Err(error);
            }
            Ok(process)
        });
        match result {
            Ok(process) => {
                let mut state = shared.pilot.lock().expect("pilot state");
                state.selected = selection;
                state.process = Some(process);
                Ok(())
            }
            Err(error) if was_running => match start_legacy(shared) {
                Ok(()) => Err(format!("{error}，已恢复切换前运行的 Yamabiko")),
                Err(restore) => {
                    let cleanup = stop_legacy(shared).err();
                    Err(format!(
                        "{error}，原 Yamabiko 恢复失败：{restore}{}",
                        cleanup.map_or_else(String::new, |stop| format!("，{stop}"))
                    ))
                }
            },
            Err(error) => Err(error),
        }
    })();
    shared.pilot.lock().expect("pilot state").error = attempt.as_ref().err().cloned();
    attempt
}

fn legacy_address(shared: &Shared) -> Result<std::net::SocketAddr, String> {
    shared
        .base
        .strip_prefix("http://")
        .unwrap_or(&shared.base)
        .parse()
        .map_err(|_| "Yamabiko 控制地址无效".into())
}

fn start_legacy(shared: &Shared) -> Result<(), String> {
    legacy_address(shared)?;
    let core = shared.core.as_deref().ok_or("找不到 yamabiko.exe")?;
    let mut slot = shared.kernel.lock().expect("kernel process");
    if slot.as_ref().is_some_and(|p| !super::child_exited(p, 0)) {
        return Err("已有由 TSUI 管理的 Yamabiko 进程".into());
    }
    *slot = Some(super::start_detached(core, config(shared)?)?);
    super::wait_online(
        &shared.base,
        config(shared)?,
        slot.as_ref().expect("new Yamabiko child"),
        std::time::Duration::from_secs(8),
    )
}

fn stop_legacy(shared: &Shared) -> Result<bool, String> {
    let address = legacy_address(shared)?;
    let mut slot = shared.kernel.lock().expect("kernel process");
    if let Some(child) = slot.as_mut()
        && !super::child_exited(child, 0)
        && !lab_process::owns_listener(child, address)
    {
        let _ = child.kill();
        if !super::child_exited(child, 1500) {
            return Err("无法回收 TSUI 创建的 Yamabiko 进程".into());
        }
        *slot = None;
        return Ok(true);
    }
    super::stop_child(&mut slot, &shared.base, shared.config.as_deref())
}

fn preflight_legacy(shared: &Shared) -> Result<(), String> {
    let raw = super::read_kernel_config(config(shared)?)?;
    if !crate::config::has_endpoints(&raw)? || !crate::config::is_proxy_config(&raw) {
        return Err("切回前请确认原 Yamabiko 配置仍为有效的代理模式".into());
    }
    let _port = std::net::TcpListener::bind(legacy_address(shared)?)
        .map_err(|_| "Yamabiko 控制地址不可用或已被占用")?;
    Ok(())
}

pub(super) fn resume_legacy(shared: &Shared, target: &str) -> Result<(), String> {
    preflight_legacy(shared)?;
    if !shared.core.as_deref().is_some_and(Path::is_file) {
        return Err("原 Yamabiko 可执行文件缺失".into());
    }
    let mut state = shared.pilot.lock().expect("pilot state");
    let previous = state.previous();
    let mut selection = state.selected.clone();
    selection.kernel = target.into();
    state.stop()?;
    let start = start_legacy(shared).and_then(|_| {
        let version =
            super::kernel_status_version(&shared.base).ok_or("无法确认 Yamabiko 运行版本")?;
        if crate::kernel::channel(&version)? != target {
            return Err("当前 Yamabiko 文件与所选渠道不匹配".into());
        }
        save(shared, &selection)
    });
    if let Err(error) = start {
        if let Err(stop) = stop_legacy(shared) {
            return Err(format!("{error}，清理 Yamabiko 失败：{stop}"));
        }
        return Err(state.restore(previous, shared, error));
    }
    state.selected = selection;
    state.error = None;
    Ok(())
}

pub(super) fn switch_cached(shared: &Shared, core: &Path, tag: &str) -> Result<(), String> {
    preflight_legacy(shared)?;
    let mut state = shared.pilot.lock().expect("pilot state");
    let previous = state.previous();
    let mut selection = state.selected.clone();
    selection.kernel = crate::kernel::channel(tag)?.into();
    state.stop()?;
    let result = crate::kernel::windows_switch_from_pilot(
        core,
        &shared.base,
        tag,
        || stop_legacy(shared).map(|_| ()),
        || start_legacy(shared),
        || save(shared, &selection),
    );
    if let Err(error) = result {
        if !core.with_extension("previous").exists() && super::kernel_fields(&shared.base).is_none()
        {
            return Err(state.restore(previous, shared, error));
        }
        if !lab_process::load(shared.config.as_deref()).lab() {
            state.selected = selection;
        }
        state.error = Some(error.clone());
        return Err(error);
    }
    state.selected = selection;
    state.error = None;
    Ok(())
}

pub(super) fn restart(shared: &Shared) -> Result<(), String> {
    let mut state = shared.pilot.lock().expect("pilot state");
    let previous = state.previous();
    let next = plan(shared, &state.selected.active)?;
    state.stop()?;
    match next.launch(&exe(shared)) {
        Ok(process) => {
            state.process = Some(process);
            state.error = None;
            Ok(())
        }
        Err(error) => Err(state.restore(previous, shared, error)),
    }
}

pub(super) fn snapshot(shared: &Shared) -> Value {
    let path = exe(shared);
    let installed = path.is_file();
    let version = installed.then(|| lab_process::version(&path)).transpose();
    let mut state = shared.pilot.lock().expect("pilot state");
    let running = state.online().map(|p| p.plan.version.clone());
    json!({"id":lab::ID,"selected":state.selected.lab(),"running":running.is_some(),
        "running_version":running,"installed":installed,"version":version.as_ref().ok().and_then(|v| v.as_ref()),
        "mode":"proxy","error":state.error.as_ref().or_else(|| version.as_ref().err()),
        "legacy_version":state.selected.legacy_version,
        "capabilities":{"http_connect":true,"socks5":true,"tcp_targets":true,"udp_targets":false,"tun":false,"system_proxy":false,"gateway":false,"rules":false,"logs":false}})
}

pub(super) fn probe(shared: &Shared, index: usize, id: Option<&str>) -> Result<Value, String> {
    let (base, pid) = {
        let mut state = shared.pilot.lock().expect("pilot state");
        let process = state.online().ok_or("TsuLab 未运行")?;
        let node = process
            .plan
            .nodes
            .iter()
            .filter(|n| n["supported"] == true)
            .nth(index)
            .ok_or("节点不存在")?;
        if id.is_some_and(|key| node["id"] != key) {
            return Err("节点已变化".into());
        }
        (process.base.clone(), process.child.id())
    };
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout(std::time::Duration::from_secs(4))
        .build();
    let result = lab_process::read(&agent, &base, &format!("probe?index={index}"))?;
    if !shared
        .pilot
        .lock()
        .expect("pilot state")
        .online()
        .is_some_and(|p| p.child.id() == pid)
    {
        return Err("内核已更换".into());
    }
    Ok(result)
}

pub(super) fn get(shared: &Shared, route: &str, details: bool) -> Option<Result<Value, String>> {
    let mut state = shared.pilot.lock().expect("pilot state");
    if !state.selected.lab() {
        return None;
    }
    Some((|| {
        if route == "provider" {
            return offline::provider(config(shared)?);
        }
        if !matches!(
            route,
            "status" | "connections" | "fields" | "nodes" | "names" | "logs" | "preview" | "dns"
        ) {
            return Err("未知的 TsuLab 面板接口".into());
        }
        if route == "nodes" && state.online().is_none() {
            return offline::node_list(config(shared)?);
        }
        let Some(process) = state.online() else {
            return if route == "status" {
                Ok(
                    json!({"kernel":lab::ID,"runtime":"tsu-lab:offline","offline":true,"error":state.error}),
                )
            } else {
                Err("TsuLab 未运行".into())
            };
        };
        let agent = lab_process::agent();
        match route {
            "status" => {
                let mut status = lab_process::read(&agent, &process.base, "status")?;
                status["runtime"] = json!(format!("tsu-lab:{}", process.child.id()));
                status["kernel"] = json!(lab::ID);
                Ok(status)
            }
            "connections" => lab_process::read(&agent, &process.base, "connections"),
            "fields" => lab_process::read(&agent, &process.base, "config/fields"),
            "nodes" if details => Ok(json!({"nodes":process.plan.nodes,"probed":false})),
            "nodes" => Ok(json!(process.plan.nodes)),
            _ => Err("当前能力未纳入 TsuLab 试点".into()),
        }
    })())
}

pub(super) fn post(shared: &Shared, route: &str, body: &Value) -> Result<Value, String> {
    if route == "restart" {
        restart(shared)?;
        return Ok(json!({"ok":true}));
    }
    let mut state = shared.pilot.lock().expect("pilot state");
    match route {
        "switch" if body["lane"].is_null() => {
            let name = body["exit"].as_str().ok_or("没有指定 TsuLab 节点")?;
            let mut selection = state.selected.clone();
            let process = state.online().ok_or("TsuLab 未运行")?;
            if !process.plan.nodes.iter().any(|node| {
                node["supported"] == true
                    && node["name"] == name
                    && (body["id"].is_null() || node["id"] == body["id"])
            }) {
                return Err("该节点未纳入 TsuLab 试点".into());
            }
            process.switch(name)?;
            selection.active = process.plan.selection_key(name);
            if let Err(error) = save(shared, &selection) {
                if process.switch(&process.plan.active).is_err() {
                    return Err(format!("{error}，无法恢复原节点，请刷新运行状态"));
                }
                return Err(error);
            }
            if let Some(process) = state.process.as_mut() {
                process.plan.set_active(name);
            }
            state.selected = selection;
            Ok(json!({"restart":false}))
        }
        "subscribe" | "nodes/add" => {
            let config = config(shared)?;
            let original = offline::managed_source(config)?;
            let candidate = config.with_extension(format!("tsu-lab.{}.staged", std::process::id()));
            use std::io::Write;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
                .map_err(|_| "无法暂存节点配置")?;
            let written = file.write_all(original.as_bytes());
            drop(file);
            let result = (|| {
                written.map_err(|_| "无法暂存节点配置")?;
                let changed = if route == "subscribe" {
                    offline::subscribe(
                        &candidate,
                        Some(body["url"].as_str().ok_or("缺少订阅地址")?),
                    )?
                } else {
                    offline::add_node(&candidate, body["uri"].as_str().ok_or("缺少节点链接")?)?
                };
                let next = Plan::prepare(
                    &exe(shared),
                    &super::read_kernel_config(&candidate)?,
                    &state.selected.active,
                )?;
                let previous = state.previous();
                let publish = || {
                    if !offline::managed_source(config).is_ok_and(|now| now == original)
                        || offline::publish_nodes(config, &candidate).is_err()
                    {
                        return Err("源配置已变化或无法保存，请重试".to_owned());
                    }
                    Ok(())
                };
                if previous.is_none() {
                    publish()?;
                    return Ok(changed);
                }
                state.stop()?;
                let result = next.launch(&exe(shared)).and_then(|mut process| {
                    if let Err(error) = publish() {
                        process.stop()?;
                        return Err(error);
                    }
                    Ok(process)
                });
                match result {
                    Ok(process) => {
                        state.process = Some(process);
                        state.error = None;
                        Ok(changed)
                    }
                    Err(error) => Err(state.restore(previous, shared, error)),
                }
            })();
            let _ = fs::remove_file(candidate);
            result
        }
        _ => Err("当前能力未纳入 TsuLab 试点，请切回 Yamabiko 后操作".into()),
    }
}

pub(super) fn operation<T>(
    shared: &Shared,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    if shared.busy.swap(true, Ordering::SeqCst) {
        return Err("内核正在操作中，请稍候重试".into());
    }
    let result = f();
    super::finish_kernel_action(shared, Ok(()), false);
    result
}
