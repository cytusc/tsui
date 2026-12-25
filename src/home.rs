use crate::{
    api::Readout::{Fields, Nodes, Status},
    app::{App, text},
    config::Field,
};
use serde_json::Value;
use std::collections::HashMap;

pub fn strategies() -> Value {
    if std::env::var_os("TSU_HOST_DNS").is_none() {
        return Value::Null;
    }
    let path = std::path::Path::new("/etc/tsu/strategies.json");
    let Ok(meta) = std::fs::metadata(path) else {
        return Value::Null;
    };
    let stamp = meta.modified().ok();
    static CACHE: std::sync::Mutex<Option<(Option<std::time::SystemTime>, Value)>> =
        std::sync::Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached_stamp, value)) = cache.as_ref()
        && *cached_stamp == stamp
    {
        return value.clone();
    }
    let value = std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    *cache = Some((stamp, value.clone()));
    value
}

pub fn save_strategy(lane: &str, mode: usize) -> Result<Value, String> {
    if std::env::var_os("TSU_HOST_DNS").is_none() {
        return Err("请从 N1 的 tsu 启动".into());
    }
    let out = std::process::Command::new("/opt/tsu/tsubasa-tui")
        .args([
            "host",
            "strategy",
            "set",
            lane,
            ["manual", "auto", "failover"][mode],
        ])
        .output()
        .map_err(|_| "无法启动选点管理器")?;
    if !out.status.success() {
        return Err("策略未保存，请检查出口或稍后重试".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "策略响应无效".into())
}

#[derive(Clone)]
pub enum Action {
    Toggle(Field, &'static str),
    Pick(Option<String>),
    Rules(usize),
}

#[derive(Clone)]
pub struct Entry {
    pub cells: [String; 4],
    pub action: Action,
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

impl App {
    pub fn selected_exit(&self) -> &Value {
        let status = self.get(Status);
        if let Some(name) = &self.lane {
            return list(&status["lanes"])
                .iter()
                .find(|lane| lane["name"] == *name)
                .map(|lane| &lane["exit"])
                .unwrap_or(&Value::Null);
        }
        &status["active"]
    }

    pub(crate) fn build_home(&self) -> Vec<Entry> {
        let cfg = self.get(Fields);
        let status = self.get(Status);
        let mut out = Vec::new();
        for (field, key, title, about) in [
            (
                Field::Gateway,
                "gateway_enabled",
                "局域网网关",
                "允许选定设备使用分流",
            ),
            (
                Field::China,
                "china_direct",
                "国内直连",
                "中国大陆 IPv4 网段",
            ),
        ] {
            if field == Field::Gateway && !self.linux_gateway {
                continue;
            }
            let state = match cfg[key].as_bool() {
                Some(true) => "● 开",
                Some(false) => "○ 关",
                None => "—",
            };
            out.push(Entry {
                cells: [title.into(), state.into(), String::new(), about.into()],
                action: Action::Toggle(field, key),
            });
        }
        let direct_count = list(&cfg["direct"]).len();
        let apps_direct = list(&cfg["apps_direct"]).len();
        let apps_proxy = list(&cfg["apps_proxy"]).len();
        let rules = list(&cfg["route_rules"]);
        let offset = 2 + direct_count;
        let mut rule_counts: HashMap<String, usize> = HashMap::new();
        let mut first_rule_at: HashMap<String, usize> = HashMap::new();
        let mut builtin_counts: HashMap<String, usize> = HashMap::new();
        for (i, rule) in rules.iter().enumerate() {
            let Some(text) = rule.as_str() else {
                continue;
            };
            let Some((_, target)) = text.rsplit_once(',') else {
                continue;
            };
            let target = target.trim();
            let key = target.to_ascii_lowercase();
            *rule_counts.entry(key.clone()).or_default() += 1;
            first_rule_at.entry(key).or_insert(offset + i);
            let mut parts = text.split(',').map(str::trim);
            if parts.next() == Some("suffix")
                && let (Some(domain), Some(lane)) = (parts.next(), parts.next())
                && crate::groups::is_builtin_domain(lane, domain)
            {
                *builtin_counts.entry(lane.to_owned()).or_default() += 1;
            }
        }
        let first_rule = |target: &str| {
            if target == "direct" && direct_count > 0 {
                return 2;
            }
            if let Some(i) = first_rule_at.get(&target.to_ascii_lowercase()) {
                return *i;
            }
            if target == "direct" && apps_direct > 0 {
                return 2 + direct_count + rules.len();
            }
            0
        };
        let count = |target: &str| *rule_counts.get(&target.to_ascii_lowercase()).unwrap_or(&0);
        let policies = if self.linux_gateway {
            strategies()
        } else {
            Value::Null
        };
        let mut route = |name: &str, node: String, n: usize, about: &str, action: Action| {
            let node = if let Action::Pick(ref lane) = action {
                match policies[lane.as_deref().unwrap_or("")]["mode"].as_str() {
                    Some("auto") => format!("自动·{node}"),
                    Some("failover") => format!("主备·{node}"),
                    _ => node,
                }
            } else {
                node
            };
            out.push(Entry {
                cells: [
                    name.into(),
                    node,
                    if n == 0 { "—".into() } else { n.to_string() },
                    about.into(),
                ],
                action,
            })
        };
        route(
            "指定直连",
            "直连".into(),
            count("direct") + direct_count + apps_direct,
            "自定义网段、域名和应用",
            Action::Rules(first_rule("direct")),
        );
        for lane in list(&status["lanes"]) {
            let Some(name) = lane["name"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let builtins = *builtin_counts.get(name).unwrap_or(&0);
            let measured = list(self.get(Nodes))
                .iter()
                .find(|n| n["name"] == lane["exit"] && n["ok"] == true)
                .and_then(|n| n["rtt_ms"].as_u64());
            let delay = lane["rtt_ms"]
                .as_u64()
                .filter(|&v| v > 0)
                .or_else(|| {
                    (lane["on"] == status["active"])
                        .then(|| status["stats"]["rtt_ms"].as_u64())
                        .flatten()
                        .filter(|&v| v > 0)
                })
                .map(|v| format!("{v}ms"))
                .or_else(|| measured.map(|v| format!("测{v}ms")))
                .unwrap_or_else(|| "—".into());
            let summary = format!(
                "在线 {delay} · 出口共{}连接 · 内置{builtins}",
                text(&lane["connections"])
            );
            let note = if lane["starting"] == true {
                "正在连接"
            } else if lane["closed"] == true {
                "不可用 · 拒绝连接"
            } else {
                &summary
            };
            route(
                crate::groups::label(name),
                text(&lane["exit"]),
                count(name).saturating_sub(builtins),
                note,
                Action::Pick(Some(name.into())),
            );
        }

        for (target, title, node, about) in [
            ("smart", "智能分流", "自动", "按智能规则处理"),
            ("block", "拦截", "拒绝", "阻止匹配域名"),
        ] {
            if count(target) > 0 {
                route(
                    title,
                    node.into(),
                    count(target),
                    about,
                    Action::Rules(first_rule(target)),
                );
            }
        }
        let (china, note) = match cfg["china_direct"].as_bool() {
            Some(true) => ("直连", "中国大陆 IPv4 网段 · Enter 关闭"),
            Some(false) => ("已关闭", "不再按大陆网段直连 · Enter 开启"),
            None => ("—", "等待国内直连配置"),
        };
        route(
            "国内直连",
            china.into(),
            0,
            note,
            Action::Toggle(Field::China, "china_direct"),
        );
        route(
            "漏网之鱼",
            text(&status["active"]),
            count("proxy") + apps_proxy,
            "未匹配其他规则 · Enter 选默认节点",
            Action::Pick(None),
        );
        out
    }
}
