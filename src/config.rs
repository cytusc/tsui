#[cfg(windows)]
use std::path::Path;
use std::{collections::BTreeMap, io::Read, net::Ipv4Addr};
use toml_edit::{Array, DocumentMut, Item, Table, value};

#[allow(dead_code)] // 高级项由 Web 面板通过同一份 Field 映射构造，TUI 二进制里不全部构造
#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    Direct,
    Group,
    Rule,
    App,
    Dns,
    Upstream,
    Compare,
    Mtu,
    TunMtu,
    China,
    Fec,
    Gateway,
    Apps,
    // ── 高级配置（与 tsubasa / yamabiko 的 yamabiko.toml 键一一对应）──
    Transport,
    TcpSni,
    TcpInsecure,
    MaxRate,
    SocksListen,
    Window,
    Policy,
    Calibrate,
    Pmtu,
    Keepalive,
    Hop,
    Reorder,
    ReorderHold,
    ReorderDepth,
    ConnWindow,
    Paths,
    FecGen,
    FecMin,
    FecTarget,
    FecHarq,
    CcEnabled,
    CcCompete,
    ObfsEnabled,
    ObfsPrefix,
    Look,
    LookName,
    TunAddr,
    TunName,
    Domestic,
    RouteIpv6,
    RouteSplit,
    RouteRefresh,
    NamesEnabled,
    NamesAuto,
    NamesRemember,
    NamesDomestic,
    NamesProbe,
    NamesSubnet,
    NamesServeStale,
    StreamsTcp,
    StreamsUdp,
    AppsSmartDns,
    Control,
    Metrics,
    SocksAllow,
    SocksNoKey,
    Verbose,
}

/// 高级配置项的值类型：用于输入校验和写回 TOML 时的类型转换。
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub enum Kind {
    Bool,
    Int(i64, i64),
    Float(f64, f64),
    Text,
    /// 可留空（留空或 `-` 表示删除该键，使用内核默认值）
    Optional,
    Choice(&'static [&'static str]),
    Duration,
    List,
    HostPort,
    Ip,
}

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "直连 IPv4/CIDR",
            Self::Group => "新组 ID（小写英文、数字、-、_）",
            Self::Rule => "域名,组名 / 规则类型,值,组名 / Mihomo 规则或 Sing-box JSON",
            Self::App => "直连应用名",
            Self::Upstream => "过滤 DNS · IPv4[:端口]",
            Self::Compare => "对比域名",
            Self::Dns => "DNS IPv4（逗号分隔，- 清空）",
            Self::Mtu => "MTU",
            Self::TunMtu => "TUN MTU",
            Self::China => "国内直连",
            Self::Fec => "FEC",
            Self::Gateway => "Gateway",
            Self::Apps => "应用分流",
            Self::Transport => "传输方式",
            Self::TcpSni => "TLS SNI",
            Self::TcpInsecure => "跳过证书校验",
            Self::MaxRate => "上行限速",
            Self::SocksListen => "本地代理监听",
            Self::Window => "丢包窗口规避",
            Self::Policy => "窗口规避策略",
            Self::Calibrate => "自动校准丢包窗口",
            Self::Pmtu => "路径 MTU 探测",
            Self::Keepalive => "保活间隔",
            Self::Hop => "会话轮换间隔",
            Self::Reorder => "乱序重排",
            Self::ReorderHold => "乱序等待时长",
            Self::ReorderDepth => "乱序缓存深度",
            Self::ConnWindow => "连接窗口",
            Self::Paths => "并发路径数",
            Self::FecGen => "FEC 组大小",
            Self::FecMin => "FEC 最少修复包",
            Self::FecTarget => "FEC 残留丢包目标",
            Self::FecHarq => "FEC 重传修复（HARQ）",
            Self::CcEnabled => "延迟拥塞控制（实验）",
            Self::CcCompete => "拥塞控制竞争模式",
            Self::ObfsEnabled => "请求混淆",
            Self::ObfsPrefix => "混淆前缀",
            Self::Look => "伪装外观",
            Self::LookName => "伪装站点名",
            Self::TunAddr => "TUN 地址",
            Self::TunName => "TUN 设备名",
            Self::Domestic => "本国直连国家码",
            Self::RouteIpv6 => "IPv6 路由",
            Self::RouteSplit => "适配器接管方式",
            Self::RouteRefresh => "远程列表刷新周期",
            Self::NamesEnabled => "域名智能分流",
            Self::NamesAuto => "自动探测判定",
            Self::NamesRemember => "记住探测结果",
            Self::NamesDomestic => "国内解析器",
            Self::NamesProbe => "隧道探测解析器",
            Self::NamesSubnet => "探测目标网段",
            Self::NamesServeStale => "过期缓存应答时长",
            Self::StreamsTcp => "TCP 流模式",
            Self::StreamsUdp => "UDP 流模式",
            Self::AppsSmartDns => "智能分流 DNS",
            Self::Control => "内核控制接口",
            Self::Metrics => "指标接口",
            Self::SocksAllow => "代理允许网段",
            Self::SocksNoKey => "免密钥设备",
            Self::Verbose => "详细日志",
        }
    }

    /// 高级项在 yamabiko.toml 里的键路径（点号分段），基础项返回 None。
    pub fn toml_key(self) -> Option<&'static str> {
        use Field::*;
        Some(match self {
            Transport => "transport",
            TcpSni => "tcp-sni",
            TcpInsecure => "tcp-insecure",
            MaxRate => "max-rate",
            SocksListen => "socks-listen",
            Window => "window",
            Policy => "policy",
            Calibrate => "calibrate",
            Pmtu => "pmtu",
            Keepalive => "keepalive",
            Hop => "hop",
            Reorder => "reorder",
            ReorderHold => "reorder-hold",
            ReorderDepth => "reorder-depth",
            ConnWindow => "conn-window",
            Paths => "paths",
            FecGen => "fec.gen",
            FecMin => "fec.min",
            FecTarget => "fec.target",
            FecHarq => "fec.harq",
            CcEnabled => "cc.enabled",
            CcCompete => "cc.compete",
            ObfsEnabled => "obfs.enabled",
            ObfsPrefix => "obfs.prefix",
            Look => "look",
            LookName => "look-name",
            TunAddr => "tun-addr",
            TunName => "tun",
            Domestic => "route.domestic",
            RouteIpv6 => "route.ipv6",
            RouteSplit => "route.split",
            RouteRefresh => "route.refresh",
            NamesEnabled => "names.enabled",
            NamesAuto => "names.auto",
            NamesRemember => "names.remember",
            NamesDomestic => "names.domestic",
            NamesProbe => "names.probe",
            NamesSubnet => "names.subnet",
            NamesServeStale => "names.serve-stale",
            StreamsTcp => "streams.tcp",
            StreamsUdp => "streams.udp",
            AppsSmartDns => "apps.smart-dns",
            Control => "control",
            Metrics => "metrics",
            SocksAllow => "socks.allow",
            SocksNoKey => "socks.no-key",
            Verbose => "verbose",
            _ => return None,
        })
    }

    pub fn kind(self) -> Kind {
        use Field::*;
        match self {
            Calibrate | Pmtu | Reorder | FecHarq | CcEnabled | CcCompete | ObfsEnabled
            | NamesEnabled | NamesAuto | NamesRemember | StreamsTcp | StreamsUdp | Verbose => {
                Kind::Bool
            }
            Paths => Kind::Int(1, 16),
            ReorderDepth => Kind::Int(1, 4096),
            FecGen => Kind::Int(2, 64),
            FecMin => Kind::Int(0, 64),
            FecTarget => Kind::Float(0.0, 1.0),
            Transport => Kind::Choice(&["udp", "tcp", "auto", "faketcp", "faketcp-auto"]),
            Policy => Kind::Choice(&["auto", "padup", "split"]),
            RouteSplit => Kind::Choice(&["system", "client"]),
            ObfsPrefix => Kind::Choice(&["none", "tls"]),
            Look => Kind::Choice(&["none", "quic", "tls"]),
            RouteIpv6 => Kind::Choice(&["block", "direct", "tunnel"]),
            Keepalive | RouteRefresh | NamesServeStale | Hop | ReorderHold => Kind::Duration,
            NamesDomestic | NamesProbe | SocksAllow | SocksNoKey => Kind::List,
            SocksListen | Control | Metrics => Kind::HostPort,
            AppsSmartDns => Kind::Ip,
            TcpSni | MaxRate | LookName | ConnWindow => Kind::Optional,
            Window => Kind::Text,
            _ => Kind::Text,
        }
    }
}

fn duration_ok(s: &str) -> bool {
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    !num.is_empty() && num.len() <= 5 && matches!(unit, "ms" | "s" | "m" | "h")
}
fn host_port_ok(s: &str) -> bool {
    let Some((host, port)) = s.rsplit_once(':') else {
        return false;
    };
    !host.trim().is_empty()
        && host.len() <= 64
        && !host.chars().any(|c| c.is_whitespace() || c.is_control())
        && matches!(port.parse::<u16>(), Ok(p) if p > 0)
}
fn ipv4_ok(s: &str) -> bool {
    s.parse::<Ipv4Addr>().is_ok()
}
fn hostname_ok(s: &str) -> bool {
    s.len() <= 253
        && s.split('.').all(|p| {
            !p.is_empty()
                && p.len() <= 63
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}
fn rate_ok(s: &str) -> bool {
    if matches!(s, "0" | "none") {
        return true;
    }
    let Some(unit) = s.chars().last() else {
        return false;
    };
    if !matches!(unit, 'k' | 'K' | 'm' | 'M' | 'g' | 'G') {
        return false;
    }
    let num = &s[..s.len() - unit.len_utf8()];
    !num.is_empty()
        && num
            .parse::<f64>()
            .is_ok_and(|n| n.is_finite() && n > 0.0 && n <= 100_000.0)
}
fn window_ok(s: &str) -> bool {
    if matches!(s, "auto" | "none" | "0") {
        return true;
    }
    let Some((lo, hi)) = s.split_once('-') else {
        return false;
    };
    let (Ok(lo), Ok(hi)) = (lo.parse::<u32>(), hi.parse::<u32>()) else {
        return false;
    };
    lo <= hi
}

fn set_key(d: &mut DocumentMut, key: &str, val: toml_edit::Item) -> Result<(), String> {
    match key.split_once('.') {
        Some((sec, name)) => {
            section(d, sec)?[name] = val;
        }
        None => {
            d[key] = val;
        }
    }
    Ok(())
}

fn drop_key(d: &mut DocumentMut, key: &str) {
    match key.split_once('.') {
        Some((sec, name)) => {
            if let Some(t) = d.get_mut(sec).and_then(Item::as_table_mut) {
                t.remove(name);
            }
        }
        None => {
            d.remove(key);
        }
    }
}

fn patch_advanced(d: &mut DocumentMut, f: Field, raw: &str) -> Result<(), String> {
    let key = f.toml_key().ok_or("不可修改此项")?;
    let s = raw.trim();
    let cleared = s.is_empty() || s == "-";
    let item: toml_edit::Item = match f.kind() {
        Kind::Bool => value(match s {
            "true" | "1" | "on" => true,
            "false" | "0" | "off" => false,
            _ => return Err("无效开关".into()),
        }),
        Kind::Int(lo, hi) => {
            let n = s.parse::<i64>().map_err(|_| "请输入整数")?;
            if !(lo..=hi).contains(&n) {
                return Err(format!("超出范围（{lo}–{hi}）"));
            }
            value(n)
        }
        Kind::Float(lo, hi) => {
            let n = s.parse::<f64>().map_err(|_| "请输入数字")?;
            if !n.is_finite() || !(lo..=hi).contains(&n) {
                return Err(format!("超出范围（{lo}–{hi}）"));
            }
            value(n)
        }
        Kind::Choice(list) => {
            if !list.contains(&s) {
                return Err(format!("可选值：{}", list.join(" / ")));
            }
            value(s.to_string())
        }
        Kind::Duration => {
            if cleared {
                drop_key(d, key);
                return Ok(());
            }
            if !duration_ok(s) {
                return Err("时长格式如 15s、10m、24h".into());
            }
            value(s.to_string())
        }
        Kind::HostPort => {
            if cleared {
                drop_key(d, key);
                return Ok(());
            }
            if !host_port_ok(s) {
                return Err("请输入 地址:端口，如 127.0.0.1:1080".into());
            }
            value(s.to_string())
        }
        Kind::Ip => {
            if !ipv4_ok(s) {
                return Err("请输入 IPv4 地址".into());
            }
            value(s.to_string())
        }
        Kind::List => {
            let mut a = Array::new();
            if !cleared {
                for part in s.split(',') {
                    let p = part.trim();
                    if p.is_empty() {
                        continue;
                    }
                    if p.chars().any(|c| c.is_control() || c.is_whitespace()) {
                        return Err("列表项不能包含空白或控制字符".into());
                    }
                    a.push(p);
                }
            }
            Item::Value(toml_edit::Value::Array(a))
        }
        Kind::Optional => {
            if cleared {
                drop_key(d, key);
                return Ok(());
            }
            if s.chars().any(|c| c.is_control()) || s.len() > 256 {
                return Err("内容过长或包含控制字符".into());
            }
            if matches!(key, "max-rate" | "conn-window") && !rate_ok(s) {
                return Err("限速格式如 30M、500K".into());
            }
            if key == "tcp-sni" && !hostname_ok(s) {
                return Err("请输入域名形式的 SNI".into());
            }
            value(s.to_string())
        }
        Kind::Text => {
            if cleared {
                return Err("此项不能为空".into());
            }
            if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err("不能包含空白或控制字符".into());
            }
            match key {
                "tun-addr" => {
                    let mut parts = s.split(',');
                    let v4 = parts.next().unwrap_or("");
                    let (ip, pfx) = v4.split_once('/').unwrap_or((v4, "24"));
                    if !ipv4_ok(ip) || pfx.parse::<u8>().is_err() {
                        return Err("请输入 IPv4/前缀，如 10.9.0.2/24".into());
                    }
                }
                "tun" => {
                    if s.len() > 15
                        || !s
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    {
                        return Err("设备名限 1–15 位字母、数字、-、_".into());
                    }
                }
                "window" => {
                    if !window_ok(s) {
                        return Err("window 为 auto、none、0 或 LO-HI 区间，如 1200-1300".into());
                    }
                }
                "route.domestic" => {
                    if s != "none" && !(s.len() == 2 && s.chars().all(|c| c.is_ascii_lowercase())) {
                        return Err("国家码为两位小写字母（如 cn、jp），或 none".into());
                    }
                }
                "names.subnet" => {
                    let (ip, pfx) = s.split_once('/').ok_or("请输入网段，如 101.80.0.0/24")?;
                    let bits = pfx.parse::<u8>().map_err(|_| "无效的前缀长度")?;
                    if !ipv4_ok(ip) || !(16..=24).contains(&bits) {
                        return Err("探测网段为 IPv4/16–/24".into());
                    }
                }
                "apps.smart-dns" if !ipv4_ok(s) => return Err("请输入 IPv4 地址".into()),
                _ => {}
            }
            value(s.to_string())
        }
    };
    set_key(d, key, item)?;
    if f == Field::Domestic {
        drop_key(d, "route.china-direct");
    }
    Ok(())
}
#[derive(Clone)]
pub enum Edit {
    Set(Field, String),
    Remove(Field, String),
    Mode(usize),
    ReloadNames,
    ReorderGroups(Vec<String>),
}

impl Edit {
    fn restart_required(&self) -> bool {
        // Yamabiko's config endpoint reloads nameRules and laneRoutingOf.
        !matches!(
            self,
            Self::ReloadNames
                | Self::ReorderGroups(_)
                | Self::Set(Field::Direct | Field::Group | Field::Rule | Field::App, _)
                | Self::Remove(Field::Direct | Field::Rule | Field::App, _)
        )
    }
}

fn section<'a>(d: &'a mut DocumentMut, name: &str) -> Result<&'a mut Table, String> {
    d.entry(name)
        .or_insert(Item::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| format!("无法安全修改 {name} 内联表"))
}

fn set_domestic(d: &mut DocumentMut, enabled: bool, modern: bool) -> Result<(), String> {
    let route = section(d, "route")?;
    if modern {
        let country = if enabled {
            route
                .get("domestic")
                .and_then(Item::as_str)
                .filter(|country| !country.is_empty() && *country != "none")
                .unwrap_or("cn")
                .to_owned()
        } else {
            "none".to_owned()
        };
        route["domestic"] = value(country);
        route.remove("china-direct");
    } else {
        route["china-direct"] = value(enabled);
    }
    Ok(())
}

fn cidr(s: &str) -> Result<String, String> {
    let (ip, prefix) = s.split_once('/').unwrap_or((s, "32"));
    let ip = ip.parse::<Ipv4Addr>().map_err(|_| "请输入 IPv4 地址")?;
    let bits = prefix.parse::<u32>().map_err(|_| "无效的前缀长度")?;
    if !(1..=32).contains(&bits) || ip.to_bits().trailing_zeros() < 32 - bits {
        return Err("请输入对齐的 IPv4 网段或单个 IP".into());
    }
    Ok(format!("{ip}/{bits}"))
}

#[cfg(test)]
pub fn patch(raw: &str, edit: &Edit) -> Result<String, String> {
    patch_report(raw, edit, true, &BTreeMap::new()).map(|v| v.0)
}

pub(crate) fn patch_report(
    raw: &str,
    edit: &Edit,
    modern_domestic: bool,
    labels: &BTreeMap<String, String>,
) -> Result<(String, String), String> {
    use Field::*;
    let mut d = raw
        .parse::<DocumentMut>()
        .map_err(|_| "无法读取当前 TOML")?;
    let mut report = String::new();
    match edit {
        Edit::Set(Group, id) => crate::rules::create(&mut d, id)?,
        Edit::Set(Rule, spec) => report = crate::rules::add_with_labels(&mut d, spec, labels)?,
        Edit::ReloadNames => return Ok((raw.to_owned(), report)),
        Edit::ReorderGroups(order) => {
            if let Some(rules) = d.get_mut("route").and_then(|route| route.get_mut("rules")) {
                let rules = rules.as_array_mut().ok_or("分流规则不是列表")?;
                let mut rows = rules.iter().cloned().collect::<Vec<_>>();
                // 面板从上到下对应 TOML 中从后到前：越靠上的分组优先级越高。
                // 所有目标规则（含自建组的 suffix/keyword/cidr 规则）一起按组连续重排；
                // 不在 order 里的目标视为排在末尾，保留原有相对次序。
                let rank = |row: &toml_edit::Value| {
                    row.as_str()
                        .and_then(|row| row.rsplit_once(','))
                        .and_then(|(_, target)| {
                            order
                                .iter()
                                .position(|id| id == target.trim())
                                .map(|index| order.len() - index)
                        })
                        .unwrap_or(0)
                };
                rows.sort_by_key(rank);
                rules.clear();
                rules.extend(rows);
            }
        }
        Edit::Mode(i) => {
            section(&mut d, "gateway")?["enabled"] = value(*i != 0);
            set_domestic(&mut d, *i == 1, modern_domestic)?;
        }
        Edit::Set(China, s) => {
            set_domestic(&mut d, s.parse().map_err(|_| "无效开关")?, modern_domestic)?;
        }
        Edit::Set(f @ (Fec | Gateway | Apps), s) => {
            let group = match f {
                Fec => "fec",
                Gateway => "gateway",
                _ => "apps",
            };
            section(&mut d, group)?["enabled"] = value(s.parse::<bool>().map_err(|_| "无效开关")?);
        }
        Edit::Set(f @ (Mtu | TunMtu), s) => {
            let n = s.parse::<i64>().map_err(|_| "请输入数字")?;
            if !(576..=9000).contains(&n) {
                return Err("MTU 超出范围".into());
            }
            d[if *f == Mtu { "mtu" } else { "tun-mtu" }] = value(n);
        }
        Edit::Set(Dns, s) => {
            let mut a = Array::new();
            if s != "-" {
                for ip in s.split(',') {
                    a.push(
                        ip.trim()
                            .parse::<Ipv4Addr>()
                            .map_err(|_| "DNS 必须为 IPv4 地址")?
                            .to_string(),
                    );
                }
            }
            d["dns"] = value(a);
        }
        Edit::Set(f, s) if f.toml_key().is_some() => patch_advanced(&mut d, *f, s)?,
        Edit::Set(f, s) | Edit::Remove(f, s) => {
            let (group, name) = match f {
                Direct => ("route", "direct"),
                Rule => ("route", "rules"),
                App => ("apps", "direct"),
                _ => return Err("不可删除此项".into()),
            };
            let a = section(&mut d, group)?
                .entry(name)
                .or_insert(value(Array::new()))
                .as_array_mut()
                .ok_or("此项不是列表")?;
            if matches!(edit, Edit::Remove(..)) {
                let index = a
                    .iter()
                    .position(|e| e.as_str() == Some(s))
                    .ok_or("规则已更改，请刷新")?;
                a.remove(index);
            } else {
                let new = if *f == Direct { cidr(s)? } else { s.clone() };
                if new.is_empty() || a.iter().any(|e| e.as_str() == Some(&new)) {
                    return Err("规则为空或已存在".into());
                }
                a.push(new);
            }
        }
    }
    let updated = d.to_string();
    if updated.len() > 1048576 {
        return Err("导入后超过 1 MiB，未写入".into());
    }
    Ok((updated, report))
}

pub(crate) fn tunnel_random() -> Result<u32, String> {
    let mut bytes = [0; 4];
    getrandom::getrandom(&mut bytes).map_err(|err| format!("无法获取系统随机数：{err}"))?;
    Ok(u32::from_ne_bytes(bytes))
}

pub(crate) fn initial_tun_address(first: u8, last: u8) -> Result<String, String> {
    let count = u32::from(last - first) + 1;
    let host = u32::from(first) + tunnel_random()? % count;
    Ok(format!("10.9.0.{host}/24"))
}

/// 补全 TUN 地址，并按内核配置格式切到网卡模式。
#[allow(dead_code)] // Windows 托盘与测试使用
pub fn enable_tun_config(raw: &str) -> Result<String, String> {
    let mut d = raw
        .parse::<DocumentMut>()
        .map_err(|_| "无法读取当前 TOML")?;
    // Yamabiko 的 [gateway] 局域网网关仅支持 Linux；Windows 上残留该表会导致内核启动即退出。
    #[cfg(windows)]
    d.remove("gateway");
    let has_tun = d
        .get("tun-addr")
        .and_then(Item::as_str)
        .is_some_and(|addr| !addr.trim().is_empty());
    if !has_tun {
        d["tun-addr"] = value(initial_tun_address(10, 99)?);
    }
    if d.get("mode")
        .and_then(Item::as_str)
        .is_some_and(|mode| !mode.is_empty())
    {
        d["mode"] = value("adapter");
    } else {
        d.remove("socks-listen");
    }
    Ok(d.to_string())
}

/// 配置是否为代理（SOCKS/HTTP）模式。
#[allow(dead_code)] // Windows 托盘启动内核与测试使用
pub fn is_proxy_config(raw: &str) -> bool {
    raw.parse::<DocumentMut>().is_ok_and(|d| {
        is_proxy_mode(
            d.get("mode").and_then(Item::as_str),
            d.get("socks-listen").and_then(Item::as_str),
        )
    })
}

pub fn is_proxy_mode(mode: Option<&str>, socks_listen: Option<&str>) -> bool {
    match mode {
        Some("adapter") => false,
        Some("proxy") => true,
        _ => socks_listen.is_some_and(|addr| !addr.trim().is_empty()),
    }
}

/// Windows 独立目录首次启动时生成的 yamabiko 基础配置（不含节点与订阅地址）。
///
/// 用户通过 Web 面板添加节点或订阅后重启内核；配置有效前托盘不会启动内核。
pub const WINDOWS_DEFAULT_CONFIG: &str = include_str!("../deploy/yamabiko-windows.toml");

/// 判断配置是否已包含可供内核握手的节点或出口。
///
/// 返回 `Ok(false)` 表示 TOML 有效但尚未配置节点/出口；解析失败返回错误。
#[allow(dead_code)] // Windows 托盘启动前检查与测试使用
pub fn has_endpoints(raw: &str) -> Result<bool, String> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let doc = raw
        .parse::<DocumentMut>()
        .map_err(|_| "yamabiko.toml 不是有效的 TOML".to_owned())?;
    let nonempty = |key: &str| {
        doc.get(key).is_some_and(|item| {
            item.as_array().is_some_and(|list| {
                list.iter()
                    .any(|value| value.as_str().is_some_and(|s| !s.trim().is_empty()))
            }) || item.as_str().is_some_and(|s| !s.trim().is_empty())
        })
    };
    Ok(nonempty("nodes") || nonempty("exits") || nonempty("server"))
}

/// 初始化缺失或空白的 Windows 配置，并补齐未设置的控制地址。
#[cfg(windows)]
pub fn ensure_windows_config(path: &Path, control: &str) -> Result<(), String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(format!("无法读取 yamabiko 配置：{err}")),
    };
    let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    // 迁移早期 TSUI 使用不存在的本地出口生成的占位配置。
    let legacy_placeholder = cleaned.contains("password = \"tsui-local-placeholder\"")
        && cleaned.contains("exits = [\"main=127.0.0.1:15300\"]");
    let use_default = cleaned.trim().is_empty() || legacy_placeholder;
    let source = if use_default {
        WINDOWS_DEFAULT_CONFIG
    } else {
        cleaned
    };
    let Ok(mut doc) = source.parse::<DocumentMut>() else {
        return Ok(());
    };
    let mut changed = use_default;
    if use_default {
        doc["tun-addr"] = value(initial_tun_address(10, 99)?);
    }
    if doc.remove("gateway").is_some() {
        changed = true;
    }
    let has_control = doc
        .get("control")
        .and_then(Item::as_str)
        .is_some_and(|value| !value.trim().is_empty());
    if !use_default && has_control && !changed {
        return Ok(());
    }
    if use_default || !has_control {
        doc["control"] = toml_edit::value(control);
    }
    std::fs::write(path, doc.to_string()).map_err(|err| format!("无法写入 yamabiko 配置：{err}"))
}

/// 内核未运行时直接修改磁盘上的配置文件，供 Windows 托盘启用 TUN 使用。
#[cfg(windows)]
pub fn enable_tun_file(path: &Path) -> Result<(), String> {
    let raw = std::fs::read_to_string(path).map_err(|_| "无法读取 yamabiko 配置")?;
    let updated = enable_tun_config(&raw)?;
    if updated != raw {
        std::fs::write(path, updated).map_err(|_| "无法写入 yamabiko 配置")?;
    }
    Ok(())
}

pub fn save(agent: &ureq::Agent, base: &str, edit: Edit) -> Result<serde_json::Value, String> {
    let saved = save_many(agent, base, &[edit])?;
    match saved.warning {
        Some(warning) => Err(warning),
        None => Ok(serde_json::Value::String(saved.report)),
    }
}

pub struct ConfigSave {
    pub report: String,
    pub warning: Option<String>,
    pub restart_required: bool,
}

pub fn save_many(agent: &ureq::Agent, base: &str, edits: &[Edit]) -> Result<ConfigSave, String> {
    save_many_with_labels(agent, base, edits, &BTreeMap::new())
}

pub fn save_many_with_labels(
    agent: &ureq::Agent,
    base: &str,
    edits: &[Edit],
    labels: &BTreeMap<String, String>,
) -> Result<ConfigSave, String> {
    let read = || -> Result<String, String> {
        let response = crate::api::control(agent, base, "GET", "/config", &[], &[], None)
            .map_err(|_| "配置读取失败")?;
        if response.status() != 200 {
            return Err("配置读取失败".into());
        }
        let mut raw = String::new();
        response
            .into_reader()
            .take(1048577)
            .read_to_string(&mut raw)
            .map_err(|_| "配置读取失败")?;
        if raw.len() > 1048576 {
            return Err("配置过大".into());
        }
        Ok(raw)
    };
    let raw = read()?;
    #[cfg(windows)]
    {
        if edits.iter().any(|edit| {
            matches!(edit, Edit::Set(Field::Gateway, value) if value.parse::<bool>().unwrap_or(false))
        }) {
            return Err("Windows 版不支持局域网网关（gateway.enabled 仅 Linux 可用）".into());
        }
    }
    let modern_domestic = if edits
        .iter()
        .any(|edit| matches!(edit, Edit::Set(Field::China, _) | Edit::Mode(_)))
    {
        let fields = crate::api::request(
            agent,
            base,
            crate::api::Job::Get(crate::api::Readout::Fields),
        )
        .1?;
        fields["domestic"].is_string()
    } else {
        false
    };
    let mut updated = raw.clone();
    let mut reports = Vec::new();
    let mut restart_required = false;
    for edit in edits {
        let (patched, report) =
            patch_report(&updated, edit, modern_domestic, labels).map_err(|error| match edit {
                Edit::Set(field, _) if edits.len() > 1 => format!("{}：{error}", field.label()),
                _ => error,
            })?;
        restart_required |= patched != updated && edit.restart_required();
        updated = patched;
        if !report.is_empty() {
            reports.push(report);
        }
    }
    // Windows 不支持 Linux 的 [gateway]；清除旧配置或面板误写入的该表，避免重启内核后启动失败。
    #[cfg(windows)]
    if let Ok(mut doc) = updated.parse::<DocumentMut>()
        && doc.remove("gateway").is_some()
    {
        updated = doc.to_string();
        restart_required = true;
    }
    if read()? != raw {
        return Err("配置已变动，请刷新重试".into());
    }
    let result = crate::api::control(
        agent,
        base,
        "POST",
        "/config",
        &[],
        updated.as_bytes(),
        None,
    )
    .map_err(|_| "保存未确认，请刷新检查")?;
    if result.status() >= 400 {
        return Err(format!("内核拒绝配置 HTTP {}", result.status()));
    }
    if result.status() != 200 {
        return Err("保存未确认，请刷新检查".into());
    }
    let mut reply = String::new();
    let _ = result.into_reader().take(1024).read_to_string(&mut reply);
    let warning = reply.split_once("were NOT applied").map(|(_, reason)| {
        let reason = reason.trim_start_matches(':').trim();
        if reason.is_empty() {
            "配置已保存，但名称规则未生效".into()
        } else {
            format!("配置已保存，但名称规则未生效：{reason}")
        }
    });
    Ok(ConfigSave {
        report: reports.join(" · "),
        warning,
        restart_required,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorder_groups_rewrites_all_target_blocks() {
        let raw = r#"
[route]
rules = [
  "suffix,a.example,zijian",
  "suffix,lan,direct",
  "list,https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/google.list,google",
  "list,https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/youtube.list,youtube",
  "keyword,work,zijian",
  "suffix,b.example,zijian",
  "list,https://example.org/custom.list,unlisted",
]
[lanes]
zijian = "JP"
google = "JP"
youtube = "JP"
"#;
        let out = patch(
            raw,
            &Edit::ReorderGroups(vec![
                "zijian".into(),
                "domestic".into(),
                "google".into(),
                "direct".into(),
                "youtube".into(),
            ]),
        )
        .unwrap();
        let doc = out.parse::<DocumentMut>().unwrap();
        let rows = doc["route"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row.as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                "list,https://example.org/custom.list,unlisted",
                "list,https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/youtube.list,youtube",
                "suffix,lan,direct",
                "list,https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/google.list,google",
                "suffix,a.example,zijian",
                "keyword,work,zijian",
                "suffix,b.example,zijian",
            ]
        );
    }
}
