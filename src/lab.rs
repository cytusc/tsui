//! Configuration projection for the Windows tsu-lab pilot.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, net::SocketAddr};
use toml_edit::{Array, DocumentMut, Item, value};

pub const ID: &str = "tsu-lab";
pub const LABEL: &str = "TsuLab（Rust · 实验性）";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Selection {
    pub kernel: String,
    pub legacy_version: String,
    pub active: String,
}

impl Selection {
    pub fn lab(&self) -> bool {
        self.kernel == ID
    }
}

pub struct Projection {
    pub config: DocumentMut,
    pub nodes: Vec<Value>,
    pub proxy_address: SocketAddr,
}

pub fn tun_policy(input: &DocumentMut) -> Result<(), String> {
    for key in ["rules", "dns", "tun-addr", "gateway"] {
        if input
            .get(key)
            .is_some_and(|v| !v.as_array().is_some_and(Array::is_empty))
        {
            return Err(format!("TsuLab TUN 无法继承 {key}，保留原内核"));
        }
    }
    for section in ["route", "apps", "names", "streams"] {
        let Some(table) = input.get(section) else {
            continue;
        };
        for (key, item) in table
            .as_table_like()
            .ok_or_else(|| format!("{section} 格式无效"))?
            .iter()
        {
            let supported = match (section, key) {
                ("route", "direct") => item
                    .as_array()
                    .is_some_and(|a| a.iter().all(|v| v.as_str().is_some())),
                ("route", "rules") | ("apps", "direct") => {
                    item.as_array().is_some_and(Array::is_empty)
                }
                ("route", "refresh") => true,
                ("route", "ipv6") => item.as_str() == Some("direct"),
                ("route", "china-direct") => item.as_bool() == Some(false),
                ("names", "enabled") => item.as_bool() == Some(true),
                _ => false,
            };
            if !supported {
                return Err(format!(
                    "TsuLab TUN 无法继承 {section}.{key} 分流策略，保留原内核"
                ));
            }
        }
    }
    Ok(())
}

pub fn mode(input: &DocumentMut) -> Result<&'static str, String> {
    let explicit = input
        .get("mode")
        .map(|v| v.as_str().ok_or("运行模式格式无效"))
        .transpose()?;
    if !matches!(explicit, None | Some("" | "adapter" | "proxy")) {
        return Err("无法识别 Yamabiko 运行模式".into());
    }
    Ok(
        if crate::config::is_proxy_mode(explicit, input.get("socks-listen").and_then(Item::as_str))
        {
            "proxy"
        } else {
            "adapter"
        },
    )
}

pub struct Catalog<'a> {
    pub nodes: Vec<Value>,
    names: Vec<String>,
    urls: Array,
    managed: bool,
    legacy_default: Option<&'a str>,
}

#[cfg(test)]
pub fn project(raw: &str, control: SocketAddr, active: &str) -> Result<Projection, String> {
    project_with(raw, control, active, |_| Ok(vec![]))
}

pub fn project_with(
    raw: &str,
    control: SocketAddr,
    active: &str,
    inspect: impl FnOnce(&[String]) -> Result<Vec<Value>, String>,
) -> Result<Projection, String> {
    let raw = raw.trim_start_matches('\u{feff}');
    let input = raw
        .parse::<DocumentMut>()
        .map_err(|_| "Yamabiko 配置不是有效的 TOML")?;
    let mode = mode(&input)?;
    let listen = input
        .get("socks-listen")
        .and_then(Item::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("127.0.0.1:19360")
        .parse::<SocketAddr>()
        .map_err(|_| "TsuLab 需要回环代理监听地址")?;
    if !control.ip().is_ipv4()
        || !control.ip().is_loopback()
        || control.port() == 0
        || !listen.ip().is_loopback()
        || listen.port() == 0
        || listen == control
    {
        return Err("TsuLab 需要不同的回环代理与 IPv4 控制地址".into());
    }
    let Catalog {
        nodes,
        names,
        urls,
        managed,
        legacy_default,
    } = catalog(&input, inspect)?;
    let previous = input
        .get("active")
        .and_then(Item::as_str)
        .unwrap_or_default();
    let active = if active.is_empty() { previous } else { active };
    let selected = |key: &str| {
        nodes
            .iter()
            .find(|node| node["supported"] == true && node["id"] == key)
            .and_then(|node| node["name"].as_str())
    };
    let active = if let Some(id) = active.strip_prefix("@tsui:") {
        selected(id).ok_or("所选节点已变化，请重新选择")?
    } else {
        active
    };
    let current = if active.is_empty() {
        names
            .iter()
            .find(|name| Some(name.as_str()) == legacy_default)
            .or_else(|| names.first())
            .ok_or("没有可用于 TsuLab 的兼容节点")?
    } else {
        names
            .iter()
            .find(|name| name.as_str() == active)
            .ok_or("TsuLab 当前节点已不可用，请重新选择节点")?
    };
    let mut config = DocumentMut::new();
    config["mode"] = value(mode);
    if mode == "adapter" {
        tun_policy(&input)?;
        config["managed-adapter"] = value(true);
        if let Some(direct) = input.get("route").and_then(|r| r.get("direct")) {
            config["managed-direct"] = direct.clone();
        }
        for key in ["tun", "tun-mtu"] {
            if let Some(item) = input.get(key) {
                config[key] = item.clone();
            }
        }
    }
    config["socks-listen"] = value(listen.to_string());
    config["control"] = value(control.to_string());
    config["nodes"] = value(urls);
    if managed {
        config["managed-names"] = value(names.iter().map(String::as_str).collect::<Array>());
    }
    config["active"] = value(current.as_str());
    Ok(Projection {
        config,
        nodes,
        proxy_address: listen,
    })
}

pub fn catalog(
    input: &DocumentMut,
    inspect: impl FnOnce(&[String]) -> Result<Vec<Value>, String>,
) -> Result<Catalog<'_>, String> {
    let password = input
        .get("password")
        .and_then(Item::as_str)
        .unwrap_or_default();
    let salt = input
        .get("tsui-extra")
        .and_then(|t| t.get("salt"))
        .and_then(Item::as_str);
    let identity = |raw: &str| {
        use sha2::{Digest, Sha256};
        static LOCAL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let key = salt.unwrap_or_else(|| {
            LOCAL.get_or_init(|| {
                let mut bytes = [0u8; 32];
                getrandom::getrandom(&mut bytes).expect("randomness unavailable");
                format!("{bytes:x?}")
            })
        });
        let link = if raw.starts_with('{') {
            raw
        } else {
            raw.split('#').next().unwrap_or_default()
        };
        let mut hash = Sha256::new();
        hash.update(key);
        hash.update(link);
        if raw.starts_with("tsubasa://")
            && url::Url::parse(raw).is_ok_and(|u| u.username().is_empty())
        {
            hash.update(password);
        }
        format!("{:x}", hash.finalize())[..24].to_owned()
    };
    let mut entries = BTreeMap::new();
    let mut extra = Vec::new();
    let subscribed = |uri: &str| {
        ["subscription", "tsui-extra"].iter().any(|key| {
            input
                .get(key)
                .and_then(|t| {
                    t.get(if *key == "subscription" {
                        "nodes"
                    } else {
                        "subscribed"
                    })
                })
                .and_then(Item::as_array)
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(uri)))
        })
    };
    for uri in input
        .get("nodes")
        .and_then(Item::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
    {
        if !uri.starts_with("tsubasa://") {
            extra.push(uri.to_owned());
            continue;
        }
        let Ok(mut url) = url::Url::parse(uri) else {
            continue;
        };
        let Some(host) = url.host_str() else { continue };
        let endpoint = format!("{host}:{}", url.port().unwrap_or_default());
        let name = url.fragment().filter(|s| !s.is_empty()).map_or_else(
            || endpoint.clone(),
            |s| {
                url::form_urlencoded::parse(
                    s.replace('+', "%2B")
                        .replace('&', "%26")
                        .replace('=', "%3D")
                        .as_bytes(),
                )
                .next()
                .map_or_else(|| s.to_owned(), |(key, _)| key.into_owned())
            },
        );
        // Allow only plain Tsubasa wire transport. The proxy target is a TCP stream.
        let supported = url.scheme() == "tsubasa"
            && url.port().is_some_and(|p| p > 0)
            && url.query_pairs().all(|(key, val)| match key.as_ref() {
                "transport" => val == "udp",
                "look" => val.is_empty() || val == "none",
                "obfs" => val.is_empty(),
                _ => false,
            })
            && (!url.username().is_empty()
                || (!password.is_empty() && url.set_username(password).is_ok()));
        entries.insert(
            (name, endpoint, url.scheme().to_owned(), uri),
            (url, supported),
        );
    }
    let mut legacy_default = None;
    if input
        .get("nodes")
        .and_then(Item::as_array)
        .is_none_or(Array::is_empty)
    {
        let exits = input.get("exits");
        let server = input.get("server").filter(|_| exits.is_none());
        let plain = matches!(
            input.get("transport").and_then(Item::as_str),
            None | Some("udp")
        ) && matches!(
            input.get("look").and_then(Item::as_str),
            None | Some("" | "none")
        ) && !input
            .get("obfs")
            .and_then(|obfs| obfs.get("enabled"))
            .and_then(Item::as_bool)
            .unwrap_or(false);
        for entry in exits
            .or(server)
            .and_then(Item::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| item.as_str())
            .chain(server.and_then(Item::as_str))
        {
            let (name, endpoint) = if exits.is_some() {
                let Some((name, endpoint)) = entry.split_once('=') else {
                    continue;
                };
                (name.trim(), endpoint.trim())
            } else {
                (entry.trim(), entry.trim())
            };
            if name.is_empty()
                || endpoint.contains(['/', '\\', '?', '#', '@', '%'])
                || endpoint.chars().any(char::is_whitespace)
            {
                continue;
            }
            let Ok(mut url) = url::Url::parse(&format!("tsubasa://{endpoint}")) else {
                continue;
            };
            let supported = plain
                && url.host_str().is_some()
                && url.port().is_some_and(|port| port > 0)
                && !password.is_empty()
                && url.set_username(&password.replace('%', "%25")).is_ok();
            if supported {
                legacy_default.get_or_insert(name);
            }
            entries.insert(
                (
                    name.to_owned(),
                    endpoint.to_owned(),
                    "tsubasa".to_owned(),
                    entry,
                ),
                (url, supported),
            );
        }
    }
    let mut counts = BTreeMap::new();
    let mut endpoints = BTreeMap::new();
    for ((name, endpoint, _, _), (_, supported)) in &entries {
        if *supported {
            *counts.entry(name.clone()).or_insert(0) += 1;
            *endpoints
                .entry((name.clone(), endpoint.clone()))
                .or_insert(0) += 1;
        }
    }
    let mut urls = Array::new();
    let mut names = Vec::new();
    let mut nodes = Vec::new();
    for ((name, endpoint, transport, original), (mut url, mut supported)) in entries {
        if name.chars().any(char::is_control) || name.len() > 256 {
            continue;
        }
        let id = identity(url.as_str());
        let label = if counts.get(&name).copied().unwrap_or(0) > 1 {
            if endpoints.get(&(name.clone(), endpoint.clone())) == Some(&1) {
                format!("{name} [{endpoint}]")
            } else {
                format!("{name} [{endpoint} {}]", &id[..12])
            }
        } else {
            name.clone()
        };
        supported &= !names.contains(&label);
        if supported {
            // Encode literal percent characters before writing the fragment to preserve display identity.
            url.set_fragment(Some(&label.replace('%', "%25")));
            urls.push(url.as_str());
            names.push(label.clone());
        }
        nodes.push(json!({"id":id,"name":label,"transport":transport,"protocol":"Tsubasa","subscribed":subscribed(original),"supported":supported,"ok":false,"rtt_ms":null}));
    }
    for uri in input
        .get("tsui-extra")
        .and_then(|t| t.get("nodes"))
        .and_then(Item::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
    {
        if !extra.iter().any(|e| e == uri) {
            extra.push(uri.to_owned());
        }
    }
    let checked = if extra.is_empty() {
        vec![]
    } else {
        inspect(&extra)?
    };
    let managed = !checked.is_empty();
    for (i, uri) in extra.iter().enumerate() {
        let meta = checked.get(i).unwrap_or(&Value::Null);
        let kind =
            meta["kind"]
                .as_str()
                .unwrap_or_else(|| match uri.split_once("://").map(|p| p.0) {
                    Some(
                        k @ ("vmess" | "vless" | "ss" | "trojan" | "anytls" | "hy2" | "hysteria2"),
                    ) => k,
                    _ => "unknown",
                });
        let endpoint = meta["server"].as_str().unwrap_or("");
        let title = meta["name"]
            .as_str()
            .filter(|v| !v.is_empty())
            .or_else(|| {
                if uri.starts_with('{') {
                    None
                } else {
                    uri.rsplit_once('#').map(|v| v.1)
                }
            })
            .unwrap_or(kind);
        let label = if endpoint.is_empty() {
            format!("{title} [{kind} #{}]", i + 1)
        } else {
            format!("{title} [{kind} {endpoint}]")
        };
        let id = identity(uri);
        let duplicate = checked
            .iter()
            .filter(|other| {
                other["name"] == meta["name"]
                    && other["server"] == meta["server"]
                    && other["kind"] == meta["kind"]
            })
            .count()
            > 1;
        let label = if duplicate {
            format!("{label} [{}]", &id[..12])
        } else {
            label
        };
        let unique = !nodes.iter().any(|n| n["name"] == label);
        let supported = meta.is_object() && unique && label.len() <= 256;
        let reason = if supported {
            ""
        } else if !managed {
            "需新版 TsuLab"
        } else if !unique {
            "节点标识重复"
        } else if kind == "unknown" {
            "协议不支持"
        } else {
            "格式或参数不兼容"
        };
        if supported {
            urls.push(uri.as_str());
            names.push(label.clone());
        }
        nodes.push(json!({"id":id,"name":label,"transport":kind,"protocol":kind,"supported":supported,"reason":reason,"subscribed":subscribed(uri),"ok":false,"rtt_ms":null}));
    }
    if salt.is_some() {
        for node in &mut nodes {
            node["persistent"] = json!(true);
        }
    }
    Ok(Catalog {
        nodes,
        names,
        urls,
        managed,
        legacy_default,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_lab_selection_preserves_legacy_defaults() {
        for raw in [
            "{}",
            r#"{"kernel":"official"}"#,
            r#"{"kernel":"custom"}"#,
            r#"{"kernel":"unknown"}"#,
        ] {
            assert!(!serde_json::from_str::<Selection>(raw).unwrap().lab());
        }
        let selected: Selection =
            serde_json::from_str(r#"{"kernel":"tsu-lab","legacy_version":"310.34-perf.1"}"#)
                .unwrap();
        assert!(selected.lab());
        assert!(
            serde_json::from_str::<Selection>(&serde_json::to_string(&selected).unwrap())
                .unwrap()
                .lab()
        );
    }

    #[test]
    fn managed_tun_policy() {
        let raw = "mode='adapter'\nnodes=['tsubasa://fixture@127.0.0.1:443#A']\n[route]\ndirect=['10.0.0.0/8']";
        let control = "127.0.0.1:19361".parse().unwrap();
        let projected = project(raw, control, "A").unwrap();
        assert_eq!(
            projected.config["managed-direct"][0].as_str(),
            Some("10.0.0.0/8")
        );
        assert!(
            project(&format!("{raw}\nrules=['suffix,lan,direct']"), control, "A")
                .err()
                .unwrap()
                .contains("route.rules")
        );
    }

    #[test]
    fn implicit_modes_and_offline_catalog() {
        let raw = "tun = 'lab0'\ntun-mtu = 1400\nnodes = ['tsubasa://fixture@127.0.0.1:443#A']";
        let control = "127.0.0.1:19361".parse().unwrap();
        let adapter = project(raw, control, "A").unwrap();
        assert_eq!(adapter.config["mode"].as_str(), Some("adapter"));
        assert_eq!(adapter.config["tun"].as_str(), Some("lab0"));
        assert_eq!(adapter.config["tun-mtu"].as_integer(), Some(1400));
        let proxy = format!("{raw}\nsocks-listen = '127.0.0.1:19360'");
        assert_eq!(
            project(&proxy, control, "A").unwrap().config["mode"].as_str(),
            Some("proxy")
        );
        assert!(project(raw, control, "missing").is_err());
        let doc = raw.parse().unwrap();
        assert_eq!(catalog(&doc, |_| Ok(vec![])).unwrap().nodes.len(), 1);
    }

    #[test]
    fn project_filters_protocols_and_preserves_explicit_selection() {
        let raw = r#"
mode = "proxy"
password = "temporary"
nodes = ["tsubasa://127.0.0.1:22880#pilot", "tsubasa://127.0.0.1:22881?transport=tcp#other"]
"#;
        let port = "127.0.0.1:19361".parse().unwrap();
        let projected = project(raw, port, "pilot").unwrap();
        assert_eq!(projected.config["active"].as_str(), Some("pilot"));
        assert_eq!(projected.config["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(
            projected
                .nodes
                .iter()
                .filter(|node| node["supported"] == true)
                .count(),
            1
        );
        assert!(project(raw, port, "other").is_err());
        let tun = project(&raw.replace("proxy", "adapter"), port, "pilot").unwrap();
        assert_eq!(tun.config["mode"].as_str(), Some("adapter"));
        assert_eq!(tun.config["managed-adapter"].as_bool(), Some(true));
        assert_eq!(tun.config["active"].as_str(), Some("pilot"));
        assert!(project(&raw.replace("proxy", "bogus"), port, "pilot").is_err());
        assert_eq!(LABEL, "TsuLab（Rust · 实验性）");
    }

    #[test]
    fn mixed_projection_keeps_ownership_and_isolates_rejected_entries() {
        let raw = r#"mode="proxy"
nodes=["tsubasa://fixture@127.0.0.1:443#A"]
[subscription]
nodes=["tsubasa://fixture@127.0.0.1:443#A","tsubasa://old@127.0.0.1:443#deleted"]
[tsui-extra]
nodes=["trojan://fixture@127.0.0.1:444#A","unknown://invalid#Bad"]
"#;
        let p = project_with(raw, "127.0.0.1:19361".parse().unwrap(), "A", |entries| {
            assert_eq!(entries.len(), 2);
            Ok(vec![
                json!({"name":"A","kind":"trojan","server":"127.0.0.1:444"}),
                Value::Null,
            ])
        })
        .unwrap();
        assert_eq!(p.nodes.len(), 3);
        assert_eq!(p.nodes[0]["subscribed"], true);
        assert_eq!(p.nodes[2]["supported"], false);
        assert_eq!(p.config["managed-names"].as_array().unwrap().len(), 2);
        assert!(p.config.get("subscription").is_none());
    }

    #[test]
    fn different_credentials_keep_distinct_runtime_names() {
        let raw = r#"mode="proxy"
nodes=["tsubasa://alpha@127.0.0.1:443#A","tsubasa://beta@127.0.0.1:443#A"]
[tsui-extra]
salt="fixture"
"#;
        let p = project(raw, "127.0.0.1:19361".parse().unwrap(), "").unwrap();
        assert_eq!(p.config["nodes"].as_array().unwrap().len(), 2);
        assert_ne!(p.nodes[0]["id"], p.nodes[1]["id"]);
        assert_ne!(p.nodes[0]["name"], p.nodes[1]["name"]);
        assert!(!json!(p.nodes).to_string().contains("alpha"));
    }

    #[test]
    fn project_legacy_proxy_exits() {
        let raw = r#"
mode = "proxy"
password = "temporary%20"
exits = ["loopback=127.0.0.1:39461", "v6=[::1]:39461"]
active = "loopback"
"#;
        let control = "127.0.0.1:19361".parse().unwrap();
        let projection = project(raw, control, "").unwrap();
        assert_eq!(projection.config["active"].as_str(), Some("loopback"));
        let nodes = projection.config["nodes"].as_array().unwrap();
        assert_eq!(
            nodes.get(0).and_then(|node| node.as_str()),
            Some("tsubasa://temporary%2520@127.0.0.1:39461#loopback")
        );
        assert_eq!(nodes.len(), 2);
        assert_eq!(projection.proxy_address, "127.0.0.1:19360".parse().unwrap());
        assert!(project(&format!("{raw}\n[obfs]\nenabled = true"), control, "").is_err());
        assert!(project(&format!("{raw}\nlook = \"quic\""), control, "").is_err());
        let server = "mode = \"proxy\"\npassword = \"temporary\"\nserver = \"127.0.0.1:39461\"";
        assert_eq!(
            project(server, control, "").unwrap().config["active"].as_str(),
            Some("127.0.0.1:39461")
        );
    }
}
