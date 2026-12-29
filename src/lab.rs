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

pub fn project(raw: &str, control: SocketAddr, active: &str) -> Result<Projection, String> {
    let raw = raw.trim_start_matches('\u{feff}');
    let input = raw
        .parse::<DocumentMut>()
        .map_err(|_| "Yamabiko 配置不是有效的 TOML")?;
    if !crate::config::is_proxy_config(raw) {
        return Err("TsuLab 试点仅支持代理模式，请先将 Yamabiko 配置为代理模式".into());
    }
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
    let password = input
        .get("password")
        .and_then(Item::as_str)
        .unwrap_or_default();
    let mut entries = BTreeMap::new();
    for uri in input
        .get("nodes")
        .and_then(Item::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
    {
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
    for ((name, endpoint, transport, _), (mut url, mut supported)) in entries {
        if name.chars().any(char::is_control) || name.len() > 256 {
            continue;
        }
        let label = if counts.get(&name).copied().unwrap_or(0) > 1 {
            supported &= endpoints.get(&(name.clone(), endpoint.clone())) == Some(&1);
            format!("{name} [{endpoint}]")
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
        nodes.push(json!({"name":label,"transport":transport,"supported":supported,"ok":false,"rtt_ms":null}));
    }
    let current = if active.is_empty() {
        let previous = input
            .get("active")
            .and_then(Item::as_str)
            .unwrap_or_default();
        names
            .iter()
            .find(|name| name.as_str() == previous)
            .or_else(|| {
                names
                    .iter()
                    .find(|name| Some(name.as_str()) == legacy_default)
            })
            .or_else(|| names.first())
            .ok_or("没有可用于 TsuLab 的基础 Tsubasa 节点，请先导入兼容节点")?
    } else {
        names
            .iter()
            .find(|name| name.as_str() == active)
            .ok_or("TsuLab 当前节点已不可用，请重新选择节点")?
    };
    let mut config = DocumentMut::new();
    config["mode"] = value("proxy");
    config["socks-listen"] = value(listen.to_string());
    config["control"] = value(control.to_string());
    config["nodes"] = value(urls);
    config["active"] = value(current.as_str());
    Ok(Projection {
        config,
        nodes,
        proxy_address: listen,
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
        assert!(project(&raw.replace("proxy", "adapter"), port, "pilot").is_err());
        assert_eq!(LABEL, "TsuLab（Rust · 实验性）");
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
