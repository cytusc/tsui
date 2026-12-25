use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
};
use toml_edit::{Array, DocumentMut, Item, Table, value};

/// 非分组的内置直连例外：中国区站点、国内 CDN 与国内服务。
/// `domain` 用于上游列表含精确条目的域名（精确条目优先于同名后缀），其余使用 `suffix`。
const BUILTIN_DIRECT: &[(&str, &str)] = &[
    ("suffix", "xn--ngstr-lra8j.com"),
    ("domain", "redirector.xn--ngstr-lra8j.com"),
    ("suffix", "google.cn"),
    ("suffix", "googleapis.cn"),
    ("suffix", "gstatic.cn"),
    ("suffix", "ggpht.cn"),
    ("suffix", "googlecnapps.cn"),
    ("suffix", "gstaticcnapps.cn"),
    ("suffix", "gkecnapps.cn"),
    ("suffix", "doubleclick.cn"),
    ("suffix", "g.cn"),
    ("suffix", "gvt1-cn.com"),
    ("suffix", "gvt2-cn.com"),
    ("domain", "googleapis-cn.com"),
    ("suffix", "googleapis-cn.com"),
    ("domain", "avail.googleflights.net"),
    ("suffix", "avail.googleflights.net"),
    ("suffix", "265.com"),
    ("suffix", "bluearchive-cn.com"),
    ("suffix", "yostar.net"),
    ("suffix", "yostar.cn"),
    ("suffix", "csgo.com.cn"),
    ("suffix", "dota2.com.cn"),
    ("suffix", "dl.steam.clngaa.com"),
    ("suffix", "st.dl.bscstorage.net"),
    ("suffix", "st.dl.eccdnx.com"),
    ("suffix", "gstore.val.manlaxy.com"),
    ("suffix", "client-update.queniuqe.com"),
    ("domain", "lv.queniujq.cn"),
    ("domain", "xz.pphimalayanrt.com"),
    ("suffix", "linkedin.cn"),
    ("suffix", "pool.ntp.org"),
    ("suffix", "microsoftuwp.com"),
    ("suffix", "shortconn.im.qcloud.com"),
    ("suffix", "universalbeijingresort.com"),
    ("suffix", "galaxyappstore.com"),
    ("suffix", "ru.ccb.com"),
];

/// 上游 `category-ai-!cn` 仍会收录的国内 AI 国际域名。
/// 这些域名用显式后缀规则覆盖回「国内AI」组，其余国内 AI 走 `category-ai-cn` 列表。
const CN_AI_OVERRIDES: &[&str] = &[
    "kimi.ai",
    "moonshot.ai",
    "qwen.ai",
    "qwen.com",
    "qwenlm.ai",
    "minimax.io",
    "qoder.com",
    "kling.ai",
    "coze.com",
    "marscode.com",
    "trae.ai",
    "tabbit.ai",
    "tapnow.ai",
];

pub(crate) fn builtin_cn_ai() -> &'static [&'static str] {
    CN_AI_OVERRIDES
}

fn catalog() -> impl Iterator<
    Item = (
        &'static str,
        &'static str,
        impl Iterator<Item = &'static str>,
    ),
> {
    include_str!("../deploy/groups.txt")
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?, words.next()?, words))
        })
}

pub fn label(name: &str) -> &str {
    catalog()
        .find(|(id, _, _)| *id == name)
        .map_or(name, |(_, label, _)| label)
}

/// 是否为 `deploy/groups.txt` 中的内置分流组。
pub fn is_builtin(name: &str) -> bool {
    catalog().any(|(id, _, _)| id.eq_ignore_ascii_case(name))
}

/// TSUI 维护的分流组展示名与排序，保存在配置文件同目录的 `yamabiko.labels.json`。
///
/// Yamabiko 的 `[lanes]` 键只接受 ASCII 小写名称，中文组名与「国内直连」等界面顺序
/// 无法直接写入 `yamabiko.toml`，因此由面板作为内核配置的侧车元数据持久化。
#[derive(Clone, Debug, Default)]
pub struct LaneMeta {
    pub labels: BTreeMap<String, String>,
    pub order: Vec<String>,
}

fn meta_path(config: &Path) -> PathBuf {
    config.with_file_name("yamabiko.labels.json")
}

pub fn read_meta(config: Option<&Path>) -> LaneMeta {
    let mut meta = LaneMeta::default();
    let Some(path) = config.map(meta_path) else {
        return meta;
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return meta;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return meta;
    };
    if let Some(labels) = value.get("labels").and_then(|v| v.as_object()) {
        for (id, label) in labels {
            if let Some(label) = label.as_str() {
                let label = label.trim();
                if !label.is_empty() {
                    meta.labels.insert(id.clone(), label.to_owned());
                }
            }
        }
    }
    if let Some(order) = value.get("order").and_then(|v| v.as_array()) {
        for id in order {
            if let Some(id) = id.as_str()
                && !id.is_empty()
                && !meta.order.iter().any(|seen| seen == id)
            {
                meta.order.push(id.to_owned());
            }
        }
    }
    meta
}

pub fn write_meta(config: &Path, meta: &LaneMeta) -> Result<(), String> {
    let labels = meta
        .labels
        .iter()
        .map(|(id, label)| (id.clone(), serde_json::Value::String(label.clone())))
        .collect::<serde_json::Map<_, _>>();
    let value = serde_json::json!({"labels": labels, "order": meta.order});
    let raw = serde_json::to_string_pretty(&value)
        .map_err(|error| format!("无法保存分流组名称：{error}"))?;
    fs::write(meta_path(config), format!("{raw}\n"))
        .map_err(|error| format!("无法保存分流组名称：{error}"))
}

/// 把分流组 ID 或显示名（如「国内AI」「国外AI」）解析成配置里的组 ID。
pub fn id_for_label(name: &str) -> Option<&'static str> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    catalog().find_map(|(id, label, _)| {
        (id.eq_ignore_ascii_case(name) || label.eq_ignore_ascii_case(name)).then_some(id)
    })
}

fn builtin_catalog() -> &'static HashMap<&'static str, HashSet<&'static str>> {
    static CATALOG: OnceLock<HashMap<&'static str, HashSet<&'static str>>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut map: HashMap<&'static str, HashSet<&'static str>> = HashMap::new();
        for (id, _, names) in catalog() {
            map.entry(id).or_default().extend(names);
        }
        map
    })
}

pub(crate) fn is_builtin_domain(name: &str, domain: &str) -> bool {
    builtin_catalog()
        .get(name)
        .is_some_and(|names| names.contains(domain))
}

#[cfg(test)]
pub fn builtin(name: &str, rule: &str) -> bool {
    let mut parts = rule.split(',').map(str::trim);
    if parts.next() != Some("suffix") {
        return false;
    }
    let Some(domain) = parts.next() else {
        return false;
    };
    parts.next() == Some(name) && is_builtin_domain(name, domain)
}

pub fn merge(raw: &str) -> Result<String, String> {
    let mut doc = raw.parse::<DocumentMut>().map_err(|_| "无法读取配置")?;
    merge_doc(&mut doc)?;
    Ok(doc.to_string())
}

pub(crate) fn merge_doc(doc: &mut DocumentMut) -> Result<(), String> {
    let active = doc
        .get("active")
        .and_then(Item::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("请先设置默认出口")?
        .to_owned();
    for key in ["lanes", "route"] {
        if !doc
            .entry(key)
            .or_insert(Item::Table(Table::new()))
            .is_table()
        {
            return Err(format!("{key} 必须为独立配置表"));
        }
    }
    for (id, _, _) in catalog() {
        doc["lanes"]
            .as_table_mut()
            .unwrap()
            .entry(id)
            .or_insert(value(active.clone()));
    }
    let rules = doc["route"]
        .as_table_mut()
        .unwrap()
        .entry("rules")
        .or_insert(value(Array::new()))
        .as_array_mut()
        .ok_or("route.rules 必须为数组")?;
    let mut seen: HashSet<String> = rules
        .iter()
        .filter_map(|r| {
            let mut parts = r.as_str()?.split(',').map(str::trim);
            let kind = parts.next()?.to_ascii_lowercase();
            if !matches!(kind.as_str(), "suffix" | "domain" | "full") {
                return None;
            }
            Some(parts.next()?.trim_end_matches('.').to_ascii_lowercase())
        })
        .collect();
    let configured = seen.clone();
    for (kind, domain) in BUILTIN_DIRECT {
        if configured.contains(*domain) {
            continue;
        }
        let rule = format!("{kind},{domain},direct");
        if !rules.iter().any(|r| r.as_str() == Some(rule.as_str())) {
            rules.push(rule);
        }
        seen.insert((*domain).into());
    }
    for (id, _, domains) in catalog() {
        for domain in domains {
            if seen.insert(domain.into()) {
                rules.push(format!("suffix,{domain},{id}"));
            }
        }
    }
    for domain in CN_AI_OVERRIDES {
        if configured.contains(*domain) {
            continue;
        }
        let rule = format!("suffix,{domain},cn-ai");
        if !rules.iter().any(|r| r.as_str() == Some(rule.as_str())) {
            rules.push(rule);
        }
        seen.insert((*domain).into());
    }
    Ok(())
}

pub fn prepare(
    input: &Path,
    output: &Path,
    imports: impl Iterator<Item = String>,
) -> Result<(), String> {
    let mut doc = merge(&fs::read_to_string(input).map_err(|_| "读取配置失败")?)?
        .parse::<DocumentMut>()
        .map_err(|_| "配置解析失败")?;
    for spec in imports {
        let report = crate::rules::add(&mut doc, &spec)?;
        println!("{spec} {report}");
    }
    let updated = doc.to_string();
    if updated.len() > 1048576 {
        return Err("配置超过 1 MiB".into());
    }
    let mut opts = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|_| "请指定尚不存在的输出文件")?;
    file.write_all(updated.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|_| "写入失败".into())
}

#[test]
fn stores_lane_meta_sidecar() {
    let config = std::env::temp_dir().join(format!("tsui-lane-meta-{}.toml", std::process::id()));
    let mut meta = LaneMeta::default();
    meta.labels.insert("g1".to_owned(), "工作".to_owned());
    meta.order = vec!["g1".to_owned(), "domestic".to_owned()];
    write_meta(&config, &meta).unwrap();
    let back = read_meta(Some(&config));
    assert_eq!(back.labels.get("g1").map(String::as_str), Some("工作"));
    assert_eq!(back.order, meta.order);
    let _ = fs::remove_file(meta_path(&config));
    assert!(is_builtin("google"));
    assert!(!is_builtin("g1"));
}

#[test]
fn keeps_overrides_and_is_idempotent() {
    let input = "active='JP'\n[route]\nrules=['suffix,google.com,direct']\n[lanes]\ngithub='HK'\n";
    let out = merge(input).unwrap();
    assert_eq!(out, merge(&out).unwrap());
    assert!(!out.contains("suffix,google.com,google"));
    let d = out.parse::<DocumentMut>().unwrap();
    assert_eq!(d["lanes"]["github"].as_str(), Some("HK"));
    assert_eq!(d["lanes"].as_table().unwrap().len(), 11);
    assert_eq!(label("cn-ai"), "国内AI");
    assert_eq!(label("ai"), "国外AI");
    assert_eq!(id_for_label("国内AI"), Some("cn-ai"));
    assert_eq!(id_for_label("国外AI"), Some("ai"));
    assert!(builtin("youtube", "suffix,youtubei.googleapis.com,youtube"));
    assert!(!builtin("youtube", "suffix,custom.example,youtube"));
    for (kind, domain) in BUILTIN_DIRECT {
        let rule = format!("{kind},{domain},direct");
        assert_eq!(out.matches(&rule).count(), 1, "missing {rule}");
    }
    for domain in CN_AI_OVERRIDES {
        let rule = format!("suffix,{domain},cn-ai");
        assert_eq!(out.matches(&rule).count(), 1, "missing {rule}");
    }
}
