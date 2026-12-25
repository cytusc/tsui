use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::net::Ipv4Addr;
use toml_edit::{Array, DocumentMut, Item, Table, value};

const GEOSITE_BASE: &str =
    "https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/";
const GEOIP_BASE: &str =
    "https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geoip/";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Matcher {
    Suffix(String),
    Domain(String),
    Keyword(String),
    Cidr(String),
    List(String),
}

#[derive(Clone, Debug)]
struct Candidate {
    matcher: Matcher,
    target: String,
    allow_smart: bool,
    explicit_domain: bool,
}

fn meta_list(base: &str, code: &str) -> String {
    format!("{base}{code}.list")
}

fn normalize_domain(raw: &str) -> Result<String, String> {
    let mut name = raw.trim();
    if let Some(rest) = name.strip_prefix("+.").or_else(|| name.strip_prefix("*.")) {
        name = rest;
    }
    let name = name.trim_matches('.').to_ascii_lowercase();
    if !crate::geo::valid_domain(&name) {
        return Err("请输入有效域名".into());
    }
    Ok(name)
}

fn normalize_keyword(raw: &str) -> Result<String, String> {
    let word = raw.trim().to_ascii_lowercase();
    if word.is_empty() || word.chars().any(char::is_whitespace) || word.len() > 253 {
        return Err("关键词不能为空、不能包含空白，且长度不能超过 253".into());
    }
    Ok(word)
}

fn normalize_cidr(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let (ip, bits) = raw.split_once('/').unwrap_or((raw, "32"));
    let ip = ip
        .parse::<Ipv4Addr>()
        .map_err(|_| "请输入有效的 IPv4 网段，如 1.2.3.0/24".to_string())?;
    let bits = bits
        .parse::<u32>()
        .map_err(|_| "CIDR 前缀长度需为 1–32".to_string())?;
    if !(1..=32).contains(&bits) {
        return Err("CIDR 前缀长度需为 1–32".into());
    }
    let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
    let network = Ipv4Addr::from(ip.to_bits() & mask);
    Ok(format!("{network}/{bits}"))
}

fn normalize_code(raw: &str) -> Result<String, String> {
    let code = raw.trim().to_ascii_lowercase();
    if code.is_empty()
        || code.len() > 64
        || code.starts_with('.')
        || code.ends_with('.')
        || code.contains("..")
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'!' | b'@' | b'.'))
    {
        return Err("请输入有效的规则集分类名（如 steam、category-ai-cn）".into());
    }
    Ok(code)
}

fn normalize_list(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty() || value.chars().any(char::is_whitespace) {
        return Err("请输入规则列表地址".into());
    }
    if let Some(rest) = value.strip_prefix("https://") {
        if rest.is_empty() || rest.starts_with('/') {
            return Err("请输入有效的 HTTPS 规则列表地址".into());
        }
        return Ok(value.to_owned());
    }
    if value.contains("://") {
        return Err("规则列表地址必须使用 HTTPS".into());
    }
    Ok(value.to_owned())
}

fn rule_set_list(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.starts_with("http://") || value.starts_with("https://") {
        return normalize_list(value);
    }
    if value.contains("://") {
        return Err("规则集地址必须使用 HTTPS 或分类名".into());
    }
    if value.ends_with(".srs") {
        return Err("Sing-box 二进制 .srs 规则集无法直接读取，请填写 .list 地址或分类名".into());
    }
    if value.contains('/') || value.ends_with(".list") {
        return normalize_list(value);
    }
    let code = normalize_code(value)?;
    Ok(meta_list(GEOSITE_BASE, &code))
}

fn is_rule_kind(kind: &str) -> bool {
    matches!(
        kind,
        "suffix"
            | "domain-suffix"
            | "domain_suffix"
            | "domain"
            | "full"
            | "keyword"
            | "domain-keyword"
            | "domain_keyword"
            | "cidr"
            | "ip-cidr"
            | "ip_cidr"
            | "ip"
            | "list"
            | "geosite"
            | "geoip"
            | "rule-set"
            | "ruleset"
            | "rule_set"
            | "ip-cidr6"
            | "ip_cidr6"
            | "domain-regex"
            | "domain_regex"
            | "regex"
            | "match"
            | "final"
            | "process-name"
            | "process-path"
            | "process_path"
            | "process_name"
    )
}

fn match_error() -> String {
    "Yamabiko 按最具体规则优先匹配，不支持 MATCH/FINAL 兜底规则；未命中流量走默认出口".into()
}

fn parse_line(line: &str) -> Result<(Vec<Candidate>, usize), String> {
    let raw = line.trim();
    if raw.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() < 2 {
        return Err("请输入 域名,组名、规则类型,值,组名 或 Mihomo/Sing-box 规则".into());
    }
    let mut end = parts.len();
    if end >= 3 && parts[end - 1].eq_ignore_ascii_case("no-resolve") {
        end -= 1;
    }
    let first = parts[0].to_ascii_lowercase();
    if end == 2 {
        if matches!(first.as_str(), "match" | "final") {
            return Err(match_error());
        }
        if is_rule_kind(&first) {
            return Err(format!("规则 {raw} 缺少组名或匹配值"));
        }
        let matcher = Matcher::Suffix(normalize_domain(parts[0])?);
        return Ok((
            vec![Candidate {
                matcher,
                target: parts[1].to_owned(),
                allow_smart: false,
                explicit_domain: true,
            }],
            0,
        ));
    }
    let kind = first;
    let target = parts[end - 1].to_owned();
    let value = if end > 3 {
        if kind == "list" || matches!(kind.as_str(), "rule-set" | "ruleset" | "rule_set") {
            parts[1..end - 1].join(",")
        } else {
            return Err(format!("规则 {raw} 参数过多"));
        }
    } else {
        parts[1].to_owned()
    };
    let single = |matcher: Matcher, allow_smart: bool| {
        Ok((
            vec![Candidate {
                matcher,
                target: target.clone(),
                allow_smart,
                explicit_domain: false,
            }],
            0,
        ))
    };
    match kind.as_str() {
        "suffix" | "domain-suffix" | "domain_suffix" => {
            single(Matcher::Suffix(normalize_domain(&value)?), false)
        }
        "domain" | "full" => single(Matcher::Domain(normalize_domain(&value)?), false),
        "keyword" | "domain-keyword" | "domain_keyword" => {
            single(Matcher::Keyword(normalize_keyword(&value)?), false)
        }
        "cidr" | "ip-cidr" | "ip_cidr" | "ip" => {
            single(Matcher::Cidr(normalize_cidr(&value)?), false)
        }
        "list" => single(Matcher::List(normalize_list(&value)?), false),
        "geosite" => {
            let code = normalize_code(&value)?;
            single(Matcher::List(meta_list(GEOSITE_BASE, &code)), false)
        }
        "geoip" => {
            let code = normalize_code(&value)?;
            single(Matcher::List(meta_list(GEOIP_BASE, &code)), true)
        }
        "rule-set" | "ruleset" | "rule_set" => single(Matcher::List(rule_set_list(&value)?), false),
        "ip-cidr6" | "ip_cidr6" => Ok((Vec::new(), 1)),
        "domain-regex" | "domain_regex" | "regex" => Err("Yamabiko 暂不支持正则域名规则".into()),
        "match" | "final" => Err(match_error()),
        "process-name" | "process-path" | "process-path-regex" | "process_name"
        | "process_path" => Err("Yamabiko 按应用分流，不支持进程名路由规则".into()),
        "ip-asn" | "src-ip-cidr" | "src-ip-cidr6" | "dst-port" | "src-port" | "port"
        | "network" | "inbound" | "sniffer" => Err(format!("Yamabiko 路由规则暂不支持 {kind}")),
        _ => Err(format!(
            "不支持的规则类型 {kind}；支持 suffix/domain/keyword/cidr/list/geosite/geoip 及 Mihomo/Sing-box 写法"
        )),
    }
}

fn json_strings(obj: &Map<String, Value>, key: &str) -> Result<Vec<String>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(vec![s.trim().to_owned()]),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(|s| s.trim().to_owned())
                    .ok_or_else(|| format!("字段 {key} 需为字符串或字符串数组"))
            })
            .collect(),
        Some(_) => Err(format!("字段 {key} 需为字符串或字符串数组")),
    }
}

fn push_candidate(out: &mut Vec<Candidate>, matcher: Matcher, target: &str, allow_smart: bool) {
    out.push(Candidate {
        matcher,
        target: target.to_owned(),
        allow_smart,
        explicit_domain: false,
    });
}

fn parse_singbox_rule(
    obj: &Map<String, Value>,
    out: &mut Vec<Candidate>,
    skipped: &mut usize,
) -> Result<(), String> {
    const ALLOWED: &[&str] = &[
        "action",
        "outbound",
        "domain",
        "domain_suffix",
        "domain_keyword",
        "ip_cidr",
        "geosite",
        "geoip",
        "rule_set",
        "ip_is_private",
        "domain_regex",
        "ip_cidr6",
        "type",
        "method",
    ];
    if let Some(key) = obj.keys().find(|key| !ALLOWED.contains(&key.as_str())) {
        return Err(format!("Sing-box 规则包含暂不支持的字段：{key}"));
    }
    let action = match obj.get("action") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_ascii_lowercase()),
        Some(_) => return Err("Sing-box action 需为字符串".into()),
    };
    let outbound = match obj.get("outbound") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Some(Value::String(_)) => None,
        Some(_) => return Err("Sing-box outbound 需为字符串".into()),
    };
    let target = match action.as_deref() {
        Some("reject") | Some("block") => "block".to_owned(),
        Some("route") | None => outbound.ok_or("Sing-box 规则缺少 outbound")?,
        Some(other) => return Err(format!("Sing-box action={other} 暂不支持")),
    };
    let before = out.len();
    let before_skipped = *skipped;

    for value in json_strings(obj, "domain")? {
        let domain = normalize_domain(&value)?;
        push_candidate(out, Matcher::Domain(domain), &target, false);
    }
    for value in json_strings(obj, "domain_suffix")? {
        let domain = normalize_domain(&value)?;
        push_candidate(out, Matcher::Suffix(domain), &target, false);
    }
    for value in json_strings(obj, "domain_keyword")? {
        let keyword = normalize_keyword(&value)?;
        push_candidate(out, Matcher::Keyword(keyword), &target, false);
    }
    for value in json_strings(obj, "ip_cidr")? {
        if value.contains(':') {
            *skipped += 1;
        } else {
            let cidr = normalize_cidr(&value)?;
            push_candidate(out, Matcher::Cidr(cidr), &target, false);
        }
    }
    for value in json_strings(obj, "geosite")? {
        let code = normalize_code(&value)?;
        push_candidate(
            out,
            Matcher::List(meta_list(GEOSITE_BASE, &code)),
            &target,
            false,
        );
    }
    for value in json_strings(obj, "geoip")? {
        let code = normalize_code(&value)?;
        push_candidate(
            out,
            Matcher::List(meta_list(GEOIP_BASE, &code)),
            &target,
            true,
        );
    }
    for value in json_strings(obj, "rule_set")? {
        let list = rule_set_list(&value)?;
        push_candidate(out, Matcher::List(list), &target, false);
    }
    if let Some(value) = obj.get("ip_is_private") {
        match value {
            Value::Bool(true) => push_candidate(
                out,
                Matcher::List(meta_list(GEOIP_BASE, "private")),
                &target,
                false,
            ),
            Value::Bool(false) | Value::Null => {}
            _ => return Err("字段 ip_is_private 需为布尔值".into()),
        }
    }
    if !json_strings(obj, "domain_regex")?.is_empty() {
        return Err("Yamabiko 暂不支持正则域名规则".into());
    }
    *skipped += json_strings(obj, "ip_cidr6")?.len();
    if out.len() == before && *skipped == before_skipped {
        return Err("Sing-box 规则没有可转换的匹配项".into());
    }
    Ok(())
}

fn parse_singbox(value: &Value) -> Result<(Vec<Candidate>, usize), String> {
    let mut out = Vec::new();
    let mut skipped = 0;
    match value {
        Value::Object(obj) => parse_singbox_rule(obj, &mut out, &mut skipped)?,
        Value::Array(items) if !items.is_empty() => {
            for (i, item) in items.iter().enumerate() {
                let Some(obj) = item.as_object() else {
                    return Err(format!("第 {} 条 Sing-box 规则需为 JSON 对象", i + 1));
                };
                parse_singbox_rule(obj, &mut out, &mut skipped)
                    .map_err(|error| format!("第 {} 条：{error}", i + 1))?;
            }
        }
        Value::Array(_) => return Err("Sing-box 规则 JSON 数组为空".into()),
        _ => return Err("Sing-box 规则需为 JSON 对象或对象数组".into()),
    }
    Ok((out, skipped))
}

fn resolve_target(
    lanes: Option<&Table>,
    raw: &str,
    allow_smart: bool,
    labels: &BTreeMap<String, String>,
) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("缺少分流组".into());
    }
    let mapped = if raw.eq_ignore_ascii_case("reject-drop") {
        "block".to_owned()
    } else if let Some(id) = crate::groups::id_for_label(raw) {
        id.to_ascii_lowercase()
    } else if let Some(id) = labels
        .iter()
        .find(|(_, label)| label.eq_ignore_ascii_case(raw))
        .map(|(id, _)| id.clone())
    {
        id
    } else {
        raw.to_ascii_lowercase()
    };
    match mapped.as_str() {
        "direct" | "proxy" | "block" | "reject" => return Ok(mapped),
        "smart" if allow_smart => return Ok(mapped),
        "smart" => return Err("smart 仅用于 GeoIP 规则".into()),
        _ => {}
    }
    if let Some(lanes) = lanes
        && let Some((key, _)) = lanes
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(&mapped))
    {
        return Ok(key.to_ascii_lowercase());
    }
    Err("分流组不存在，请先创建".into())
}

fn rule_key(line: &str) -> Option<String> {
    let mut parts = line.split(',').map(str::trim);
    let kind = parts.next()?.to_ascii_lowercase();
    let kind = match kind.as_str() {
        "domain-suffix" | "domain_suffix" => "suffix",
        "full" => "domain",
        "domain-keyword" | "domain_keyword" => "keyword",
        "ip" | "ip-cidr" | "ip_cidr" => "cidr",
        other => other,
    };
    let value = parts.next()?;
    let value = if kind == "list" {
        value.to_owned()
    } else {
        value.trim_matches('.').to_ascii_lowercase()
    };
    Some(format!("{kind},{value}"))
}

pub fn create(doc: &mut DocumentMut, id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 32
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        || matches!(id, "direct" | "proxy" | "block" | "reject" | "smart")
    {
        return Err("组名限 1–32 位小写英文、数字、-、_，不能用保留字".into());
    }
    let active = doc
        .get("active")
        .and_then(Item::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("缺少默认节点")?
        .to_string();
    let lanes = doc
        .entry("lanes")
        .or_insert(Item::Table(Table::new()))
        .as_table_mut()
        .ok_or("需要独立的 lanes 表")?;
    if lanes.iter().any(|(k, _)| k.eq_ignore_ascii_case(id)) {
        return Err("组名已存在".into());
    }
    lanes.insert(id, value(active));
    Ok(())
}

pub fn add(doc: &mut DocumentMut, spec: &str) -> Result<String, String> {
    add_with_labels(doc, spec, &BTreeMap::new())
}

pub fn add_with_labels(
    doc: &mut DocumentMut,
    spec: &str,
    labels: &BTreeMap<String, String>,
) -> Result<String, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("请输入 域名,组名、规则类型,值,组名 或 Mihomo/Sing-box 规则".into());
    }
    let (candidates, mut skipped) = if trimmed.starts_with('{') || trimmed.starts_with('[') {
        let value: Value = serde_json::from_str(trimmed)
            .map_err(|error| format!("Sing-box 规则 JSON 解析失败：{error}"))?;
        parse_singbox(&value)?
    } else {
        let lines: Vec<&str> = trimmed
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect();
        if lines.is_empty() {
            return Err("请输入规则".into());
        }
        let mut candidates = Vec::new();
        let mut skipped = 0;
        for (i, line) in lines.iter().enumerate() {
            match parse_line(line) {
                Ok((mut rows, skip)) => {
                    candidates.append(&mut rows);
                    skipped += skip;
                }
                Err(error) if lines.len() == 1 => return Err(error),
                Err(error) => return Err(format!("第 {} 行：{error}", i + 1)),
            }
        }
        (candidates, skipped)
    };
    if candidates.is_empty() {
        if skipped > 0 {
            return Err(format!(
                "没有可用的 IPv4 规则（已跳过 {skipped} 条，Yamabiko 仅支持 IPv4）"
            ));
        }
        return Err("没有可添加的规则".into());
    }
    let legacy_single = candidates.len() == 1 && candidates[0].explicit_domain;
    let lanes = doc.get("lanes").and_then(Item::as_table);
    let mut rows = Vec::with_capacity(candidates.len());
    for candidate in &candidates {
        let target = resolve_target(lanes, &candidate.target, candidate.allow_smart, labels)?;
        let (kind, value) = match &candidate.matcher {
            Matcher::Suffix(domain) => ("suffix", domain.clone()),
            Matcher::Domain(domain) => ("domain", domain.clone()),
            Matcher::Keyword(keyword) => ("keyword", keyword.clone()),
            Matcher::Cidr(cidr) => ("cidr", cidr.clone()),
            Matcher::List(list) => ("list", list.clone()),
        };
        let key = format!(
            "{kind},{}",
            if kind == "list" {
                value.clone()
            } else {
                value.to_ascii_lowercase()
            }
        );
        rows.push((format!("{kind},{value},{target}"), key));
    }
    let rules = doc
        .entry("route")
        .or_insert(Item::Table(Table::new()))
        .as_table_mut()
        .ok_or("需要独立的 route 表")?
        .entry("rules")
        .or_insert(value(Array::new()))
        .as_array_mut()
        .ok_or("rules 必须为数组")?;
    let mut seen: HashSet<String> = rules
        .iter()
        .filter_map(|v| v.as_str())
        .filter_map(rule_key)
        .collect();
    let mut added = 0;
    for (row, key) in rows {
        if !seen.insert(key) {
            skipped += 1;
            continue;
        }
        rules.push(row.as_str());
        added += 1;
    }
    if added == 0 && legacy_single {
        return Err("域名规则已存在，请先删除原规则".into());
    }
    Ok(format!("新增 {added} 条，跳过 {skipped} 条"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> DocumentMut {
        "[active]\n[lanes]\nwork = \"JP\"\nai = \"JP\"\ncn-ai = \"HK\"\n"
            .replace("[active]\n", "")
            .parse()
            .unwrap()
    }

    fn rules(doc: &DocumentMut) -> Vec<String> {
        doc["route"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn accepts_native_and_mihomo_rules() {
        let mut doc = config();
        add(&mut doc, "DOMAIN-SUFFIX,Example.COM,work").unwrap();
        add(&mut doc, "DOMAIN,www.example.com,direct").unwrap();
        add(&mut doc, "DOMAIN-KEYWORD,Tracker,block").unwrap();
        add(&mut doc, "IP-CIDR,1.2.3.4/24,work,no-resolve").unwrap();
        add(&mut doc, "GEOSITE,category-ai-cn,国内AI").unwrap();
        add(&mut doc, "GEOIP,CN,work").unwrap();
        add(&mut doc, "RULE-SET,https://example.com/MyList.list,work").unwrap();
        add(&mut doc, "list,lists/custom.list,work").unwrap();
        assert_eq!(
            rules(&doc),
            [
                "suffix,example.com,work",
                "domain,www.example.com,direct",
                "keyword,tracker,block",
                "cidr,1.2.3.0/24,work",
                "list,https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/category-ai-cn.list,cn-ai",
                "list,https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geoip/cn.list,work",
                "list,https://example.com/MyList.list,work",
                "list,lists/custom.list,work",
            ]
        );
    }

    #[test]
    fn resolves_custom_lane_labels() {
        let mut doc = config();
        let mut labels = BTreeMap::new();
        labels.insert("work".to_owned(), "工作".to_owned());
        add_with_labels(&mut doc, "DOMAIN-SUFFIX,example.org,工作", &labels).unwrap();
        assert_eq!(rules(&doc), ["suffix,example.org,work"]);
    }

    #[test]
    fn accepts_multi_line_and_singbox_rules() {
        let mut doc = config();
        let report = add(
            &mut doc,
            "DOMAIN-SUFFIX,a.example,work\n# comment\nDOMAIN-SUFFIX,b.example,work",
        )
        .unwrap();
        assert_eq!(report, "新增 2 条，跳过 0 条");
        let report = add(
            &mut doc,
            r#"{"domain_suffix":["c.example"],"domain":["www.c.example"],"domain_keyword":["track"],"ip_cidr":["192.0.2.1/24","2001:db8::/32"],"geosite":["steam"],"outbound":"ai"}"#,
        )
        .unwrap();
        assert_eq!(report, "新增 5 条，跳过 1 条");
        let rows = rules(&doc);
        assert!(rows.contains(&"suffix,c.example,ai".to_owned()));
        assert!(rows.contains(&"domain,www.c.example,ai".to_owned()));
        assert!(rows.contains(&"keyword,track,ai".to_owned()));
        assert!(rows.contains(&"cidr,192.0.2.0/24,ai".to_owned()));
        assert!(rows.contains(&"list,https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/steam.list,ai".to_owned()));
    }

    #[test]
    fn validates_rules_and_duplicates() {
        let mut doc = config();
        add(&mut doc, "example.org,work").unwrap();
        assert_eq!(
            add(&mut doc, "example.org,work").unwrap_err(),
            "域名规则已存在，请先删除原规则"
        );
        assert!(add(&mut doc, "example.org,missing").is_err());
        assert!(add(&mut doc, "example.org,smart").is_err());
        assert!(add(&mut doc, "IP-CIDR6,2001:db8::/32,work").is_err());
        assert!(add(&mut doc, "DOMAIN-REGEX,^ads\\.,direct").is_err());
        assert!(add(&mut doc, "MATCH,PROXY").is_err());
        assert!(
            add(
                &mut doc,
                r#"{"domain_suffix":["a.example"],"port":443,"outbound":"work"}"#
            )
            .is_err()
        );
        assert!(add(&mut doc, "http://example.com/list.txt,work").is_err());
    }
}
