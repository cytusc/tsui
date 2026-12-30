//! 内核离线时直接编辑同目录的 `yamabiko.toml`：添加 tsubasa:// 节点、导入订阅。
//!
//! 上游 yamabiko 只有在与节点握手成功后才会开放控制接口，因此空配置下
//! Web 面板必须由 TSUI 自己读写配置文件，用户保存后再重启内核。

use base64::Engine as _;
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use toml_edit::{Array, DocumentMut, Item, Table, value};

const MAX_NODES: usize = 4096;
const MAX_SUBSCRIPTION_BODY: usize = 4 << 20;
const MAX_CONFIG_SIZE: usize = 1 << 20;

struct NodeMeta {
    name: String,
    transport: String,
    password: bool,
}

fn read_doc(path: &Path) -> Result<DocumentMut, String> {
    let raw = fs::read_to_string(path).map_err(|_| "找不到 yamabiko.toml".to_owned())?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut doc = raw
        .parse::<DocumentMut>()
        .map_err(|_| "yamabiko.toml 不是有效的 TOML".to_owned())?;
    let side = path.with_extension("tsui-nodes.toml");
    if cfg!(windows)
        && path.extension().is_some_and(|e| e == "toml")
        && !doc.contains_key("tsui-extra")
        && side.try_exists().map_err(|_| "无法检查节点文件")?
    {
        let mut data = fs::read_to_string(side)
            .map_err(|_| "无法读取节点文件")?
            .parse::<DocumentMut>()
            .map_err(|_| "节点文件损坏")?;
        doc["tsui-extra"] = data.remove("tsui-extra").ok_or("节点文件缺少节点表")?;
    }
    #[cfg(windows)]
    if path.extension().is_some_and(|e| e == "toml") && crate::config::is_proxy_config(raw) {
        if let Some(nodes) = doc.get("tsui-extra").and_then(|t| t.get("source")).cloned() {
            doc["nodes"] = nodes;
            if let Some(sub) = doc
                .get("tsui-extra")
                .and_then(|t| t.get("subscription"))
                .cloned()
            {
                doc["subscription"] = sub;
            }
        }
        let generated = extras(&doc, "generated");
        let mut nodes = strings(doc.get("nodes"));
        let mut legacy = strings(doc.get("exits"));
        if legacy.is_empty() {
            legacy.extend(
                strings(doc.get("server"))
                    .into_iter()
                    .chain(get_str(&doc, "server"))
                    .map(|s| format!("{s}={s}")),
            );
        }
        for entry in legacy {
            if generated.contains(&entry) {
                continue;
            }
            let (name, addr) = entry.split_once('=').ok_or("无效出口")?;
            let node = format!("tsubasa://{}#{}", addr.trim(), name.trim());
            if !nodes.contains(&node) {
                nodes.push(node)
            }
        }
        if !nodes.is_empty() {
            doc["nodes"] = array_of(&nodes);
        }
    }
    Ok(doc)
}

#[cfg(windows)]
fn project_proxy(main: &mut DocumentMut, rust_selected: bool) -> Result<(), String> {
    let nodes = strings(main.get("nodes"));
    if nodes.is_empty() && !rust_selected {
        if !extras(main, "generated").is_empty() {
            return Err("刷新后没有可用的 Go 出口".into());
        }
        main.remove("nodes");
        return Ok(());
    }
    let mut password = get_str(main, "password").unwrap_or_default();
    let transport = get_str(main, "transport").unwrap_or_else(|| "udp".into());
    let mut exits = Vec::new();
    let mut names = Vec::new();
    let mut compatible = Vec::new();
    for uri in &nodes {
        let Ok(url) = url::Url::parse(uri) else {
            continue;
        };
        if url.scheme() != "tsubasa"
            || url.password().is_some()
            || !url.path().is_empty()
            || !url
                .query_pairs()
                .all(|(k, v)| k == "transport" && v == transport)
        {
            continue;
        }
        let (Some(host), Some(port)) = (url.host_str(), url.port()) else {
            continue;
        };
        let auth = url::form_urlencoded::parse(
            format!(
                "p={}",
                url.username().replace('+', "%2B").replace('&', "%26")
            )
            .as_bytes(),
        )
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
        if password.is_empty() {
            password = auth.clone()
        }
        if password.is_empty() || (!auth.is_empty() && auth != password) {
            continue;
        }
        let name = parse_node(uri)?.name;
        if name.contains('=') || names.contains(&name) {
            continue;
        }
        exits.push(format!("{name}={host}:{port}"));
        names.push(name);
        compatible.push(uri.clone());
    }
    if exits.is_empty() && !rust_selected {
        return Err("没有与 Go 代理模式全局参数兼容的出口".into());
    }
    if !exits.is_empty() {
        main["password"] = value(password);
        main.remove("server");
        main["exits"] = array_of(&exits);
        if !names.contains(&get_str(main, "active").unwrap_or_default()) {
            main["active"] = value(names[0].clone());
        }
    }
    main.remove("nodes");
    let subscription = main.remove("subscription");
    let extra = table(main, "tsui-extra")?;
    if let Some(sub) = subscription {
        extra["subscription"] = sub;
    }
    if !exits.is_empty() {
        extra["compatible"] = array_of(&compatible);
        extra["generated"] = array_of(&exits);
    }
    extra["source"] = array_of(&nodes);
    Ok(())
}

fn write_doc(path: &Path, doc: &DocumentMut) -> Result<(), String> {
    write_projected_doc(path, doc, false)
}

fn write_projected_doc(path: &Path, doc: &DocumentMut, _rust_selected: bool) -> Result<(), String> {
    #[cfg(windows)]
    if path.extension().is_some_and(|e| e == "toml")
        && (doc.contains_key("tsui-extra")
            || (crate::config::is_proxy_config(&doc.to_string()) && doc.contains_key("nodes")))
    {
        let mut main = doc.clone();
        if crate::config::is_proxy_config(&main.to_string()) {
            project_proxy(&mut main, _rust_selected)?;
        }
        let extra = table(&mut main, "tsui-extra")?;
        if !extra.contains_key("salt") {
            let mut bytes = [0u8; 32];
            getrandom::getrandom(&mut bytes).map_err(|_| "无法生成本机节点标识")?;
            extra["salt"] = value(base64::engine::general_purpose::STANDARD.encode(bytes));
        }
        let mut side = DocumentMut::new();
        side["tsui-extra"] = main.remove("tsui-extra").ok_or("缺少节点表")?;
        let file = path.with_extension("tsui-nodes.toml");
        let old = if file.try_exists().map_err(|_| "无法检查节点文件")? {
            Some(fs::read(&file).map_err(|_| "无法备份节点文件")?)
        } else {
            None
        };
        write_raw(&file, &side)?;
        if let Err(error) = write_raw(path, &main) {
            match old {
                Some(data) => fs::write(file, data),
                None => fs::remove_file(file),
            }
            .map_err(|_| "节点文件恢复失败")?;
            return Err(error);
        }
        return Ok(());
    }
    write_raw(path, doc)
}

#[cfg(windows)]
pub(crate) fn managed_source(path: &Path) -> Result<String, String> {
    Ok(read_doc(path)?.to_string())
}

#[cfg(windows)]
pub(crate) fn publish_nodes(path: &Path, staged: &Path) -> Result<(), String> {
    write_projected_doc(path, &read_doc(staged)?, true)
}

#[cfg(windows)]
pub(crate) fn publish_settings(path: &Path, staged: &Path, original: &str) -> Result<(), String> {
    let before = original
        .parse::<DocumentMut>()
        .map_err(|_| "无法读取原配置")?;
    let after = read_doc(staged)?;
    let raw = fs::read_to_string(path).map_err(|_| "无法读取源配置")?;
    let mut source = raw
        .trim_start_matches('\u{feff}')
        .parse::<DocumentMut>()
        .map_err(|_| "无法读取源配置")?;
    for (key, value) in after.iter() {
        if before
            .get(key)
            .is_none_or(|previous| previous.to_string() != value.to_string())
        {
            source[key] = value.clone();
        }
    }
    for (key, _) in before.iter() {
        if !after.contains_key(key) {
            source.remove(key);
        }
    }
    write_raw(path, &source)
}

fn write_raw(path: &Path, doc: &DocumentMut) -> Result<(), String> {
    let raw = doc.to_string();
    if raw.len() > MAX_CONFIG_SIZE {
        return Err("配置超过 1 MiB，未写入".into());
    }
    let tmp = path.with_extension(format!("toml.tmp{}", std::process::id()));
    fs::write(&tmp, raw).map_err(|err| format!("无法写入 yamabiko.toml：{err}"))?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("无法替换 yamabiko.toml：{err}"));
    }
    Ok(())
}

fn get_str(doc: &DocumentMut, key: &str) -> Option<String> {
    match key.split_once('.') {
        Some((sec, name)) => doc
            .get(sec)
            .and_then(Item::as_table)
            .and_then(|table| table.get(name))
            .and_then(Item::as_str)
            .map(str::to_owned),
        None => doc.get(key).and_then(Item::as_str).map(str::to_owned),
    }
}

fn strings(item: Option<&Item>) -> Vec<String> {
    item.and_then(Item::as_array)
        .map(|array| {
            array
                .iter()
                .filter_map(|value| value.as_str())
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn array_of(items: &[String]) -> Item {
    let mut array = Array::new();
    for item in items {
        array.push(item.as_str());
    }
    Item::Value(toml_edit::Value::Array(array))
}

fn table<'a>(doc: &'a mut DocumentMut, name: &str) -> Result<&'a mut Table, String> {
    doc.entry(name)
        .or_insert(Item::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| format!("yamabiko.toml 的 {name} 不是可编辑的表"))
}

fn parse_node(uri: &str) -> Result<NodeMeta, String> {
    let uri = uri.trim();
    if uri.len() > 8192 || uri.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("节点链接不能包含空白或控制字符".into());
    }
    let parsed = url::Url::parse(uri).map_err(|_| "无效的 tsubasa:// 节点链接".to_owned())?;
    if parsed.scheme() != "tsubasa" {
        return Err("请输入以 tsubasa:// 开头的节点链接".into());
    }
    let host = parsed
        .host_str()
        .filter(|host| !host.is_empty())
        .ok_or("节点链接缺少服务器地址")?;
    let port = parsed
        .port()
        .ok_or("节点链接的服务器地址必须包含端口，如 host:443")?;
    if port == 0 {
        return Err("节点端口无效".into());
    }
    let mut transport = String::new();
    let mut obfs = String::new();
    let mut look = String::new();
    let mut sni = String::new();
    let mut via = String::new();
    for (key, val) in parsed.query_pairs() {
        match key.as_ref() {
            "transport" if transport.is_empty() => transport = val.to_lowercase(),
            "obfs" if obfs.is_empty() => obfs = val.to_lowercase(),
            "look" if look.is_empty() => look = val.to_lowercase(),
            "sni" if sni.is_empty() => sni = val.into_owned(),
            "via" if via.is_empty() => via = val.into_owned(),
            _ => {}
        }
    }
    if transport.is_empty() {
        transport = "udp".into();
    }
    if !matches!(
        transport.as_str(),
        "udp" | "tcp" | "faketcp" | "faketcp-auto"
    ) {
        return Err(format!("不支持的传输方式 transport={transport}"));
    }
    if !via.is_empty() && transport == "tcp" {
        return Err("via 中继链不能与 transport=tcp 一起使用".into());
    }
    if !matches!(obfs.as_str(), "" | "none" | "tls") {
        return Err(format!("不支持的混淆 obfs={obfs}"));
    }
    let obfs_on = !obfs.is_empty() && obfs != "none";
    match look.as_str() {
        "" => {}
        "quic" | "tls" => {
            if sni.is_empty() {
                return Err(format!("look={look} 需要同时提供 sni"));
            }
            let ok = if look == "quic" {
                matches!(transport.as_str(), "udp" | "faketcp-auto")
            } else {
                matches!(transport.as_str(), "tcp" | "faketcp")
            };
            if !ok {
                return Err(format!("look={look} 与 transport={transport} 不兼容"));
            }
            if obfs_on {
                return Err(format!("look={look} 不能再同时启用 obfs 混淆"));
            }
        }
        _ => return Err(format!("不支持的伪装外观 look={look}")),
    }
    let name = parsed
        .fragment()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{host}:{port}"));
    if name.chars().any(|c| c.is_control()) || name.len() > 256 {
        return Err("节点名称无效".into());
    }
    let password = !parsed.username().is_empty()
        || parsed
            .password()
            .is_some_and(|password| !password.is_empty());
    Ok(NodeMeta {
        name,
        transport,
        password,
    })
}

fn has_global_password(doc: &DocumentMut) -> bool {
    get_str(doc, "password").is_some_and(|password| !password.trim().is_empty())
}

fn rfc3339_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// 离线读取的订阅状态，与上游 `GET /subscription` 的字段一致。
pub fn provider(path: &Path) -> Result<Value, String> {
    let doc = read_doc(path)?;
    let configured = get_str(&doc, "subscription.url").is_some_and(|url| !url.trim().is_empty());
    let nodes = doc
        .get("subscription")
        .and_then(Item::as_table)
        .map(|table| strings(table.get("nodes")).len())
        .unwrap_or(0)
        + extras(&doc, "subscribed").len();
    let updated = get_str(&doc, "subscription.updated").unwrap_or_default();
    Ok(json!({"configured":configured,"nodes":nodes,"updated":updated}))
}

/// 离线读取配置中的节点列表；内核未运行，因此均标记为未探测。
pub fn node_list(path: &Path) -> Result<Value, String> {
    let doc = read_doc(path)?;
    let mut out = Vec::new();
    let subscribed = strings(doc.get("subscription").and_then(|s| s.get("nodes")));
    let compatible = extras(&doc, "compatible");
    for uri in strings(doc.get("nodes")) {
        let supported = compatible.is_empty() || compatible.contains(&uri);
        match parse_node(&uri) {
            Ok(meta) => out.push(json!({
                "name": if supported {meta.name}else{format!("{} [TsuLab #{}]",meta.name,out.len()+1)}, "supported":supported, "reason":if supported {""}else{"需切换至 TsuLab"}, "protocol":"Tsubasa", "subscribed":subscribed.contains(&uri),
                "transport": meta.transport,
                "ok": false,
                "rtt_ms": null,
            })),
            Err(_) => out.push(json!({
                "name": format!("无效节点 #{}",out.len()+1),"supported":false,"reason":"配置无效",
                "transport": "invalid",
                "ok": false,
                "rtt_ms": null,
            })),
        }
    }
    if out.is_empty() {
        for raw in strings(doc.get("exits")) {
            if let Some((name, _)) = raw.split_once('=') {
                let name = name.trim();
                if !name.is_empty() {
                    out.push(json!({
                        "name": name,
                        "transport": "udp",
                        "ok": false,
                        "rtt_ms": null,
                    }));
                }
            }
        }
    }
    if out.is_empty() && doc.get("exits").is_none() {
        for entry in strings(doc.get("server"))
            .into_iter()
            .chain(doc.get("server").and_then(Item::as_str).map(str::to_owned))
        {
            if !entry.contains('@') {
                out.push(json!({"name":entry,"protocol":"Tsubasa","transport":"udp","ok":false,"rtt_ms":null}));
            }
        }
    }
    let sub = extras(&doc, "subscribed");
    for (i, uri) in extras(&doc, "nodes").iter().enumerate() {
        let yaml = uri
            .starts_with('{')
            .then(|| serde_json::from_str::<Value>(uri).ok())
            .flatten();
        let proxy = yaml.as_ref().and_then(|v| v["proxies"].get(0));
        let (kind, label) = if uri.starts_with('{') {
            (
                proxy.and_then(|v| v["type"].as_str()).unwrap_or("unknown"),
                proxy.and_then(|v| v["name"].as_str()).unwrap_or("Mihomo"),
            )
        } else {
            let kind = uri
                .split_once("://")
                .map(|p| p.0)
                .filter(|k| k.len() < 16 && k.bytes().all(|b| b.is_ascii_alphanumeric()))
                .unwrap_or("unknown");
            (
                kind,
                uri.rsplit_once('#')
                    .map(|p| p.1)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(kind),
            )
        };
        out.push(json!({"name":format!("{label} [{kind} #{}]",i+1),"protocol":kind,"transport":kind,"subscribed":sub.contains(uri),"supported":false,"reason":"需兼容的 TsuLab 内核","ok":false,"rtt_ms":null}));
    }
    Ok(Value::Array(out))
}

const LEGACY_WINDOWS_RULES: &str = include_str!("../deploy/windows-rules.txt");
const WINDOWS_PROVIDERS: &str = include_str!("../deploy/windows-rule-providers.txt");
const PROVIDER_BASE: &str =
    "https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/";
const LAN_NETWORKS: &[&str] = &[
    "10.0.0.0/8",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "172.16.0.0/12",
    "192.168.0.0/16",
];

fn windows_providers() -> impl DoubleEndedIterator<Item = (&'static str, &'static str, &'static str)>
{
    WINDOWS_PROVIDERS.lines().filter_map(|line| {
        if line.starts_with('#') {
            return None;
        }
        let (target, details) = line.split_once(',')?;
        let (name, cache) = details.split_once(',')?;
        Some((target, name, cache))
    })
}

pub fn is_windows_provider_rule(raw: &str) -> bool {
    raw.strip_prefix("list,")
        .is_some_and(|value| value.starts_with(PROVIDER_BASE))
}

fn merge_windows_rules(doc: &mut DocumentMut) -> Result<usize, String> {
    if crate::config::is_proxy_config(&doc.to_string()) {
        return Err("默认分流组需要 Windows TUN 模式".into());
    }
    let nodes: Vec<_> = strings(doc.get("nodes"))
        .iter()
        .filter_map(|link| parse_node(link).ok().map(|node| node.name))
        .collect();
    let first = nodes.first().ok_or("请先导入 tsubasa:// 节点")?;
    let active = get_str(doc, "active")
        .filter(|name| nodes.contains(name))
        .unwrap_or_else(|| first.clone());
    let lanes = table(doc, "lanes")?;
    for (target, _, _) in windows_providers() {
        if target != "block" {
            lanes.entry(target).or_insert_with(|| value(active.clone()));
        }
    }
    table(doc, "names")?
        .entry("enabled")
        .or_insert_with(|| value(true));
    let route = table(doc, "route")?;
    route.entry("refresh").or_insert_with(|| value("24h"));
    let direct = route
        .entry("direct")
        .or_insert_with(|| value(Array::new()))
        .as_array_mut()
        .ok_or("route.direct 必须为数组")?;
    for network in LAN_NETWORKS {
        if !direct.iter().any(|item| item.as_str() == Some(*network)) {
            direct.push(*network);
        }
    }
    let rules = route
        .entry("rules")
        .or_insert_with(|| value(Array::new()))
        .as_array_mut()
        .ok_or("route.rules 必须为数组")?;
    let legacy: std::collections::HashSet<_> = LEGACY_WINDOWS_RULES
        .lines()
        .filter(|line| !line.starts_with('#') && !line.ends_with(",direct"))
        .collect();
    rules.retain(|item| item.as_str().is_none_or(|rule| !legacy.contains(rule)));
    let mut count = 0;
    // Yamabiko uses the last list for equal suffixes. Put higher-priority sources last.
    for (target, name, _) in windows_providers().rev() {
        let rule = format!("list,{PROVIDER_BASE}{name}.list,{target}");
        if !rules
            .iter()
            .any(|item| item.as_str() == Some(rule.as_str()))
        {
            rules.push(rule);
            count += 1;
        }
    }
    for rule in LEGACY_WINDOWS_RULES
        .lines()
        .filter(|line| line.ends_with(",direct"))
    {
        let prefix = rule.rsplit_once(',').expect("local rule target").0;
        if !rules.iter().any(|item| {
            item.as_str()
                .is_some_and(|r| r.rsplit_once(',').is_some_and(|(key, _)| key == prefix))
        }) {
            rules.push(rule);
        }
    }
    for domain in crate::groups::builtin_cn_ai() {
        let covered = rules.iter().filter_map(|item| item.as_str()).any(|rule| {
            let mut parts = rule.split(',').map(str::trim);
            let kind = parts.next().unwrap_or_default();
            matches!(kind, "suffix" | "domain-suffix" | "domain" | "full")
                && parts
                    .next()
                    .is_some_and(|value| value.trim_matches('.').eq_ignore_ascii_case(domain))
        });
        if !covered {
            rules.push(format!("suffix,{domain},cn-ai"));
        }
    }
    Ok(count)
}

pub fn install_default_rules(path: &Path) -> Result<Value, String> {
    let mut doc = read_doc(path)?;
    let added = merge_windows_rules(&mut doc)?;
    write_doc(path, &doc)?;
    Ok(json!({"ok":true,"note":format!("新增 {added} 个远程规则源")}))
}

pub fn expire_default_rule_cache(path: &Path) -> Result<(), String> {
    let doc = read_doc(path)?;
    let rules = strings(
        doc.get("route")
            .and_then(Item::as_table)
            .and_then(|route| route.get("rules")),
    );
    let mut caches = windows_providers()
        .filter(|(target, name, _)| {
            rules.contains(&format!("list,{PROVIDER_BASE}{name}.list,{target}"))
        })
        .peekable();
    if caches.peek().is_none() {
        return Err("请先添加默认远程规则源".into());
    }
    if get_str(&doc, "route.refresh")
        .is_some_and(|v| v.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic()) == "0")
    {
        return Err("请先在设置中启用规则刷新周期".into());
    }
    let directory = path.parent().unwrap_or(Path::new(".")).join("fetched");
    for (_, _, name) in caches {
        match fs::OpenOptions::new()
            .write(true)
            .open(directory.join(name))
        {
            Ok(file) => file
                .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH))
                .map_err(|err| format!("无法标记规则缓存为待刷新：{err}"))?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("无法读取规则缓存：{err}")),
        }
    }
    Ok(())
}

pub fn refresh_default_rule_cache(path: &Path) -> Result<Value, String> {
    let doc = read_doc(path)?;
    let rules = strings(
        doc.get("route")
            .and_then(Item::as_table)
            .and_then(|route| route.get("rules")),
    );
    let providers: Vec<_> = windows_providers()
        .filter(|(target, name, _)| {
            rules.contains(&format!("list,{PROVIDER_BASE}{name}.list,{target}"))
        })
        .collect();
    if providers.is_empty() {
        return Err("请先添加默认远程规则源".into());
    }
    let directory = path.parent().unwrap_or(Path::new(".")).join("fetched");
    fs::create_dir_all(&directory).map_err(|err| format!("无法创建规则缓存目录：{err}"))?;
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(25))
        .build();
    let mut refreshed = 0usize;
    let mut failures = Vec::new();
    for (target, name, cache) in providers {
        let url = format!("{PROVIDER_BASE}{name}.list");
        let result = (|| -> Result<(), String> {
            let response = agent.get(&url).call().map_err(|_| "下载失败".to_owned())?;
            let mut data = Vec::new();
            use std::io::Read;
            response
                .into_reader()
                .take(16 * 1024 * 1024)
                .read_to_end(&mut data)
                .map_err(|_| "读取失败".to_owned())?;
            if data.is_empty() {
                return Err("内容为空".to_owned());
            }
            let temporary = directory.join(format!("{cache}.tmp"));
            fs::write(&temporary, &data).map_err(|err| format!("写入失败：{err}"))?;
            fs::rename(&temporary, directory.join(cache))
                .map_err(|err| format!("替换缓存失败：{err}"))?;
            Ok(())
        })();
        match result {
            Ok(()) => refreshed += 1,
            Err(error) => failures.push(format!("{target}:{error}")),
        }
    }
    if failures.is_empty() {
        Ok(json!({"ok":true,"note":format!("已刷新 {refreshed} 个规则源")}))
    } else if refreshed == 0 {
        Err(format!("规则源刷新失败：{}", failures.join("；")))
    } else {
        Ok(json!({
            "ok":true,
            "note":format!("已刷新 {refreshed} 个规则源，{} 个失败：{}", failures.len(), failures.join("；")),
        }))
    }
}

fn extras(doc: &DocumentMut, key: &str) -> Vec<String> {
    strings(doc.get("tsui-extra").and_then(|t| t.get(key)))
}

fn save_extras(
    doc: &mut DocumentMut,
    incoming: &[String],
    subscription: bool,
) -> Result<(), String> {
    let mut existing = extras(doc, "nodes");
    if existing.is_empty() && incoming.is_empty() {
        return Ok(());
    }
    if subscription {
        let previous = extras(doc, "subscribed");
        existing.retain(|u| !previous.contains(u));
    }
    let merged = merge_unique(&existing, incoming);
    if merged.len() + strings(doc.get("nodes")).len() > MAX_NODES {
        return Err("节点数量超限".into());
    }
    let extra = table(doc, "tsui-extra")?;
    extra["nodes"] = array_of(&merged);
    if subscription {
        extra["subscribed"] = array_of(
            &incoming
                .iter()
                .filter(|u| !existing.contains(u))
                .cloned()
                .collect::<Vec<_>>(),
        );
    }
    Ok(())
}

fn extra_link(s: &str) -> bool {
    s.len() <= 16384
        && s.split_once("://").is_some_and(|(k, v)| {
            !k.is_empty()
                && !matches!(k, "tsubasa" | "http" | "https" | "file")
                && k.len() < 16
                && k.bytes().all(|b| b.is_ascii_alphanumeric())
                && !v.is_empty()
        })
}

/// 批量追加节点。全部校验通过后一次写入，并保持有效的活动出口。
pub fn add_node(path: &Path, raw: &str) -> Result<Value, String> {
    let mut doc = read_doc(path)?;
    let first_setup = !crate::config::has_endpoints(&doc.to_string())?;
    let global_password = has_global_password(&doc);
    let existing = strings(doc.get("nodes"));
    let mut links: std::collections::HashSet<_> = existing.iter().map(String::as_str).collect();
    let mut names: std::collections::HashSet<_> = existing
        .iter()
        .filter_map(|uri| parse_node(uri).ok().map(|meta| meta.name))
        .collect();
    let mut added = Vec::new();
    let mut first_name = None;
    let mut skipped = 0;
    let decoded = try_base64(raw);
    let mut extra = Vec::new();
    let previous = extras(&doc, "nodes");
    for (index, line) in decoded.as_deref().unwrap_or(raw).lines().enumerate() {
        let uri = line.trim();
        if uri.is_empty() {
            continue;
        }
        if !links.insert(uri) {
            skipped += 1;
            continue;
        }
        if extra_link(uri) {
            if previous.iter().any(|s| s == uri) {
                skipped += 1;
            } else {
                extra.push(uri.to_owned());
            }
            continue;
        }
        let line_number = index + 1;
        let meta = parse_node(uri).map_err(|err| format!("第 {line_number} 行：{err}"))?;
        if !meta.password && !global_password {
            return Err(format!(
                "第 {line_number} 行：节点缺少密码，且未配置全局 password"
            ));
        }
        if !names.insert(meta.name.clone()) && !crate::config::is_proxy_config(&doc.to_string()) {
            return Err(format!("第 {line_number} 行：已存在同名节点 {}", meta.name));
        }
        if existing.len() + added.len() >= MAX_NODES {
            return Err(format!("节点数量不能超过 {MAX_NODES} 个"));
        }
        first_name.get_or_insert(meta.name);
        added.push(uri);
    }
    save_extras(&mut doc, &extra, false)?;
    if added.is_empty() && !extra.is_empty() {
        write_doc(path, &doc)?;
        return Ok(json!({"ok":true,"added":extra.len(),"skipped":skipped}));
    }
    let first_name = first_name.ok_or(if skipped > 0 {
        "节点链接已存在"
    } else {
        "请粘贴 tsubasa:// 节点链接"
    })?;
    let item = doc.entry("nodes").or_insert_with(|| value(Array::new()));
    let array = item
        .as_array_mut()
        .ok_or("yamabiko.toml 的 nodes 不是列表")?;
    let count = added.len() + extra.len();
    for uri in added {
        array.push(uri);
    }
    let active = get_str(&doc, "active").unwrap_or_default();
    if !names.contains(active.trim()) {
        doc["active"] = value(first_name.clone());
    }
    if first_setup {
        merge_initial_rules(&mut doc, &first_name)?;
    }
    write_doc(path, &doc)?;
    Ok(json!({"ok":true,"name":first_name,"added":count,"skipped":skipped}))
}

fn merge_initial_rules(doc: &mut DocumentMut, first_name: &str) -> Result<(), String> {
    if doc.get("gateway").is_some_and(Item::is_table) {
        if get_str(doc, "active").is_none_or(|name| name.trim().is_empty()) {
            doc["active"] = value(first_name);
        }
        crate::groups::merge_doc(doc)
    } else if !crate::config::is_proxy_config(&doc.to_string()) {
        merge_windows_rules(doc).map(|_| ())
    } else {
        Ok(())
    }
}

fn try_base64(text: &str) -> Option<String> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let engines: [base64::engine::GeneralPurpose; 4] = [
        base64::engine::general_purpose::STANDARD,
        base64::engine::general_purpose::STANDARD_NO_PAD,
        base64::engine::general_purpose::URL_SAFE,
        base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ];
    for engine in engines {
        if let Ok(bytes) = engine.decode(&compact)
            && let Ok(decoded) = String::from_utf8(bytes)
            && (decoded.contains("://") || decoded.contains("proxies:"))
        {
            return Some(decoded);
        }
    }
    None
}

fn parse_subscription(body: &[u8]) -> Result<Vec<String>, String> {
    let raw = std::str::from_utf8(body).map_err(|_| "订阅内容不是有效的文本".to_owned())?;
    let trimmed = raw.trim();
    let text = try_base64(trimmed).unwrap_or_else(|| trimmed.to_owned());
    let mut out = Vec::new();
    for line in text.split(['\n', '\r']) {
        let line = line.trim();
        if extra_link(line) || (line.starts_with("tsubasa://") && parse_node(line).is_ok()) {
            out.push(line.to_owned());
        } else {
            continue;
        }
        if out.len() > MAX_NODES {
            return Err(format!("订阅节点数量超过 {MAX_NODES} 个"));
        }
    }
    #[cfg(windows)]
    if out.is_empty() && text.contains("proxies") {
        out = crate::tray::subscription_entries(&text, &[])?;
    } else {
        let extra: Vec<_> = out
            .iter()
            .filter(|u| !u.starts_with("tsubasa://"))
            .cloned()
            .collect();
        if !extra.is_empty() {
            let valid = match crate::tray::subscription_entries("", &extra) {
                Ok(valid) => valid,
                Err(_) if out.len() > extra.len() && !crate::tray::has_node_inspector() => {
                    Vec::new()
                }
                Err(error) => return Err(error),
            };
            out.retain(|u| u.starts_with("tsubasa://") || valid.contains(u));
        }
    }
    if out.is_empty() || text.starts_with('<') {
        return Err("订阅没有可识别的有效节点".into());
    }
    Ok(out)
}

fn fetch_subscription(url: &str) -> Result<Vec<String>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .build();
    let response = agent
        .get(url)
        .set("User-Agent", "yamabiko")
        .call()
        .map_err(|err| match err {
            ureq::Error::Status(code, _) => format!("订阅源返回 HTTP {code}"),
            _ => "订阅获取失败，请检查地址与网络".into(),
        })?;
    if response.status() != 200 {
        return Err(format!("订阅源返回 HTTP {}", response.status()));
    }
    let mut body = Vec::new();
    response
        .into_reader()
        .take((MAX_SUBSCRIPTION_BODY + 1) as u64)
        .read_to_end(&mut body)
        .map_err(|_| "订阅内容读取失败".to_owned())?;
    if body.len() > MAX_SUBSCRIPTION_BODY {
        return Err("订阅内容超过 4 MiB".into());
    }
    parse_subscription(&body)
}

fn merge_unique(existing: &[String], incoming: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in existing.iter().chain(incoming.iter()) {
        let item = item.trim();
        if !item.is_empty() && seen.insert(item.to_owned()) {
            out.push(item.to_owned());
        }
    }
    out
}

/// 离线抓取订阅并写入 `nodes`、`[subscription]`，语义与上游 `POST /subscription` 一致。
pub fn subscribe(path: &Path, url: Option<&str>) -> Result<Value, String> {
    let doc = read_doc(path)?;
    let url = url
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
        .or_else(|| get_str(&doc, "subscription.url"))
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty())
        .ok_or("请先填写订阅地址")?;
    if !(url.starts_with("https://") || url.starts_with("http://"))
        || url.len() > 4096
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("请输入完整 HTTP(S) 地址，不含空格".into());
    }
    let fetched = fetch_subscription(&url)?;
    let fetched_count = fetched.len();
    let (fetched, extra): (Vec<_>, Vec<_>) = fetched
        .into_iter()
        .partition(|u| u.starts_with("tsubasa://"));
    let original = doc.to_string();
    let mut doc = read_doc(path)?;
    if doc.to_string() != original {
        return Err("下载期间配置已变化，请重新更新".into());
    }
    let first_setup = !crate::config::has_endpoints(&doc.to_string())?;
    if !has_global_password(&doc)
        && fetched
            .iter()
            .any(|uri| parse_node(uri).is_ok_and(|meta| !meta.password))
    {
        return Err("订阅包含无密码节点，且 yamabiko.toml 未配置全局 password".into());
    }
    let existing_nodes = strings(doc.get("nodes"));
    let previous = strings(
        doc.get("subscription")
            .and_then(Item::as_table)
            .and_then(|table| table.get("nodes")),
    )
    .into_iter()
    .collect::<std::collections::HashSet<_>>();
    let own: Vec<String> = existing_nodes
        .iter()
        .filter(|uri| !previous.contains(*uri))
        .cloned()
        .collect();
    let nodes = merge_unique(&own, &fetched);
    if nodes.len() > MAX_NODES {
        return Err(format!("节点数量不能超过 {MAX_NODES} 个"));
    }
    doc["nodes"] = array_of(&nodes);
    #[cfg(windows)]
    if !extra.is_empty()
        || extras(&doc, "subscribed").is_empty()
        || crate::tray::has_node_inspector()
    {
        save_extras(&mut doc, &extra, true)?;
    }
    #[cfg(not(windows))]
    save_extras(&mut doc, &extra, true)?;
    if let Some(active) = get_str(&doc, "active") {
        let active = active.trim();
        if !active.is_empty() {
            let still_valid = nodes
                .iter()
                .filter_map(|uri| parse_node(uri).ok())
                .any(|meta| meta.name == active);
            if !still_valid {
                doc.remove("active");
            }
        }
    }
    let sub = table(&mut doc, "subscription")?;
    sub["url"] = value(url);
    sub["updated"] = value(rfc3339_now());
    sub["nodes"] = array_of(
        &fetched
            .iter()
            .filter(|u| !own.contains(u))
            .cloned()
            .collect::<Vec<_>>(),
    );
    if first_setup && !nodes.is_empty() {
        let first_node = nodes.first().ok_or("订阅没有可用节点")?;
        merge_initial_rules(&mut doc, &parse_node(first_node)?.name)?;
    }
    write_doc(path, &doc)?;
    Ok(json!({"nodes": fetched_count}))
}

/// 删除当前订阅及其下发的所有订阅节点，保留手动添加的节点。
pub fn remove_subscription(path: &Path) -> Result<Value, String> {
    let mut doc = read_doc(path)?;
    let has_sub = doc
        .get("subscription")
        .and_then(Item::as_table)
        .is_some_and(|table| {
            table
                .get("url")
                .and_then(Item::as_str)
                .is_some_and(|u| !u.trim().is_empty())
        });
    let sub_nodes: std::collections::HashSet<String> = strings(
        doc.get("subscription")
            .and_then(Item::as_table)
            .and_then(|table| table.get("nodes")),
    )
    .into_iter()
    .collect();
    let sub_extras: std::collections::HashSet<String> =
        extras(&doc, "subscribed").into_iter().collect();
    if !has_sub && sub_nodes.is_empty() && sub_extras.is_empty() {
        return Err("当前未配置订阅".into());
    }
    let existing = strings(doc.get("nodes"));
    let kept: Vec<String> = existing
        .into_iter()
        .filter(|uri| !sub_nodes.contains(uri))
        .collect();
    let removed_nodes = strings(doc.get("nodes")).len().saturating_sub(kept.len());
    doc["nodes"] = array_of(&kept);
    doc.remove("subscription");

    let existing_extras = extras(&doc, "nodes");
    let kept_extras: Vec<String> = existing_extras
        .iter()
        .filter(|uri| !sub_extras.contains(*uri))
        .cloned()
        .collect();
    let removed_extras = existing_extras.len().saturating_sub(kept_extras.len());
    if let Some(extra) = doc.get_mut("tsui-extra").and_then(Item::as_table_mut) {
        extra.remove("subscribed");
        extra.remove("subscription");
        if kept_extras.is_empty() {
            extra.remove("nodes");
        } else {
            extra["nodes"] = array_of(&kept_extras);
        }
        if extra.is_empty() {
            doc.remove("tsui-extra");
        }
    }

    if kept.is_empty() {
        doc.remove("exits");
        if let Some(extra) = doc.get_mut("tsui-extra").and_then(Item::as_table_mut) {
            extra.remove("generated");
            extra.remove("compatible");
            extra.remove("source");
        }
    }
    if let Some(active) = get_str(&doc, "active") {
        let active = active.trim();
        let still_valid = !active.is_empty()
            && kept
                .iter()
                .filter_map(|uri| parse_node(uri).ok())
                .any(|meta| meta.name == active);
        if !still_valid {
            if let Some(first) = kept.iter().filter_map(|uri| parse_node(uri).ok()).next() {
                doc["active"] = value(first.name);
            } else {
                doc.remove("active");
            }
        }
    }
    write_doc(path, &doc)?;
    Ok(json!({"ok": true, "removed": removed_nodes + removed_extras}))
}

fn decode_fragment(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extra_label(uri: &str) -> String {
    if uri.starts_with('{')
        && let Ok(val) = serde_json::from_str::<Value>(uri)
        && let Some(name) = val["proxies"]
            .get(0)
            .and_then(|v| v["name"].as_str())
            .filter(|s| !s.is_empty())
    {
        return name.to_owned();
    }
    uri.rsplit_once('#')
        .map(|p| p.1)
        .filter(|s| !s.is_empty())
        .map(decode_fragment)
        .or_else(|| uri.split_once("://").map(|p| p.0.to_owned()))
        .unwrap_or_default()
}

/// 按节点名称删除单个节点（支持手动节点与订阅节点）。
pub fn remove_node(path: &Path, name: &str) -> Result<Value, String> {
    let target = name.trim();
    if target.is_empty() {
        return Err("缺少节点名称".into());
    }
    let stripped = target
        .rsplit_once(" [")
        .map(|(head, _)| head.trim())
        .unwrap_or(target);
    let mut doc = read_doc(path)?;
    let existing = strings(doc.get("nodes"));
    let mut removed_uri: Option<String> = None;
    let mut kept = Vec::with_capacity(existing.len());
    for uri in existing {
        let matched = removed_uri.is_none()
            && parse_node(&uri).is_ok_and(|meta| meta.name == target || meta.name == stripped);
        if matched {
            removed_uri = Some(uri);
        } else {
            kept.push(uri);
        }
    }
    let mut removed_extra: Option<String> = None;
    if removed_uri.is_none() {
        let existing_extras = extras(&doc, "nodes");
        let mut kept_extras = Vec::with_capacity(existing_extras.len());
        for uri in existing_extras {
            let label = extra_label(&uri);
            let matched = removed_extra.is_none()
                && (label == target
                    || label == stripped
                    || target.starts_with(&format!("{label} [")));
            if matched {
                removed_extra = Some(uri);
            } else {
                kept_extras.push(uri);
            }
        }
        if let Some(ref removed) = removed_extra
            && let Some(extra) = doc.get_mut("tsui-extra").and_then(Item::as_table_mut)
        {
            if kept_extras.is_empty() {
                extra.remove("nodes");
            } else {
                extra["nodes"] = array_of(&kept_extras);
            }
            let sub_extras: Vec<String> = extras(&doc, "subscribed")
                .into_iter()
                .filter(|u| u != removed)
                .collect();
            if let Some(extra) = doc.get_mut("tsui-extra").and_then(Item::as_table_mut) {
                if sub_extras.is_empty() {
                    extra.remove("subscribed");
                } else {
                    extra["subscribed"] = array_of(&sub_extras);
                }
                if extra.is_empty() {
                    doc.remove("tsui-extra");
                }
            }
        }
    }
    if removed_uri.is_none() && removed_extra.is_none() {
        return Err(format!("找不到节点 {target}"));
    }
    if let Some(ref removed) = removed_uri {
        doc["nodes"] = array_of(&kept);
        if kept.is_empty() {
            doc.remove("exits");
            if let Some(extra) = doc.get_mut("tsui-extra").and_then(Item::as_table_mut) {
                extra.remove("generated");
                extra.remove("compatible");
                extra.remove("source");
            }
        }
        let sub_nodes: Vec<String> = strings(
            doc.get("subscription")
                .and_then(Item::as_table)
                .and_then(|table| table.get("nodes")),
        )
        .into_iter()
        .filter(|u| u != removed)
        .collect();
        if let Some(sub) = doc.get_mut("subscription").and_then(Item::as_table_mut) {
            sub["nodes"] = array_of(&sub_nodes);
        }
        if let Some(active) = get_str(&doc, "active") {
            let active = active.trim();
            let still_valid = !active.is_empty()
                && kept
                    .iter()
                    .filter_map(|uri| parse_node(uri).ok())
                    .any(|meta| meta.name == active);
            if !still_valid {
                if let Some(first) = kept.iter().filter_map(|uri| parse_node(uri).ok()).next() {
                    doc["active"] = value(first.name);
                } else {
                    doc.remove("active");
                }
            }
        }
    }
    write_doc(path, &doc)?;
    Ok(json!({"ok": true, "removed": 1, "name": target}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tsui-offline-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("yamabiko.toml")
    }

    #[cfg(windows)]
    #[test]
    fn rust_proxy_publishes_settings_and_nodes_without_go_exits() {
        let path = temp_config("rust-proxy");
        let original =
            "mode='proxy'\nsocks-listen='127.0.0.1:19360'\nnodes=['socks5://127.0.0.1:19002#A']\n";
        fs::write(&path, original).unwrap();
        let staged = path.with_extension("staged");
        let before = managed_source(&path).unwrap();
        fs::write(&staged, before.replace("19360", "19361")).unwrap();
        publish_settings(&path, &staged, &before).unwrap();
        let after = read_doc(&path).unwrap();
        assert_eq!(
            get_str(&after, "socks-listen").as_deref(),
            Some("127.0.0.1:19361")
        );
        assert_eq!(strings(after.get("nodes")), ["socks5://127.0.0.1:19002#A"]);
        assert!(!path.with_extension("tsui-nodes.toml").exists());

        publish_nodes(&path, &staged).unwrap();
        assert!(path.with_extension("tsui-nodes.toml").is_file());
        let saved = read_doc(&path).unwrap();
        assert_eq!(strings(saved.get("nodes")), ["socks5://127.0.0.1:19002#A"]);
        assert!(strings(saved.get("exits")).is_empty());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn proxy_roundtrip_keeps_private_nodes_and_auth() {
        let path = temp_config("proxy-roundtrip");
        fs::write(
            &path,
            "mode='proxy'\npassword='alpha'\nexits=['original=127.0.0.1:19001']\n",
        )
        .unwrap();
        add_node(&path,"tsubasa://alpha@127.0.0.1:19002#A\ntsubasa://beta@127.0.0.1:19002#A\ntrojan://private@127.0.0.1:19003#A").unwrap();
        let main = fs::read_to_string(&path).unwrap();
        assert!(
            !main.contains("tsui-extra")
                && !main.contains("nodes")
                && !main.contains("beta")
                && !main.contains("private")
        );
        let doc = read_doc(&path).unwrap();
        assert_eq!(strings(doc.get("nodes")).len(), 3);
        assert_eq!(strings(doc.get("exits")).len(), 2);
        assert_eq!(extras(&doc, "nodes").len(), 1);
        assert!(!node_list(&path).unwrap().to_string().contains("beta"));
        write_doc(&path, &doc).unwrap();
        assert_eq!(managed_source(&path).unwrap(), doc.to_string());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn adds_nodes_and_keeps_active_valid() {
        let path = temp_config("node");
        fs::write(&path, crate::config::WINDOWS_DEFAULT_CONFIG).unwrap();
        assert_eq!(provider(&path).unwrap()["configured"], false);
        assert!(node_list(&path).unwrap().as_array().unwrap().is_empty());
        let added = add_node(
            &path,
            "tsubasa://secret@example.org:443?transport=tcp&obfs=tls#Main",
        )
        .unwrap();
        assert_eq!(added["name"], "Main");
        let raw = fs::read_to_string(&path).unwrap();
        let doc = raw.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["active"].as_str(), Some("Main"));
        assert_eq!(doc["nodes"].as_array().unwrap().len(), 1);
        assert!(raw.contains("tsubasa://secret@example.org:443"));
        let nodes = node_list(&path).unwrap();
        assert_eq!(nodes[0]["name"], "Main");
        assert_eq!(nodes[0]["transport"], "tcp");
        assert_eq!(nodes[0]["ok"], false);
        assert!(
            add_node(
                &path,
                "tsubasa://secret@example.org:443?transport=tcp&obfs=tls#Main"
            )
            .is_err()
        );
        assert!(add_node(&path, "tsubasa://other@example.org:443#Main").is_err());
        assert!(add_node(&path, "https://not-a-node").is_err());
        assert!(add_node(&path, "tsubasa://example.org:443#NoPassword").is_err());
        assert!(add_node(&path, "tsubasa://pass@example.org#NoPort").is_err());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn imports_node_batches_without_partial_writes() {
        let path = temp_config("node-batch");
        fs::write(&path, crate::config::WINDOWS_DEFAULT_CONFIG).unwrap();
        let a = "tsubasa://fixture@a.example:443#A";
        let b = "tsubasa://fixture@b.example:443#B";
        let c = "tsubasa://fixture@c.example:443#C";
        let batch = add_node(&path, &format!(" \r\n{a}\r\n{b}\r\n{a}\r\n")).unwrap();
        assert_eq!(batch["added"], 2);
        assert_eq!(batch["skipped"], 1);
        let batch = add_node(&path, &format!("{b}\n{c}")).unwrap();
        assert_eq!(batch["added"], 1);
        assert_eq!(batch["skipped"], 1);
        let doc = read_doc(&path).unwrap();
        assert_eq!(strings(doc.get("nodes")), [a, b, c]);
        assert_eq!(get_str(&doc, "active").as_deref(), Some("A"));
        let before = fs::read(&path).unwrap();
        let next = "tsubasa://fixture@d.example:443#D";
        for invalid in ["https://example.org", "tsubasa://fixture@x.example:443#D"] {
            let error = add_node(&path, &format!("{next}\n\n{invalid}")).unwrap_err();
            assert!(error.starts_with("第 3 行"), "{error}");
            assert_eq!(fs::read(&path).unwrap(), before);
        }
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn installs_default_rules_on_first_import_and_preserves_overrides() {
        let path = temp_config("windows-default-rules");
        fs::write(&path, crate::config::WINDOWS_DEFAULT_CONFIG).unwrap();
        add_node(
            &path,
            "tsubasa://fixture@a.example:443#A\ntsubasa://fixture@b.example:443#B",
        )
        .unwrap();
        let mut doc = read_doc(&path).unwrap();
        let rows = strings(doc["route"].get("rules"));
        let mut order = Vec::new();
        for row in rows
            .iter()
            .rev()
            .filter(|row| is_windows_provider_rule(row))
        {
            let target = row.rsplit_once(',').unwrap().1;
            if !order.contains(&target) {
                order.push(target);
            }
        }
        assert_eq!(
            order,
            [
                "cn-ai", "ai", "block", "youtube", "google", "telegram", "github", "netflix",
                "media", "social", "games", "non-cn"
            ]
        );
        assert!(rows.contains(&format!("list,{PROVIDER_BASE}google-deepmind.list,ai")));
        assert!(rows.contains(&format!("list,{PROVIDER_BASE}youtube.list,youtube")));
        assert!(rows.contains(&format!("list,{PROVIDER_BASE}category-ads.list,block")));
        assert!(rows.contains(&format!("list,{PROVIDER_BASE}category-ai-cn.list,cn-ai")));
        assert!(rows.contains(&"suffix,kimi.ai,cn-ai".to_owned()));
        assert!(rows.contains(&"suffix,qwen.ai,cn-ai".to_owned()));
        assert!(!rows.contains(&"suffix,deepseek.com,ai".to_owned()));
        assert_eq!(
            rows.iter().filter(|r| *r == "suffix,kimi.ai,cn-ai").count(),
            1
        );
        assert!(strings(doc["route"].get("direct")).contains(&"192.168.0.0/16".to_owned()));
        assert_eq!(doc["lanes"]["ai"].as_str(), Some("A"));
        doc["lanes"]["ai"] = value("B");
        let rules = doc["route"]["rules"].as_array_mut().unwrap();
        rules.push("domain,gemini.google.com,ai");
        rules.push("full,gemini.google.com,direct");
        assert_eq!(merge_windows_rules(&mut doc).unwrap(), 0);
        assert_eq!(doc["lanes"]["ai"].as_str(), Some("B"));
        assert!(
            strings(doc["route"].get("rules"))
                .contains(&"full,gemini.google.com,direct".to_owned())
        );
        assert!(
            !strings(doc["route"].get("rules")).contains(&"domain,gemini.google.com,ai".to_owned())
        );
        write_doc(&path, &doc).unwrap();
        let folder = path.parent().unwrap().join("fetched");
        fs::create_dir(&folder).unwrap();
        let (_, _, cache) = windows_providers().next().unwrap();
        let saved = folder.join(cache);
        fs::write(&saved, "example.org\n").unwrap();
        expire_default_rule_cache(&path).unwrap();
        assert_eq!(fs::read_to_string(&saved).unwrap(), "example.org\n");
        assert_eq!(
            fs::metadata(&saved).unwrap().modified().unwrap(),
            UNIX_EPOCH
        );
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn parses_plain_and_base64_subscriptions() {
        let plain = b"# comment\ntsubasa://p1@a.example:443#A\n\ntsubasa://p2@b.example:8443?transport=tcp#B\n";
        let nodes = parse_subscription(plain).unwrap();
        assert_eq!(nodes.len(), 2);
        let encoded = base64::engine::general_purpose::STANDARD.encode(plain);
        let wrapped = format!("{}\n{}", &encoded[..12], &encoded[12..]);
        assert_eq!(parse_subscription(wrapped.as_bytes()).unwrap(), nodes);
        assert!(parse_subscription(b"no nodes here").is_err());
        assert!(parse_subscription(b"tsubasa://bad@host:443?transport=quic#X").is_err());
    }

    #[test]
    fn subscription_merge_keeps_manual_nodes_and_replaces_old_subscription() {
        let path = temp_config("sub");
        fs::write(&path, crate::config::WINDOWS_DEFAULT_CONFIG).unwrap();
        add_node(&path, "tsubasa://own@manual.example:443#Manual").unwrap();
        let apply = |uris: &[&str], url: &str| {
            let mut doc = read_doc(&path).unwrap();
            let existing_nodes = strings(doc.get("nodes"));
            let previous: std::collections::HashSet<String> = strings(
                doc.get("subscription")
                    .and_then(Item::as_table)
                    .and_then(|table| table.get("nodes")),
            )
            .into_iter()
            .collect();
            let own: Vec<String> = existing_nodes
                .iter()
                .filter(|uri| !previous.contains(*uri))
                .cloned()
                .collect();
            let fetched: Vec<String> = uris.iter().map(|uri| (*uri).to_owned()).collect();
            doc["nodes"] = array_of(&merge_unique(&own, &fetched));
            let sub = table(&mut doc, "subscription").unwrap();
            sub["url"] = value(url);
            sub["updated"] = value(rfc3339_now());
            sub["nodes"] = array_of(&fetched);
            write_doc(&path, &doc).unwrap();
        };
        apply(
            &["tsubasa://a@a.example:443#A", "tsubasa://b@b.example:443#B"],
            "https://sub.example/one",
        );
        let doc = read_doc(&path).unwrap();
        assert_eq!(strings(doc.get("nodes")).len(), 3);
        assert_eq!(provider(&path).unwrap()["nodes"], 2);
        apply(&["tsubasa://c@c.example:443#C"], "https://sub.example/two");
        let doc = read_doc(&path).unwrap();
        let nodes = strings(doc.get("nodes"));
        assert_eq!(nodes.len(), 2);
        assert!(nodes.iter().any(|n| n.ends_with("#Manual")));
        assert!(nodes.iter().any(|n| n.ends_with("#C")));
        assert_eq!(provider(&path).unwrap()["nodes"], 1);
        assert_eq!(
            get_str(&doc, "subscription.url").as_deref(),
            Some("https://sub.example/two")
        );
        let raw = fs::read_to_string(&path).unwrap();
        let parsed: toml_edit::DocumentMut = raw.parse().unwrap();
        assert_eq!(parsed["active"].as_str(), Some("Manual"));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn first_gateway_import_seeds_linux_groups_for_node_and_subscription() {
        let path = temp_config("gateway-first-import");
        let initial = "control = '127.0.0.1:19349'\n[gateway]\nenabled = true\n";
        let uri = "tsubasa://fixture@gateway.example:443#Default";
        let verify = || {
            let doc = read_doc(&path).unwrap();
            assert_eq!(doc["active"].as_str(), Some("Default"));
            let lanes = doc["lanes"].as_table().unwrap();
            assert_eq!(lanes.len(), 11);
            for (_, exit) in lanes.iter() {
                assert_eq!(exit.as_str(), Some("Default"));
            }
            let rules = strings(doc["route"].get("rules"));
            assert!(rules.iter().any(|rule| rule == "suffix,google.com,google"));
            assert!(rules.iter().any(|rule| rule == "suffix,kimi.ai,cn-ai"));
            assert_eq!(
                rules
                    .iter()
                    .filter(|rule| *rule == "suffix,kimi.ai,cn-ai")
                    .count(),
                1
            );
            assert!(!rules.iter().any(|rule| rule.starts_with("list,")));
        };

        fs::write(&path, initial).unwrap();
        add_node(&path, uri).unwrap();
        verify();

        fs::write(&path, initial).unwrap();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/nodes", server.server_addr());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let request = server
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                request
                    .respond(tiny_http::Response::from_string(uri))
                    .unwrap();
            });
            subscribe(&path, Some(&url)).unwrap();
        });
        verify();
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn formats_rfc3339_utc() {
        let now = rfc3339_now();
        assert_eq!(now.len(), 20, "{now}");
        assert!(now.ends_with('Z'));
        assert!(now.starts_with("20"));
    }

    #[test]
    fn removes_subscription_and_individual_nodes() {
        let path = temp_config("remove-nodes-sub");
        let cfg = r#"mode='proxy'
active='SubA'
nodes=['tsubasa://a@127.0.0.1:19001#ManualA','tsubasa://b@127.0.0.1:19002#SubA','tsubasa://c@127.0.0.1:19003#SubB']
[subscription]
url='https://example.invalid/sub'
updated='2026-12-30T00:00:00Z'
nodes=['tsubasa://b@127.0.0.1:19002#SubA','tsubasa://c@127.0.0.1:19003#SubB']
"#;
        fs::write(&path, cfg).unwrap();
        let one = remove_node(&path, "SubA").unwrap();
        assert_eq!(one["removed"], 1);
        let doc = read_doc(&path).unwrap();
        assert_eq!(get_str(&doc, "active").as_deref(), Some("ManualA"));
        assert_eq!(strings(doc.get("nodes")).len(), 2);

        let sub = remove_subscription(&path).unwrap();
        assert_eq!(sub["removed"], 1);
        let doc = read_doc(&path).unwrap();
        assert!(doc.get("subscription").is_none());
        assert_eq!(
            strings(doc.get("nodes")),
            ["tsubasa://a@127.0.0.1:19001#ManualA"]
        );

        let last = remove_node(&path, "ManualA").unwrap();
        assert_eq!(last["removed"], 1);
        let doc = read_doc(&path).unwrap();
        assert!(strings(doc.get("nodes")).is_empty());
        assert!(get_str(&doc, "active").is_none());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
