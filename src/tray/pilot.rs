use super::{
    Shared,
    lab_process::{self, Plan, Process},
};
use crate::{
    config::{self, Edit, Field},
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
            // Keep the Job alive while the network helper handles kernel EOF.
            // stop() verifies release before a subsequent switch.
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

pub(super) fn running_mode(shared: &Shared) -> Option<(bool, bool)> {
    let mut state = shared.pilot.lock().expect("pilot state");
    let process = state.online()?;
    let status = lab_process::read(&lab_process::agent(), &process.base, "status").ok()?;
    Some((process.plan.tun(), status["udp_targets"] == true))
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
        state.stop()?;
        let process = plan(shared, &state.selected.active)?.launch(&exe(shared))?;
        state.process = Some(process);
        Ok(())
    })();
    state.error = result.as_ref().err().cloned();
    result
}

pub(super) fn tun_available(path: &Path) -> Result<(), String> {
    let mut issues = Vec::new();
    if !super::is_elevated() {
        issues.push("受管 TUN 需要管理员权限");
    }
    if !path.is_file() {
        issues.push("请将 tsu-lab.exe 放在 TSUI 程序同目录");
    }
    if !path.with_file_name("wintun.dll").is_file() {
        issues.push("TsuLab 同目录缺少 wintun.dll");
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues.join("；"))
    }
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

    let mut selection = shared.pilot.lock().expect("pilot state").selected.clone();
    let attempt = (|| {
        let fields = legacy_listening
            .then(|| super::kernel_fields(&shared.base))
            .flatten();
        if legacy_listening && fields.is_none() {
            return Err("无法确认原内核运行模式，保持现状".into());
        }
        let active = fields
            .as_ref()
            .and_then(|v| v["active"].as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&selection.active);
        let plan = plan(shared, active)?;
        if fields
            .as_ref()
            .is_some_and(|v| super::is_tun(v) != plan.tun())
        {
            return Err("当前内核与配置文件模式不一致，保持现状".into());
        }
        let live_version = legacy_listening
            .then(|| super::kernel_status_version(&shared.base))
            .flatten();
        if legacy_listening && live_version.is_none() {
            return Err("无法确认原内核版本，保持现状".into());
        }
        let legacy_version = live_version.unwrap_or_else(|| {
            shared
                .core
                .as_deref()
                .and_then(|path| fs::read_to_string(path.with_file_name("yamabiko.version")).ok())
                .map(|tag| tag.trim().to_owned())
                .unwrap_or_default()
        });
        let plan_tun = plan.tun();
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
            Err(error) if was_running => {
                if plan_tun {
                    lab_process::verify_released(&exe(shared))
                        .map_err(|cleanup| format!("{error}，{cleanup}"))?;
                }
                match start_legacy(shared).and_then(|_| {
                    let version =
                        super::kernel_status_version(&shared.base).ok_or("无法确认恢复后的版本")?;
                    let fields =
                        super::kernel_fields(&shared.base).ok_or("无法确认恢复后的模式")?;
                    verify_restore(
                        &selection.legacy_version,
                        plan_tun,
                        &version,
                        super::is_tun(&fields),
                    )
                }) {
                    Ok(()) => Err(format!("{error}，已恢复切换前运行的 Yamabiko")),
                    Err(restore) => {
                        let cleanup = stop_legacy(shared).err();
                        Err(format!(
                            "{error}，原 Yamabiko 恢复失败：{restore}{}",
                            cleanup.map_or_else(String::new, |stop| format!("，{stop}"))
                        ))
                    }
                }
            }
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

fn verify_restore(
    expected: &str,
    tun: bool,
    version: &str,
    actual_tun: bool,
) -> Result<(), String> {
    if version != expected || actual_tun != tun {
        return Err("恢复后版本或运行模式与切换前不一致".into());
    }
    Ok(())
}

#[test]
fn managed_tun_restore_checks_actual_kernel() {
    assert!(verify_restore("custom", true, "official", true).is_err());
    assert!(verify_restore("custom", true, "custom", false).is_err());
    assert!(verify_restore("custom", true, "custom", true).is_ok());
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
    if !crate::config::has_endpoints(&raw)? {
        return Err("原 Yamabiko 配置缺少节点".into());
    }
    if !crate::config::is_proxy_config(&raw) && !super::is_elevated() {
        return Err("恢复 Yamabiko TUN 需要管理员权限，当前内核保持不变".into());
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

fn publish_selection(
    previous: &Selection,
    next: &Selection,
    mut persist: impl FnMut(&Selection) -> Result<(), String>,
    publish: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let changed = previous.active != next.active;
    if changed {
        persist(next)?;
    }
    if let Err(error) = publish() {
        if changed && let Err(restore) = persist(previous) {
            return Err(format!("{error}，恢复节点选择失败：{restore}"));
        }
        return Err(error);
    }
    Ok(())
}

fn active_stale(error: &str) -> bool {
    matches!(
        error,
        "所选节点已变化，请重新选择" | "TsuLab 当前节点已不可用，请重新选择节点"
    )
}

pub(super) fn restart(shared: &Shared) -> Result<(), String> {
    let mut state = shared.pilot.lock().expect("pilot state");
    let previous = state.previous();
    let next = match plan(shared, &state.selected.active) {
        Ok(next) => next,
        Err(error) if active_stale(&error) => {
            // 旧节点身份失效时显式回退直连，不自动选择其他代理。
            plan(shared, "direct")?
        }
        Err(error) => return Err(error),
    };
    let mut selection = state.selected.clone();
    selection.active = next.selection_key(&next.active);
    state.stop()?;
    let result = next.launch(&exe(shared)).and_then(|mut process| {
        if let Err(error) = save(shared, &selection) {
            process.stop()?;
            return Err(error);
        }
        Ok(process)
    });
    match result {
        Ok(process) => {
            state.process = Some(process);
            state.selected = selection;
            state.error = None;
            Ok(())
        }
        Err(error) => Err(state.restore(previous, shared, error)),
    }
}

pub(super) fn configured_mode(shared: &Shared) -> Result<&'static str, String> {
    let doc = offline::managed_source(config(shared)?)?
        .parse()
        .map_err(|_| "无法读取运行模式")?;
    lab::mode(&doc)
}

pub(super) fn tun_entry(shared: &Shared) -> Result<(), String> {
    let doc = offline::managed_source(config(shared)?)?
        .parse()
        .map_err(|_| "无法读取分流配置")?;
    let exe = exe(shared);
    let selection = shared.pilot.lock().expect("pilot state").selected.clone();
    let fields = (!selection.lab())
        .then(|| super::kernel_fields(&shared.base))
        .flatten();
    let active = fields
        .as_ref()
        .and_then(|v| v["active"].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&selection.active);
    let mut issues = Vec::new();
    if let Err(error) = lab::tun_policy(&doc) {
        issues.push(error);
    }
    if fields.as_ref().is_some_and(|v| !super::is_tun(v)) {
        issues.push("当前内核与配置文件模式不一致，保持现状".into());
    }
    if let Err(error) = lab::catalog(&doc, |entries| lab_process::inspect(&exe, entries))
        .and_then(|catalog| catalog.active(&doc, active).map(|_| ()))
    {
        issues.push(error);
    }
    if let Err(error) = tun_available(&exe) {
        issues.push(error);
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues.join("；"))
    }
}

pub(super) fn preview(shared: &Shared) -> Result<Value, String> {
    let path = config(shared)?;
    let doc = offline::managed_source(path)?
        .parse()
        .map_err(|_| "无法读取节点")?;
    let exe = exe(shared);
    let catalog = lab::catalog(&doc, |entries| {
        Ok(lab_process::inspect(&exe, entries).unwrap_or_default())
    })?;
    Ok(json!({"nodes":catalog.nodes,"provider":offline::provider(path)?}))
}

pub(super) fn snapshot(shared: &Shared) -> Value {
    let mode = configured_mode(shared);
    let blocked = match &mode {
        Ok("proxy") => None,
        Ok(_) => tun_entry(shared).err(),
        Err(error) => Some(error.clone()),
    };
    let path = exe(shared);
    let installed = path.is_file();
    let version = installed.then(|| lab_process::version(&path)).transpose();
    let mut state = shared.pilot.lock().expect("pilot state");
    let running = state.online().map(|p| p.plan.version.clone());
    let status = state
        .online()
        .and_then(|p| lab_process::read(&lab_process::agent(), &p.base, "status").ok())
        .unwrap_or_default();
    json!({"id":lab::ID,"selected":state.selected.lab(),"running":running.is_some(),
        "running_version":running,"installed":installed,"version":version.as_ref().ok().and_then(|v| v.as_ref()),
        "mode":mode.as_ref().ok(),"blocked":blocked,"error":state.error.as_ref().or_else(|| version.as_ref().err()),
        "legacy_version":state.selected.legacy_version,
        "capabilities":{"http_connect":true,"socks5":true,"tcp_targets":true,"udp_targets":status["udp_targets"]==true,"tun":status["tun"]==true,"system_proxy":false,"gateway":false,"rules":status["tun"]==true,"logs":true}})
}

fn probe_query(index: usize, mode: Option<&str>) -> Result<String, String> {
    let suffix = match mode {
        Some("ping") => "&payload=icmp",
        Some("urltest") => "&payload=urltest",
        Some("protocol") | None => "&protocol=true",
        Some(_) => return Err("无效探测模式".into()),
    };
    Ok(format!("probe?index={index}{suffix}"))
}

pub(super) fn probe(
    shared: &Shared,
    index: usize,
    id: Option<&str>,
    mode: Option<&str>,
) -> Result<Value, String> {
    let path = probe_query(index, mode)?;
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
    let result = lab_process::read(&agent, &base, &path)?;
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

pub(super) fn get(shared: &Shared, route: &str, url: &str) -> Option<Result<Value, String>> {
    let details = crate::web::query(url, "details").as_deref() == Some("1");
    let mut state = shared.pilot.lock().expect("pilot state");
    if !state.selected.lab() {
        return None;
    }
    Some((|| {
        if route == "provider" {
            return offline::provider(config(shared)?);
        }
        if route == "logs" {
            let since = crate::web::query(url, "since")
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            if let Some(process) = state.online()
                && let Ok(logs) = lab_process::read(
                    &lab_process::agent(),
                    &process.base,
                    &format!("logs?since={since}"),
                )
            {
                return Ok(logs);
            }
            return Ok(state
                .process
                .as_ref()
                .map_or_else(|| json!({"last":0,"lines":[]}), |p| p.logs(since)));
        }
        if !matches!(
            route,
            "status" | "connections" | "fields" | "nodes" | "names" | "logs" | "preview" | "dns"
        ) {
            return Err("未知的 TsuLab 面板接口".into());
        }
        if route == "nodes" && state.online().is_none() {
            drop(state);
            let mut data = preview(shared)?;
            return Ok(if details { data } else { data["nodes"].take() });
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
            "fields" => {
                let mut fields = lab_process::read(&agent, &process.base, "config/fields")?;
                process.plan.rule_fields(&mut fields);
                let meta = crate::groups::read_meta(Some(config(shared)?));
                fields["lane_labels"] = json!(meta.labels);
                fields["group_order"] = json!(meta.order);
                Ok(fields)
            }
            "preview" => {
                let addr = crate::web::query(url, "addr").ok_or("请输入域名或 IP 地址")?;
                lab_process::read_request(
                    lab_process::preview_agent()
                        .get(&format!("{}/preview", process.base))
                        .query("addr", &addr),
                )
            }
            "names" => lab_process::read(&agent, &process.base, "names"),
            "nodes" if details => Ok(json!({"nodes":process.plan.nodes,"probed":false})),
            "nodes" => Ok(json!(process.plan.nodes)),
            _ => Err(format!("TsuLab 没有 {route} 接口")),
        }
    })())
}

pub(super) fn post(shared: &Shared, route: &str, body: &Value) -> Result<Value, String> {
    if route == "restart" {
        restart(shared)?;
        return Ok(json!({"ok":true}));
    }
    if route == "groups/defaults" {
        let config = config(shared)?;
        let saved = offline::install_default_rules(config)?;
        restart(shared)?;
        return Ok(json!({"ok":true,"note":saved["note"]}));
    }
    if route == "groups/refresh" {
        let config = config(shared)?;
        let saved = offline::refresh_default_rule_cache(config)?;
        restart(shared)?;
        return Ok(saved);
    }
    let mut state = shared.pilot.lock().expect("pilot state");
    match route {
        "groups/rename" => {
            let process = state.online().ok_or("TsuLab 未运行")?;
            let fields = lab_process::read(&lab_process::agent(), &process.base, "config/fields")?;
            let lanes = fields["lanes"]
                .as_object()
                .ok_or("无法读取分流组")?
                .keys()
                .cloned()
                .collect::<Vec<_>>();
            crate::web::rename_local_group(config(shared)?, body, &lanes)
        }
        "switch" if body["lane"].is_null() => {
            let name = body["exit"].as_str().ok_or("没有指定 TsuLab 节点")?;
            let mut selection = state.selected.clone();
            let process = state.online().ok_or("TsuLab 未运行")?;
            if name != "direct"
                && !process.plan.nodes.iter().any(|node| {
                    node["supported"] == true
                        && node["name"] == name
                        && (body["id"].is_null() || node["id"] == body["id"])
                })
            {
                return Err("该节点当前不可用".into());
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
        "switch" => {
            let lane = body["lane"].as_str().ok_or("缺少分流组")?;
            let name = body["exit"].as_str().ok_or("没有指定 TsuLab 节点")?;
            let config = config(shared)?;
            let original = offline::managed_source(config)?;
            let old = {
                let process = state.online().ok_or("TsuLab 未运行")?;
                if !process.plan.tun() {
                    return Err("分流组需要运行 TsuLab TUN".into());
                }
                if !process.plan.nodes.iter().any(|node| {
                    node["supported"] == true
                        && node["name"] == name
                        && (body["id"].is_null() || node["id"] == body["id"])
                }) {
                    return Err("该节点当前不可用".into());
                }
                let old = process.plan.lane_exit(lane).ok_or("分流组不存在")?;
                if old != name {
                    process.switch_lane(lane, name)?;
                }
                old
            };
            if old == name {
                return Ok(json!({"restart":false}));
            }
            let mut doc = original
                .parse::<toml_edit::DocumentMut>()
                .map_err(|_| "无法读取当前 TOML")?;
            let item = doc
                .get_mut("lanes")
                .and_then(toml_edit::Item::as_table_like_mut)
                .and_then(|lanes| lanes.get_mut(lane))
                .ok_or("分流组不存在")?;
            *item = toml_edit::value(name);
            let candidate = config.with_extension(format!("tsu-lab.{}.staged", std::process::id()));
            let persist = (|| {
                fs::write(&candidate, doc.to_string()).map_err(|_| "无法暂存分流组出口")?;
                if offline::managed_source(config)? != original {
                    return Err("源配置已变化，请重试".to_owned());
                }
                offline::publish_settings(config, &candidate, &original)
            })();
            let _ = fs::remove_file(&candidate);
            if let Err(error) = persist {
                if let Some(process) = state.process.as_ref() {
                    let _ = process.switch_lane(lane, &old);
                }
                return Err(error);
            }
            if let Some(process) = state.process.as_mut() {
                process.plan.set_lane(lane, name);
            }
            Ok(json!({"restart":false}))
        }
        "subscribe" | "subscribe/remove" | "nodes/add" | "nodes/remove" | "rule" | "entry"
        | "entry/remove" | "fields" | "field" | "group" | "groups/order" => {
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
                } else if route == "subscribe/remove" {
                    offline::remove_subscription(&candidate)?
                } else if route == "nodes/add" {
                    offline::add_node(&candidate, body["uri"].as_str().ok_or("缺少节点链接")?)?
                } else if route == "nodes/remove" {
                    offline::remove_node(&candidate, body["name"].as_str().ok_or("缺少节点名称")?)?
                } else {
                    let plan = state.online().map(|process| &process.plan);
                    save_settings(config, &candidate, &original, route, body, plan)?
                };
                let node_change = matches!(
                    route,
                    "subscribe" | "subscribe/remove" | "nodes/add" | "nodes/remove"
                );
                let candidate_raw = super::read_kernel_config(&candidate)?;
                let next = if node_change {
                    Plan::prepare_refresh(
                        &exe(shared),
                        &candidate_raw,
                        &original,
                        &state.selected.active,
                    )
                } else {
                    Plan::prepare(&exe(shared), &candidate_raw, &state.selected.active)
                }?;
                let mut selection = state.selected.clone();
                selection.active = next.selection_key(&next.active);
                let previous = state.previous();
                let publish_config = || {
                    if offline::managed_source(config)? != original {
                        return Err("源配置已变化，请重试".to_owned());
                    }
                    match route {
                        "subscribe" | "subscribe/remove" | "nodes/add" | "nodes/remove" => {
                            offline::publish_nodes(config, &candidate)
                        }
                        _ => offline::publish_settings(config, &candidate, &original),
                    }
                };
                let old_selection = state.selected.clone();
                let publish = || {
                    publish_selection(
                        &old_selection,
                        &selection,
                        |selected| save(shared, selected),
                        publish_config,
                    )
                };
                if previous.is_none() {
                    publish()?;
                    state.selected = selection;
                    return finish_settings(config, route, body, changed);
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
                        state.selected = selection;
                        state.error = None;
                        finish_settings(config, route, body, changed)
                    }
                    Err(error) => Err(state.restore(previous, shared, error)),
                }
            })();
            let _ = fs::remove_file(candidate);
            result
        }
        _ => Err(format!("TsuLab 不支持操作 {route}")),
    }
}

fn finish_settings(
    path: &Path,
    route: &str,
    body: &Value,
    changed: Value,
) -> Result<Value, String> {
    if route == "groups/order" {
        let mut meta = crate::groups::read_meta(Some(path));
        meta.order =
            serde_json::from_value(body["order"].clone()).map_err(|_| "无效的分流组顺序")?;
        crate::groups::write_meta(path, &meta)?;
    }
    if route == "group"
        && let Some(id) = changed["id"].as_str()
    {
        let raw = body["name"]
            .as_str()
            .or_else(|| body["id"].as_str())
            .ok_or("请输入组名")?;
        let name = crate::web::display_name(raw)?;
        let mut meta = crate::groups::read_meta(Some(path));
        if id == name {
            meta.labels.remove(id);
        } else {
            meta.labels.insert(id.to_owned(), name);
        }
        crate::groups::write_meta(path, &meta)?;
    }
    Ok(changed)
}

fn resolve_group(path: &Path, original: &str, body: &Value) -> Result<(String, String), String> {
    let raw = body["name"]
        .as_str()
        .or_else(|| body["id"].as_str())
        .ok_or("请输入组名")?;
    let name = crate::web::display_name(raw)?;
    let doc = original
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| "无法读取当前 TOML")?;
    let lanes: Vec<String> = doc
        .get("lanes")
        .and_then(toml_edit::Item::as_table_like)
        .map(|lanes| lanes.iter().map(|(lane, _)| lane.to_owned()).collect())
        .unwrap_or_default();
    let meta = crate::groups::read_meta(Some(path));
    crate::web::check_group_name_free(&name, None, &lanes, &meta)?;
    let id = if crate::web::valid_lane_id(&name) {
        name.clone()
    } else {
        let mut number = 1usize;
        loop {
            let candidate = format!("g{number}");
            if crate::web::valid_lane_id(&candidate)
                && !lanes
                    .iter()
                    .any(|lane| lane.eq_ignore_ascii_case(&candidate))
            {
                break candidate;
            }
            number += 1;
        }
    };
    Ok((id, name))
}

fn save_settings(
    path: &Path,
    candidate: &Path,
    original: &str,
    route: &str,
    body: &Value,
    plan: Option<&Plan>,
) -> Result<Value, String> {
    let string = |key: &str| body[key].as_str().ok_or_else(|| format!("缺少 {key}"));
    let proxy = config::is_proxy_config(original);
    let group = if route == "group" {
        Some(resolve_group(path, original, body)?)
    } else {
        None
    };
    let edits = match route {
        "group" => vec![Edit::Set(
            Field::Group,
            group
                .as_ref()
                .map(|(id, _)| id.clone())
                .ok_or("请输入组名")?,
        )],
        "groups/order" => vec![Edit::ReorderGroups(
            body["order"]
                .as_array()
                .ok_or("无效的分流组顺序")?
                .iter()
                .map(|id| id.as_str().map(str::to_owned).ok_or("无效的分流组 ID"))
                .collect::<Result<Vec<_>, _>>()?,
        )],
        "rule" => vec![Edit::Set(Field::Rule, string("spec")?.to_owned())],
        "entry" => vec![Edit::Set(
            crate::web::entry_field(body)?,
            string("value")?.to_owned(),
        )],
        "entry/remove" => vec![Edit::Remove(
            crate::web::entry_field(body)?,
            string("value")?.to_owned(),
        )],
        "field" => vec![crate::web::field_edit(body)?],
        "fields" => body["fields"]
            .as_array()
            .filter(|items| (1..=64).contains(&items.len()))
            .ok_or("无效的配置项数量")?
            .iter()
            .map(crate::web::field_edit)
            .collect::<Result<Vec<_>, _>>()?,
        _ => unreachable!(),
    };
    let labels = crate::groups::read_meta(Some(path)).labels;
    let mut raw = original.to_owned();
    let mut result = json!({"ok":true});
    for edit in edits {
        if let Edit::Set(Field::Group, id) = &edit {
            let mut doc = raw
                .parse::<toml_edit::DocumentMut>()
                .map_err(|_| "无法读取当前 TOML")?;
            if doc
                .get("active")
                .and_then(toml_edit::Item::as_str)
                .is_none_or(str::is_empty)
            {
                let active = &plan.ok_or("TsuLab 未运行")?.active;
                doc["active"] = toml_edit::value(active.as_str());
            }
            raw = doc.to_string();
            result["id"] = json!(id);
        }
        match &edit {
            Edit::Set(Field::SocksListen, _) => {}
            Edit::Set(
                Field::Direct
                | Field::Rule
                | Field::Group
                | Field::Dns
                | Field::TunMtu
                | Field::TunAddr
                | Field::TunName
                | Field::Domestic
                | Field::China
                | Field::RouteIpv6
                | Field::NamesEnabled
                | Field::NamesAuto,
                _,
            )
            | Edit::Remove(Field::Direct | Field::Rule, _)
            | Edit::ReorderGroups(_)
                if !proxy => {}
            _ => return Err("当前 TsuLab 运行模式不支持此配置项".into()),
        }
        let (next, note) = config::patch_report(&raw, &edit, true, &labels)?;
        raw = next;
        if !note.is_empty() {
            result["note"] = json!(note);
        }
    }
    fs::write(candidate, raw).map_err(|_| "无法暂存配置变更")?;
    Ok(result)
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

#[cfg(test)]
mod tests {
    use super::{active_stale, probe_query, publish_selection};
    use crate::lab::Selection;

    #[test]
    fn direct_selection_is_committed_with_config_or_restored() {
        use std::cell::RefCell;
        let previous = Selection {
            active: "@tsui:old".into(),
            ..Selection::default()
        };
        let next = Selection {
            active: "direct".into(),
            ..previous.clone()
        };
        for success in [true, false] {
            let stored = RefCell::new(previous.active.clone());
            let result = publish_selection(
                &previous,
                &next,
                |selection| {
                    *stored.borrow_mut() = selection.active.clone();
                    Ok(())
                },
                || {
                    assert_eq!(*stored.borrow(), "direct");
                    if success {
                        Ok(())
                    } else {
                        Err("publish failed".into())
                    }
                },
            );
            assert_eq!(result.is_ok(), success);
            assert_eq!(
                *stored.borrow(),
                if success { "direct" } else { "@tsui:old" }
            );
        }
        let result = publish_selection(
            &previous,
            &next,
            |_| Err("save failed".into()),
            || panic!("configuration must not publish when selection cannot be saved"),
        );
        assert_eq!(result.unwrap_err(), "save failed");
        let result = publish_selection(
            &previous,
            &next,
            |selection| {
                if selection.active == "direct" {
                    Ok(())
                } else {
                    Err("restore failed".into())
                }
            },
            || Err("publish failed".into()),
        );
        assert_eq!(
            result.unwrap_err(),
            "publish failed，恢复节点选择失败：restore failed"
        );
    }

    #[test]
    fn active_stale_matches_only_selection_errors() {
        assert!(active_stale("所选节点已变化，请重新选择"));
        assert!(active_stale("TsuLab 当前节点已不可用，请重新选择节点"));
        assert!(!active_stale("没有可用于 TsuLab 的兼容节点"));
        assert!(!active_stale("TsuLab 配置预检失败"));
    }

    #[test]
    fn probe_query_maps_modes() {
        assert_eq!(
            probe_query(2, Some("ping")).unwrap(),
            "probe?index=2&payload=icmp"
        );
        assert_eq!(
            probe_query(2, Some("urltest")).unwrap(),
            "probe?index=2&payload=urltest"
        );
        assert_eq!(
            probe_query(2, Some("protocol")).unwrap(),
            "probe?index=2&protocol=true"
        );
        assert_eq!(probe_query(2, None).unwrap(), "probe?index=2&protocol=true");
        assert!(probe_query(2, Some("dns")).is_err());
    }
}
