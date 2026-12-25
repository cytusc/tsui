use serde_json::Value;
use std::{net::Ipv4Addr, sync::Arc};

pub struct Preview {
    pub lines: Vec<String>,
    pub row: Option<usize>,
    pub address: String,
    pub rule: String,
    pub target: String,
    pub group: String,
    pub configured: Option<String>,
    pub active: Option<String>,
    pub dns: Option<String>,
    pub caveat: Option<String>,
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn split(rule: &str) -> Option<(&str, &str, &str)> {
    let mut parts = rule.splitn(3, ',').map(str::trim);
    Some((parts.next()?, parts.next()?, parts.next()?))
}

fn suffix(name: &str, zone: &str) -> bool {
    name == zone
        || name
            .strip_suffix(zone)
            .is_some_and(|head| head.ends_with('.'))
}

// DNS relay exports exact and suffix rules only, with its own normalization.
fn domain_match(rule: &str, name: &str, relay: bool) -> Option<(u8, usize)> {
    let (kind, value, _) = split(rule)?;
    let lower;
    let value = if value.bytes().any(|b| b.is_ascii_uppercase()) {
        lower = value.to_ascii_lowercase();
        lower.as_str()
    } else {
        value
    };
    let zone = if relay {
        value
    } else {
        let value = value.strip_prefix('*').unwrap_or(value);
        value.strip_prefix('+').unwrap_or(value)
    }
    .trim_matches('.');
    if kind.eq_ignore_ascii_case("domain") || kind.eq_ignore_ascii_case("full") {
        (name == zone).then_some((3, zone.len()))
    } else if kind.eq_ignore_ascii_case("suffix") || kind.eq_ignore_ascii_case("domain-suffix") {
        suffix(name, zone).then_some((2, zone.len()))
    } else if !relay
        && (kind.eq_ignore_ascii_case("keyword") || kind.eq_ignore_ascii_case("domain-keyword"))
        && name.contains(value)
    {
        Some((1, 0))
    } else {
        None
    }
}

fn domain_rule<'a>(name: &str, rules: &'a [Value], relay: bool) -> Option<(usize, u8, &'a str)> {
    rules
        .iter()
        .enumerate()
        .filter_map(|(i, rule)| {
            let text = rule.as_str()?;
            let (kind, length) = domain_match(text, name, relay)?;
            // Explicit duplicate domains use the last rule, while keywords use the first.
            let order = if kind == 1 { usize::MAX - i } else { i };
            Some(((kind, length, order), (i, kind, text)))
        })
        .max_by_key(|(priority, _)| *priority)
        .map(|(_, rule)| rule)
}

fn local_name(name: &str) -> bool {
    !name.contains('.')
        || [
            "local",
            "lan",
            "localhost",
            "home.arpa",
            "internal",
            "in-addr.arpa",
            "ip6.arpa",
        ]
        .iter()
        .any(|zone| suffix(name, zone))
}

fn addr_rule<'a>(
    ip: Ipv4Addr,
    rules: &'a [Value],
    lanes: &Value,
) -> Option<(usize, &'a str, &'a str)> {
    let matches = rules.iter().enumerate().filter_map(|(i, rule)| {
        let text = rule.as_str()?;
        let (kind, cidr, target) = split(text)?;
        if !matches!(
            kind.to_ascii_lowercase().as_str(),
            "cidr" | "ip-cidr" | "ip"
        ) {
            return None;
        }
        Some((crate::trace::cidr_bits(cidr, ip)?, i, text, target))
    });
    // The packet policy uses the first matching non-lane rule. Lane CIDRs
    // use longest prefix, with ties in configuration order.
    matches
        .clone()
        .find(|(_, _, _, target)| lanes[target.to_ascii_lowercase()].is_null())
        .or_else(|| matches.max_by_key(|(bits, i, _, _)| (*bits, usize::MAX - i)))
        .map(|(_, i, text, target)| (i, text, target))
}

pub fn build(
    address: &str,
    saved: &Value,
    running: &Value,
    gateway_cn: Option<impl FnOnce() -> Arc<[String]>>,
) -> Result<Preview, &'static str> {
    let name = address.trim().trim_end_matches('.').to_ascii_lowercase();
    let ip = name.parse::<Ipv4Addr>().ok();
    if ip.is_none()
        && !crate::geo::valid_domain(&name)
        && (name.contains('.') || !crate::geo::valid_domain(&format!("{name}.test")))
    {
        return Err("请输入域名或 IPv4 地址");
    }
    let rules = list(&saved["route_rules"]);
    let direct = list(&saved["direct"]);
    let offset = 2 + direct.len();
    let china = saved["china_direct"].as_bool().unwrap_or(true);
    let lanes = &saved["lanes"];
    let mut caveat = None;
    let mut dns = None;
    let (rule, target, row) = if let Some(ip) = ip {
        if let Some((i, text)) = direct.iter().enumerate().find_map(|(i, item)| {
            let text = item.as_str()?;
            crate::trace::cidr_bits(text, ip).map(|_| (i, text))
        }) {
            (text, "direct", Some(i + 2))
        } else {
            if china {
                caveat = Some("实际 IPv4 还需检查内核的国内网段");
            }
            if let Some((i, text, target)) = addr_rule(ip, rules, lanes) {
                (text, target, Some(offset + i))
            } else if china {
                ("未命中配置网段", "", None)
            } else {
                ("未命中配置网段", "proxy", None)
            }
        }
    } else {
        let local = local_name(&name);
        let mut domestic = false;
        if let Some(cn_rules) = gateway_cn {
            let dns_rule = domain_rule(&name, rules, true);
            domestic = !local
                && dns_rule.is_none()
                && china
                && saved["domestic"].as_str().unwrap_or("cn") == "cn"
                && (suffix(&name, "cn")
                    || cn_rules()
                        .iter()
                        .any(|r| domain_match(r, &name, true).is_some()));
            let explicit_direct = dns_rule.is_some_and(|(_, _, r)| {
                split(r).is_some_and(|(_, _, target)| target.eq_ignore_ascii_case("direct"))
            });
            dns = Some(if local || domestic || explicit_direct {
                "过滤上游"
            } else {
                "过滤上游 → 隧道解析"
            });
        }
        let names_enabled = saved["names_enabled"] != false;
        let matched = names_enabled
            .then(|| domain_rule(&name, rules, false))
            .flatten()
            .and_then(|(i, kind, text)| Some((i, kind, text, split(text)?.2)));
        let has_list = names_enabled
            && rules
                .iter()
                .filter_map(Value::as_str)
                .any(|r| split(r).is_some_and(|(kind, _, _)| kind.eq_ignore_ascii_case("list")));
        match matched {
            Some((i, 3, text, target)) => (text, target, Some(offset + i)),
            _ if has_list => {
                caveat = Some("外部域名列表以 yamabiko 加载结果为准");
                ("需核对外部域名列表", "", None)
            }
            Some((i, _, text, target)) => (text, target, Some(offset + i)),
            None if local => ("局域网名称", "", None),
            None if domestic => {
                caveat = Some("国内域名使用过滤上游，最终直连取决于解析后的 IPv4");
                ("国内直连设置", "", Some(0))
            }
            None => {
                caveat = Some("实际连接还取决于解析地址和网关状态");
                ("未命中已保存的域名规则", "proxy", None)
            }
        }
    };
    let target = target.to_ascii_lowercase();
    let (group, configured, active) = match target.as_str() {
        "direct" => ("直连", None, None),
        "block" | "reject" => ("拦截", None, None),
        "smart" => ("智能分流", None, None),
        "" => ("由连接决定", None, None),
        "proxy" => (
            "漏网之鱼",
            saved["active"].as_str(),
            running["active"].as_str(),
        ),
        lane => (
            crate::groups::label(lane),
            lanes[lane].as_str(),
            list(&running["lanes"])
                .iter()
                .find(|entry| entry["name"] == lane)
                .and_then(|entry| entry["exit"].as_str()),
        ),
    };
    let mut lines = vec![
        format!("地址  {name}"),
        format!("规则  {rule}"),
        format!("目标  {group}"),
    ];
    if let Some(node) = configured.filter(|n| !n.is_empty()) {
        lines.push(format!("已保存节点  {node}"));
    }
    if let Some(node) = active.filter(|n| !n.is_empty()) {
        lines.push(format!("运行中节点  {node}"));
    }
    if let Some(path) = dns {
        lines.push(format!("网关 DNS A  {path}"));
    }
    if let Some(note) = caveat {
        lines.push(note.into());
    }
    Ok(Preview {
        lines,
        row,
        address: name,
        rule: rule.to_owned(),
        target: target.clone(),
        group: group.to_owned(),
        configured: configured.filter(|n| !n.is_empty()).map(str::to_owned),
        active: active.filter(|n| !n.is_empty()).map(str::to_owned),
        dns: dns.map(str::to_owned),
        caveat: caveat.map(str::to_owned),
    })
}
