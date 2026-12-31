//! Configuration projection for the Windows tsu-lab pilot.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, net::SocketAddr};
use toml_edit::{Array, DocumentMut, Item, value};

pub const ID: &str = "tsu-lab";
pub const LABEL: &str = "TsuLab（Rust）";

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

pub fn tun_policy_issues(input: &DocumentMut) -> Vec<String> {
    let mut issues = Vec::new();
    for key in ["rules", "gateway"] {
        if input
            .get(key)
            .is_some_and(|item| !item.as_array().is_some_and(Array::is_empty))
        {
            issues.push(key.to_owned());
        }
    }
    if let Some(item) = input.get("dns") {
        let valid = item.as_array().is_some_and(|servers| {
            servers.len() <= 8
                && servers.iter().all(|value| {
                    value
                        .as_str()
                        .is_some_and(|s| s.parse::<std::net::Ipv4Addr>().is_ok())
                })
        });
        if !valid {
            issues.push("dns".to_owned());
        }
    }
    if let Some(item) = input.get("tun-addr") {
        let valid = item.as_str().is_some_and(|s| {
            s.split_once('/').is_some_and(|(ip, bits)| {
                ip.parse::<std::net::Ipv4Addr>().is_ok()
                    && bits
                        .parse::<u8>()
                        .is_ok_and(|bits| (1..=30).contains(&bits))
            })
        });
        if !valid {
            issues.push("tun-addr".to_owned());
        }
    }
    if let Some(item) = input.get("lanes") {
        let valid = item.as_table_like().is_some_and(|table| {
            table.iter().all(|(name, value)| {
                !name.trim().is_empty() && value.as_str().is_some_and(|s| !s.trim().is_empty())
            })
        });
        if !valid {
            issues.push("lanes".to_owned());
        }
    }
    for section in ["route", "apps", "names", "streams"] {
        let Some(item) = input.get(section) else {
            continue;
        };
        let Some(table) = item.as_table_like() else {
            issues.push(section.to_owned());
            continue;
        };
        for (key, item) in table.iter() {
            let supported = match (section, key) {
                ("route", "direct") => item
                    .as_array()
                    .is_some_and(|a| a.iter().all(|v| v.as_str().is_some())),
                ("route", "rules") => item
                    .as_array()
                    .is_some_and(|a| a.iter().all(|v| v.as_str().is_some())),
                ("route", "refresh") => true,
                ("route", "ipv6") => {
                    matches!(
                        item.as_str(),
                        Some("" | "direct" | "block" | "proxy" | "tunnel")
                    )
                }
                ("route", "domestic") => matches!(item.as_str(), Some("" | "cn" | "none")),
                ("route", "china-direct") => item.as_bool() == Some(false),
                ("apps", "enabled") => item.as_bool() == Some(false),
                ("apps", "smart-dns") => {
                    table.get("enabled").and_then(Item::as_bool) == Some(false)
                        && item
                            .as_str()
                            .is_some_and(|value| value.parse::<std::net::Ipv4Addr>().is_ok())
                }
                ("apps", "direct" | "smart" | "proxy") => {
                    item.as_array().is_some_and(Array::is_empty)
                }
                ("names", "enabled" | "auto") => item.as_bool().is_some(),
                ("streams", "tcp") => item.as_bool() == Some(true),
                _ => false,
            };
            if !supported {
                issues.push(format!("{section}.{key}"));
            }
        }
    }
    issues
}

pub fn tun_policy(input: &DocumentMut) -> Result<(), String> {
    let issues = tun_policy_issues(input);
    if issues.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "TsuLab TUN 无法继承 {}，保留原内核",
            issues.join("、")
        ))
    }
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
    project_with_selection(raw, control, active, inspect, false)
}

pub fn project_refresh_with(
    raw: &str,
    control: SocketAddr,
    active: &str,
    inspect: impl FnOnce(&[String]) -> Result<Vec<Value>, String>,
) -> Result<Projection, String> {
    project_with_selection(raw, control, active, inspect, true)
}

pub fn project_refresh_from_with(
    raw: &str,
    original: &str,
    control: SocketAddr,
    active: &str,
    mut inspect: impl FnMut(&[String]) -> Result<Vec<Value>, String>,
) -> Result<Projection, String> {
    if active == "direct" || active.starts_with("@tsui:") {
        return project_refresh_with(raw, control, active, inspect);
    }
    let input = original
        .trim_start_matches('\u{feff}')
        .parse::<DocumentMut>()
        .map_err(|_| "Yamabiko 配置不是有效的 TOML")?;
    let old = catalog(&input, &mut inspect)?;
    let selected = match old.active(&input, active) {
        Ok("direct") => "direct".to_owned(),
        Ok(name) => old
            .nodes
            .iter()
            .find(|node| node["supported"] == true && node["name"] == name)
            .and_then(|node| node["id"].as_str())
            .map(|id| format!("@tsui:{id}"))
            .ok_or("无法读取原节点标识")?,
        Err(_) if active.is_empty() && input.get("active").is_none() && old.names.is_empty() => {
            String::new()
        }
        Err(_) => "direct".to_owned(),
    };
    project_refresh_with(raw, control, &selected, inspect)
}

fn project_with_selection(
    raw: &str,
    control: SocketAddr,
    active: &str,
    inspect: impl FnOnce(&[String]) -> Result<Vec<Value>, String>,
    refresh: bool,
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
    let catalog = catalog(&input, inspect)?;
    let current = match catalog.active(&input, active) {
        Ok(current) => current.to_owned(),
        Err(_) if refresh && !catalog.names.is_empty() => "direct".to_owned(),
        Err(error) => return Err(error),
    };
    let Catalog {
        nodes,
        names,
        urls,
        managed,
        ..
    } = catalog;
    let mut config = DocumentMut::new();
    config["mode"] = value(mode);
    if mode == "adapter" {
        tun_policy(&input)?;
        config["managed-adapter"] = value(true);
        if let Some(direct) = input.get("route").and_then(|r| r.get("direct")) {
            config["managed-direct"] = direct.clone();
        }
        for key in [
            "tun", "tun-mtu", "tun-addr", "dns", "lanes", "route", "names",
        ] {
            if let Some(item) = input.get(key) {
                config[key] = item.clone();
            }
        }
        if let Some(ipv6) = config
            .get_mut("route")
            .and_then(|route| route.get_mut("ipv6"))
            && ipv6.as_str() == Some("tunnel")
        {
            *ipv6 = value("proxy");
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

impl Catalog<'_> {
    pub fn active(&self, input: &DocumentMut, active: &str) -> Result<&str, String> {
        let active = if active.is_empty() {
            input
                .get("active")
                .and_then(Item::as_str)
                .unwrap_or_default()
        } else {
            active
        };
        if active == "direct" {
            return Ok("direct");
        }
        if let Some(id) = active.strip_prefix("@tsui:") {
            return self
                .nodes
                .iter()
                .find(|node| node["supported"] == true && node["id"] == id)
                .and_then(|node| node["name"].as_str())
                .ok_or_else(|| "所选节点已变化，请重新选择".into());
        }
        if active.is_empty() {
            self.names
                .iter()
                .find(|name| Some(name.as_str()) == self.legacy_default)
                .or_else(|| self.names.first())
                .map(String::as_str)
                .ok_or_else(|| "没有可用于 TsuLab 的兼容节点".into())
        } else {
            self.names
                .iter()
                .find(|name| name.as_str() == active)
                .map(String::as_str)
                .ok_or_else(|| "TsuLab 当前节点已不可用，请重新选择节点".into())
        }
    }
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
                "look" => val.is_empty() || val == "none" || val == "quic",
                "sni" => {
                    !val.is_empty()
                        && val.len() <= 253
                        && !val.chars().any(|c| c.is_control() || c.is_whitespace())
                }
                "hop" => val.split_once('-').is_some_and(|(a, b)| {
                    a.parse::<u16>().is_ok_and(|a| a > 0)
                        && b.parse::<u16>().is_ok_and(|b| b > 0)
                        && a <= b
                }),
                "obfs" => val.is_empty(),
                // Yamabiko uses ip= during initial configuration, not to dial a node.
                "ip" => val.split_once('/').is_some_and(|(ip, bits)| {
                    ip.parse::<std::net::Ipv4Addr>().is_ok()
                        && bits.parse::<u8>().is_ok_and(|bits| bits <= 32)
                }),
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
        let label = if name == "direct" {
            format!("direct [{endpoint} {}]", &id[..12])
        } else if counts.get(&name).copied().unwrap_or(0) > 1 {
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
        nodes.push(json!({"id":id,"name":label,"transport":transport,"protocol":"Tsubasa","subscribed":subscribed(original),"supported":supported,"udp":supported,"reason":"","ok":false,"rtt_ms":null}));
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
        nodes.push(json!({"id":id,"name":label,"transport":kind,"protocol":kind,"supported":supported,"udp":supported && meta["udp"] == true,"reason":reason,"subscribed":subscribed(uri),"ok":false,"rtt_ms":null}));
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
    fn refresh_resolves_legacy_name_against_original_connection() {
        let control = "127.0.0.1:19361".parse().unwrap();
        let original = "mode='proxy'\nnodes=['tsubasa://fixture@127.0.0.1:443#A']";
        let refresh = |raw: &str, active: &str| {
            project_refresh_from_with(raw, original, control, active, |_| Ok(vec![]))
                .unwrap()
                .config["active"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(refresh(original, "A"), "A");
        assert_eq!(refresh(&original.replace("#A", "#B"), "A"), "B");
        for changed in [
            original.replace(":443", ":444"),
            original.replace("fixture@", "changed@"),
        ] {
            assert_eq!(refresh(&changed, "A"), "direct");
            assert_eq!(refresh(&changed, ""), "direct");
        }
        assert_eq!(refresh(original, "direct"), "direct");
        let initial =
            project_refresh_from_with(original, "mode='proxy'\nnodes=[]", control, "", |_| {
                Ok(vec![])
            })
            .unwrap();
        assert_eq!(initial.config["active"].as_str(), Some("A"));
        assert!(project(&original.replace("#A", "#B"), control, "A").is_err());
    }

    #[test]
    fn refresh_preserves_identity_and_falls_back_to_direct() {
        let control = "127.0.0.1:19361".parse().unwrap();
        let raw = "mode='proxy'\nnodes=['tsubasa://fixture@127.0.0.1:443#A']\n[tsui-extra]\nsalt='fixture'";
        let original = project(raw, control, "A").unwrap();
        let selected = format!("@tsui:{}", original.nodes[0]["id"].as_str().unwrap());
        let refresh = |source: &str, active: &str| {
            project_refresh_with(source, control, active, |_| Ok(vec![]))
        };
        assert_eq!(
            refresh(raw, &selected).unwrap().config["active"].as_str(),
            Some("A")
        );
        for changed in [
            raw.replace(":443", ":444"),
            raw.replace("fixture@", "changed@"),
            raw.replace("#A", "#B"),
        ] {
            let fallback = refresh(&changed, &selected).unwrap();
            // A label-only change retains identity; endpoint or credential changes do not.
            let expected = if changed.contains("#B") {
                "B"
            } else {
                "direct"
            };
            assert_eq!(fallback.config["active"].as_str(), Some(expected));
            assert_eq!(fallback.config["nodes"].as_array().unwrap().len(), 1);
        }
        let stale_name = format!("{raw}\n").replace("#A", "#B");
        assert!(project(&stale_name, control, "A").is_err());
        assert_eq!(
            refresh(&stale_name, "A").unwrap().config["active"].as_str(),
            Some("direct")
        );
        assert_eq!(
            refresh(raw, "direct").unwrap().config["active"].as_str(),
            Some("direct")
        );
        assert_eq!(
            project(raw, control, "direct").unwrap().config["active"].as_str(),
            Some("direct")
        );
        let old_config_active = raw.replace("mode='proxy'", "mode='proxy'\nactive='missing'");
        assert_eq!(
            refresh(&old_config_active, "").unwrap().config["active"].as_str(),
            Some("direct")
        );
        let tun = raw
            .replace("mode='proxy'", "mode='adapter'")
            .replace(":443", ":444");
        let tun = refresh(&tun, &selected).unwrap();
        assert_eq!(tun.config["active"].as_str(), Some("direct"));
        assert_eq!(tun.config["mode"].as_str(), Some("adapter"));
        assert!(refresh("mode='proxy'\nnodes=[]", &selected).is_err());
        assert!(refresh("invalid TOML", &selected).is_err());
    }

    #[test]
    fn direct_named_proxy_has_a_distinct_runtime_label() {
        let raw = "mode='proxy'\nnodes=['tsubasa://fixture@127.0.0.1:443#direct']\n[tsui-extra]\nsalt='fixture'";
        let control = "127.0.0.1:19361".parse().unwrap();
        let projected = project(raw, control, "").unwrap();
        let name = projected.nodes[0]["name"].as_str().unwrap();
        assert_ne!(name, "direct");
        let id = format!("@tsui:{}", projected.nodes[0]["id"].as_str().unwrap());
        assert_eq!(
            project(raw, control, &id).unwrap().config["active"].as_str(),
            Some(name)
        );
        assert_eq!(
            project(raw, control, "direct").unwrap().config["active"].as_str(),
            Some("direct")
        );
    }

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
        let raw = "mode='adapter'\nnodes=['tsubasa://fixture@127.0.0.1:443#A']\n[route]\nipv6='tunnel'\ndirect=['10.0.0.0/8']\nrules=['suffix,lan,direct']\n[lanes]\nlan='A'";
        let control = "127.0.0.1:19361".parse().unwrap();
        let projected = project(raw, control, "A").unwrap();
        assert_eq!(
            projected.config["managed-direct"][0].as_str(),
            Some("10.0.0.0/8")
        );
        assert_eq!(
            projected.config["route"]["rules"][0].as_str(),
            Some("suffix,lan,direct")
        );
        assert_eq!(projected.config["lanes"]["lan"].as_str(), Some("A"));
        assert_eq!(projected.config["route"]["ipv6"].as_str(), Some("proxy"));
        assert!(
            project(&format!("gateway='10.0.0.1'\n{raw}"), control, "A")
                .err()
                .unwrap()
                .contains("gateway")
        );
    }

    #[test]
    fn managed_tun_reports_all_incompatible_policy_fields() {
        let doc = r#"
dns = ['192.0.2.1', '192.0.2.2']
tun-addr = '10.9.0.2/24'
[route]
domestic = 'cn'
ipv6 = 'block'
rules = ['suffix,example.invalid,direct']
[apps]
enabled = false
smart-dns = '192.0.2.3'
direct = []
smart = []
proxy = []
[names]
enabled = true
auto = true
[streams]
tcp = true
[lanes]
fallback = 'example'
"#
        .parse()
        .unwrap();
        assert!(tun_policy_issues(&doc).is_empty());
        let unsupported: DocumentMut = "rules = ['suffix,lan,direct']\ngateway = '10.0.0.1'\n[names]\nenabled = true\nextra = true\n"
            .parse()
            .unwrap();
        assert_eq!(
            tun_policy_issues(&unsupported),
            ["rules", "gateway", "names.extra"]
        );
    }

    #[test]
    fn tsubasa_address_hint_does_not_make_udp_available() {
        let doc = r#"
nodes = ["tsubasa://fixture@127.0.0.1:443?ip=10.9.0.2%2F24#plain"]
active = "plain"
"#
        .parse()
        .unwrap();
        let catalog = catalog(&doc, |_| Ok(vec![])).unwrap();
        assert_eq!(catalog.active(&doc, "").unwrap(), "plain");
        assert_eq!(catalog.nodes[0]["supported"], true);
        assert_eq!(catalog.nodes[0]["udp"], true);
    }

    #[test]
    fn tsubasa_look_options_are_supported() {
        let doc = r#"
nodes = ["tsubasa://fixture@127.0.0.1:443?look=quic&sni=example.com&hop=15000-15999#quic"]
active = "quic"
"#
        .parse()
        .unwrap();
        let catalog = catalog(&doc, |_| Ok(vec![])).unwrap();
        assert_eq!(catalog.nodes[0]["supported"], true);
        assert_eq!(catalog.nodes[0]["udp"], true);
        let projected = project(
            "mode='adapter'\nnodes=['tsubasa://fixture@127.0.0.1:443?look=quic&sni=example.com&hop=15000-15999#quic']",
            "127.0.0.1:19361".parse().unwrap(),
            "quic",
        )
        .unwrap();
        assert!(
            projected.config["nodes"][0]
                .as_str()
                .unwrap()
                .contains("look=quic")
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
        assert_eq!(LABEL, "TsuLab（Rust）");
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
