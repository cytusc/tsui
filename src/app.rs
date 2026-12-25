use crate::api::{
    Job, Kind,
    Readout::{self, *},
    Reply,
};
use crate::config::{Edit, Field};
use crate::home::Entry;
use crossterm::event::KeyCode::*;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::Sender,
    time::Instant,
};

pub const TABS: [&str; 6] = ["概览", "连接", "日志", "规则", "Provider", "设置"];
pub const LEVELS: [&str; 3] = ["全部", "警告及错误", "错误"];
#[derive(PartialEq, Clone, Copy)]
pub enum Mode {
    Main,
    Picker,
    Search,
    Url,
    Confirm,
    Interval,
    Policy,
    Strategy,
    Address,
    Preview,
    Editing(Field),
    Apply,
}

pub struct App {
    pub tab: usize,
    pub mode: Mode,
    pub linux_gateway: bool,
    pub help: bool,
    pub input: String,
    pub filter: String,
    pub events: bool,
    pub dns_view: bool,
    pub dns_panel: bool,
    pub preview: Option<crate::preview::Preview>,
    pub dns_info: Value,
    pub sel: [usize; 6],
    pub pick: usize,
    pub lane: Option<String>,
    pub level: usize,
    pub interval: u64,
    pub change: Option<Edit>,
    pub data: HashMap<Readout, Value>,
    pub errors: HashMap<Readout, String>,
    pub pending: HashSet<Readout>,
    queued: HashSet<Readout>,
    pub busy: bool,
    pub notice: String,
    pub rates: [u64; 2],
    sample: Option<(Instant, [u64; 2])>,
    tx: Sender<Job>,
    pub page: usize,
    home_cache: Vec<Entry>,
    pub(crate) rule_index: crate::trace::RuleIndex,
    pub(crate) recent_index: HashMap<u32, Vec<String>>,
    log_cache: Vec<String>,
    trace_rows: Vec<String>,
    trace_targets: Vec<Option<usize>>,
    trace_rev: u64,
    trace_seen_rev: u64,
    trace_filter: String,
    trace_dns_view: bool,
    #[cfg(test)]
    trace_builds: usize,
}
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => "—".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "开" } else { "关" }.into(),
        _ => v.to_string(),
    }
}
pub fn bytes(n: u64) -> String {
    let mut x = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB"] {
        if x < 1024.0 || unit == "TiB" {
            return format!("{x:.1} {unit}");
        }
        x /= 1024.0;
    }
    unreachable!()
}
fn log_line(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    if [
        "://",
        "password",
        "token",
        "authorization",
        "secret",
        "api_key",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return "[含地址或凭据的日志已隐藏]".into();
    }
    s.to_owned()
}
impl App {
    pub fn new(tx: Sender<Job>) -> Self {
        let mut app = Self {
            tab: 0,
            mode: Mode::Main,
            linux_gateway: cfg!(target_os = "linux"),
            help: false,
            input: String::new(),
            filter: String::new(),
            events: false,
            dns_view: false,
            dns_panel: false,
            preview: None,
            dns_info: Value::Null,
            sel: [usize::MAX, 0, usize::MAX, 0, 0, 0],
            lane: None,
            pick: 0,
            level: 0,
            interval: 2,
            change: None,
            data: HashMap::new(),
            errors: HashMap::new(),
            pending: HashSet::new(),
            queued: HashSet::new(),
            busy: false,
            notice: String::new(),
            rates: [0; 2],
            sample: None,
            tx,
            page: 10,
            home_cache: Vec::new(),
            rule_index: crate::trace::RuleIndex::default(),
            recent_index: HashMap::new(),
            log_cache: Vec::new(),
            trace_rows: Vec::new(),
            trace_targets: Vec::new(),
            trace_rev: 0,
            trace_seen_rev: 0,
            trace_filter: String::new(),
            trace_dns_view: false,
            #[cfg(test)]
            trace_builds: 0,
        };
        app.rebuild_derived();
        app
    }
    pub fn home(&self) -> Vec<Entry> {
        self.home_cache.clone()
    }
    pub fn home_entries(&self) -> &[Entry] {
        &self.home_cache
    }
    pub fn cached_rows(&self) -> Option<&[String]> {
        if self.dns_panel
            || matches!(
                self.mode,
                Mode::Picker | Mode::Strategy | Mode::Policy | Mode::Interval
            )
        {
            return None;
        }
        match self.tab {
            1 => Some(self.trace_rows.as_slice()),
            2 if !self.events => Some(self.log_cache.as_slice()),
            _ => None,
        }
    }
    fn build_log_rows(&self) -> Vec<String> {
        let v = self.get(Logs);
        v["lines"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|n| {
                let s = n["text"].as_str()?;
                let l = s.to_lowercase();
                let err = ["error", "fail", "timeout", "fatal", "错误"]
                    .iter()
                    .any(|k| l.contains(k));
                let warn = l.contains("warn") || l.contains("警告");
                (self.level == 0 || err || self.level == 1 && warn).then(|| log_line(s))
            })
            .collect()
    }
    fn rebuild_home(&mut self) {
        let home = self.build_home();
        self.home_cache = home;
    }
    fn rebuild_rule_index(&mut self) {
        let index = crate::trace::RuleIndex::build(self.get(Fields));
        self.rule_index = index;
    }
    fn rebuild_recent_index(&mut self) {
        let index = crate::trace::recent_index(self.get(Names));
        self.recent_index = index;
    }
    fn rebuild_log_cache(&mut self) {
        let rows = self.build_log_rows();
        self.log_cache = rows;
    }
    fn rebuild_trace_cache(&mut self) {
        #[cfg(test)]
        {
            self.trace_builds += 1;
        }
        let traced = self.traced();
        self.trace_rows.clear();
        self.trace_targets.clear();
        self.trace_rows.reserve(traced.len());
        self.trace_targets.reserve(traced.len());
        for (line, target) in traced {
            self.trace_rows.push(line);
            self.trace_targets.push(target);
        }
        self.trace_filter.clear();
        self.trace_filter.push_str(&self.filter);
        self.trace_dns_view = self.dns_view;
        self.trace_seen_rev = self.trace_rev;
    }
    pub(crate) fn sync_trace_cache(&mut self) {
        if self.tab != 1 {
            return;
        }
        if self.trace_seen_rev != self.trace_rev
            || self.trace_filter != self.filter
            || self.trace_dns_view != self.dns_view
        {
            self.rebuild_trace_cache();
        }
    }
    #[cfg(test)]
    pub(crate) fn trace_builds(&self) -> usize {
        self.trace_builds
    }
    fn rebuild_derived(&mut self) {
        self.rebuild_home();
        self.rebuild_rule_index();
        self.rebuild_recent_index();
        self.rebuild_log_cache();
        self.rebuild_trace_cache();
    }
    pub fn get(&self, r: Readout) -> &Value {
        self.data.get(&r).unwrap_or(&Value::Null)
    }
    pub fn source(&self) -> Readout {
        match self.mode {
            Mode::Picker => Nodes,
            _ => [Status, Connections, Logs, Fields, Provider, Fields][self.tab],
        }
    }
    fn fetch(&mut self, r: Readout) {
        if self.pending.insert(r) {
            let _ = self.tx.send(Job::Get(r));
        }
    }
    fn fetch_fresh(&mut self, r: Readout) {
        if !self.pending.insert(r) {
            self.queued.insert(r);
            return;
        }
        let _ = self.tx.send(Job::Get(r));
    }
    pub fn poll(&mut self, manual: bool) {
        if self.tab == 1 {
            if manual {
                self.fetch_fresh(Names);
            } else {
                self.fetch(Names);
            }
            if manual || !self.data.contains_key(&Fields) {
                if manual {
                    self.fetch_fresh(Fields);
                } else {
                    self.fetch(Fields);
                }
            }
        }
        if self.tab == 0 && self.mode == Mode::Main && (manual || !self.data.contains_key(&Fields))
        {
            if manual {
                self.fetch_fresh(Fields);
            } else {
                self.fetch(Fields);
            }
        }
        if manual {
            self.fetch_fresh(Status);
        } else {
            self.fetch(Status);
        }
        let r = self.source();
        if manual {
            if r != Status {
                self.fetch_fresh(r);
            }
        } else if matches!(r, Logs | Connections) || (!self.data.contains_key(&r) && r != Nodes) {
            self.fetch(r);
        }
    }
    pub fn receive(&mut self, (kind, res): Reply) {
        if let Kind::Fetch(r) = kind {
            self.pending.remove(&r);
            match res {
                Err(e) => {
                    self.errors.insert(r, e);
                    if r == Nodes && self.mode == Mode::Main {
                        self.data.remove(&Nodes);
                        self.notice = "节点探测失败".into();
                    }
                    if r == Status {
                        self.sample = None;
                        self.rates = [0; 2];
                    }
                }
                Ok(v) => {
                    self.errors.remove(&r);
                    if r == Nodes && self.mode == Mode::Main {
                        self.notice = "已探测 · 测为本次节点延迟，优先显示内核 RTT".into();
                    }
                    if r == Status {
                        let n = ["bytes_down", "bytes_up"]
                            .map(|k| v["stats"][k].as_u64().unwrap_or_default());
                        let now = Instant::now();
                        if let Some((last, old)) = self.sample.replace((now, n)) {
                            let dt = (now - last).as_secs_f64();
                            self.rates = std::array::from_fn(|i| {
                                (n[i].saturating_sub(old[i]) as f64 / dt) as u64
                            });
                        }
                    }
                    if r == Nodes && self.mode == Mode::Picker {
                        let name = &self.get(Nodes)[self.pick]["name"];
                        let target = if name.is_null() {
                            self.selected_exit()
                        } else {
                            name
                        };
                        self.pick = v
                            .as_array()
                            .and_then(|a| a.iter().position(|n| &n["name"] == target))
                            .unwrap_or_default();
                    }
                    self.data.insert(r, v);
                }
            }
        } else {
            self.busy = false;
            self.notice = match res {
                Err(e) => format!("操作失败 · {e}"),
                Ok(_) if kind == Kind::Strategy => "策略已保存 · 手动模式可直接选节点".into(),
                Ok(v) if kind == Kind::Dns => {
                    let tested = v["domain"].is_string();
                    let pending = v["active"].is_string() && v["active"] != v["saved"];
                    self.dns_info = v;
                    if tested && self.dns_panel {
                        self.sel[5] = self.dns_rows().len() - 1;
                    }
                    if pending {
                        "上游变更待生效 · 执行 tsu restart".into()
                    } else if tested {
                        "检测结束 · 上游为已保存配置，中继为当前运行结果".into()
                    } else {
                        String::new()
                    }
                }
                Ok(v) if kind == Kind::Saved => {
                    self.fetch_fresh(Fields);
                    let restart = if self.linux_gateway {
                        "执行 tsu restart"
                    } else {
                        "重启 yamabiko"
                    };
                    format!(
                        "已保存 {} · {restart} 后生效",
                        v.as_str().unwrap_or_default()
                    )
                }
                Ok(v) if kind == Kind::Subscribed => {
                    self.fetch_fresh(Provider);
                    match v["nodes"].as_u64() {
                        Some(n) => format!("已保存 {n} 个订阅节点，重启 yamabiko 后生效"),
                        None => "订阅已保存，重启 yamabiko 后载入节点".into(),
                    }
                }
                Ok(v) if v["restart"] == true => "出口已保存，重启 yamabiko 后生效".into(),
                Ok(_) => {
                    self.fetch_fresh(Status);
                    "已切换出口".into()
                }
            };
        }
        match kind {
            Kind::Fetch(Fields) => {
                self.rebuild_rule_index();
                self.rebuild_home();
            }
            Kind::Fetch(Names) => self.rebuild_recent_index(),
            Kind::Fetch(Logs) => self.rebuild_log_cache(),
            Kind::Fetch(Status | Nodes) => self.rebuild_home(),
            Kind::Strategy => self.rebuild_home(),
            _ => {}
        }
        if matches!(kind, Kind::Fetch(Connections | Names | Fields)) {
            self.trace_rev = self.trace_rev.wrapping_add(1);
        }
        if let Kind::Fetch(r) = kind
            && self.queued.remove(&r)
        {
            let _ = self.tx.send(Job::Get(r));
            self.pending.insert(r);
        }
    }
    pub(crate) fn act(&mut self, j: Job) {
        if !self.busy {
            self.busy = true;
            let _ = self.tx.send(j);
        }
    }
    pub fn rows(&mut self) -> Vec<String> {
        self.sync_trace_cache();
        if self.dns_panel {
            return self.dns_rows();
        }
        let v = self.get(self.source());
        fn array(v: &Value) -> &[Value] {
            v.as_array().map(Vec::as_slice).unwrap_or_default()
        }

        match self.mode {
            Mode::Picker => {
                return array(v)
                    .iter()
                    .map(|n| {
                        format!(
                            "{} {:<18}  {:<7}  {}",
                            if &n["name"] == self.selected_exit() {
                                "●"
                            } else {
                                " "
                            },
                            text(&n["name"]),
                            text(&n["transport"]),
                            if n["ok"] == true {
                                format!("{} ms", n["rtt_ms"])
                            } else {
                                "未测通".into()
                            }
                        )
                    })
                    .collect();
            }
            Mode::Strategy => {
                return vec![
                    "手动 · 固定出口".into(),
                    "自动 · 持续低延迟时切换".into(),
                    format!("故障转移 · 首选 {}，恢复后切回", text(self.selected_exit())),
                ];
            }
            Mode::Policy => {
                return vec![
                    "直连 · 关闭 LAN 接管".into(),
                    "规则 · 国内直连".into(),
                    "全局 · 关闭国内直连，保留显式规则".into(),
                ];
            }
            Mode::Interval => return [1, 2, 5, 10].iter().map(|s| format!("{s} 秒")).collect(),
            _ => {}
        }
        match self.tab {
            0 => self
                .home_entries()
                .iter()
                .map(|e| e.cells.join("  "))
                .collect(),
            1 => self.trace_rows.clone(),
            2 if self.events => std::fs::read_to_string("/run/tsu/events")
                .map(|s| s.lines().map(log_line).collect())
                .unwrap_or_else(|_| vec!["暂无网关事件".into()]),
            2 => self.log_cache.clone(),
            3 => {
                let mut out = vec![
                    format!("国内直连    {}", text(&v["china_direct"])),
                    format!("IPv6        {}", text(&v["route_ipv6"])),
                ];
                for (k, label) in [
                    ("direct", "直连网段"),
                    ("route_rules", "路由规则"),
                    ("apps_direct", "直连应用"),
                    ("apps_proxy", "代理应用"),
                ] {
                    for x in array(&v[k]) {
                        out.push(format!("{label}    {}", text(x)))
                    }
                }
                out
            }
            4 => {
                if v["configured"] == true {
                    vec![format!(
                        "原生订阅    {} 个节点    更新于 {}",
                        text(&v["nodes"]),
                        text(&v["updated"])
                    )]
                } else {
                    vec![]
                }
            }
            _ => [
                format!("刷新间隔    {} 秒    ›", self.interval),
                format!("TUN         {}   {}", text(&v["tun"]), text(&v["tun_addr"])),
                format!("MTU         {}", text(&v["mtu"])),
                format!("TUN MTU     {}", text(&v["tun_mtu"])),
                format!("FEC         {}", text(&v["fec_enabled"])),
                format!("网关配置    {}", text(&v["gateway_enabled"])),
                format!(
                    "LAN 网段    {}",
                    array(&v["gateway_lan"])
                        .iter()
                        .map(text)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                format!(
                    "内核 DNS    {}",
                    array(&v["dns"])
                        .iter()
                        .map(text)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                format!("应用分流    {}", text(&v["apps_enabled"])),
                "过滤 DNS    上游选择与诊断    D ›".into(),
            ]
            .into_iter()
            .enumerate()
            .filter_map(|(i, row)| (self.linux_gateway || !matches!(i, 5 | 6 | 9)).then_some(row))
            .collect(),
        }
    }
    pub fn selection(&self, len: usize) -> usize {
        let i = if matches!(
            self.mode,
            Mode::Picker | Mode::Interval | Mode::Policy | Mode::Strategy
        ) {
            self.pick
        } else {
            self.sel[self.tab]
        };
        i.min(len.saturating_sub(1))
    }
    pub fn paste(&mut self, s: &str) {
        if matches!(
            self.mode,
            Mode::Url | Mode::Search | Mode::Address | Mode::Editing(_)
        ) {
            self.input
                .extend(s.trim().chars().filter(|c| !c.is_control()));
        }
    }
    pub fn key(&mut self, k: crossterm::event::KeyCode) -> bool {
        use Mode::*;
        if self.help {
            self.help = false;
            return false;
        }
        self.notice.clear();
        if self.mode == Apply {
            self.mode = Main;
            if let Some(edit) = self.change.take() {
                if matches!(k, Enter | Char('y' | 'Y')) {
                    if let Edit::Set(Field::Upstream, addr) = edit {
                        self.act(Job::Dns(crate::dns::Task::Save(addr)));
                    } else {
                        self.act(Job::Save(edit));
                    }
                } else {
                    self.notice = "已取消".into();
                }
            }
            return false;
        }
        if matches!(self.mode, Search | Url | Address | Editing(_)) {
            match k {
                Esc => {
                    self.input.clear();
                    self.mode = Main;
                }
                Backspace => {
                    self.input.pop();
                }
                Char(c) => self.input.push(c),
                Enter if self.mode == Address => {
                    if self.pending.contains(&Fields) {
                        self.notice = "正在读取已保存配置…".into();
                    } else if self.errors.contains_key(&Fields) || !self.get(Fields).is_object() {
                        self.notice = "配置读取失败，正在重试".into();
                        self.fetch(Fields);
                    } else {
                        let running = if self.errors.contains_key(&Status) {
                            &Value::Null
                        } else {
                            self.get(Status)
                        };
                        let gateway_cn = self.linux_gateway.then_some(|| {
                            crate::geo::load("geosite", "cn", "direct")
                                .map(|(rules, _)| rules)
                                .unwrap_or_else(|_| std::sync::Arc::new([]))
                        });
                        match crate::preview::build(
                            &self.input,
                            self.get(Fields),
                            running,
                            gateway_cn,
                        ) {
                            Ok(preview) => {
                                self.preview = Some(preview);
                                self.pick = 0;
                                self.mode = Preview;
                            }
                            Err(error) => self.notice = error.into(),
                        }
                    }
                }
                Enter if matches!(self.mode, Editing(_)) => {
                    if let Editing(field) = self.mode {
                        let s = std::mem::take(&mut self.input);
                        if s.trim().is_empty() {
                            self.mode = Main;
                        } else {
                            if field == Field::Compare {
                                self.mode = Main;
                                self.act(Job::Dns(crate::dns::Task::Test(s.trim().into())));
                                return false;
                            }
                            self.change = Some(Edit::Set(field, s.trim().into()));
                            self.mode = Apply;
                        }
                    }
                }
                Enter if self.mode == Search => {
                    self.filter = std::mem::take(&mut self.input);
                    self.sel[1] = 0;
                    self.mode = Main;
                }
                Enter => {
                    let s = self.input.trim();
                    if (s.starts_with("https://") || s.starts_with("http://"))
                        && !s.contains(char::is_whitespace)
                        && s.len() <= 4096
                    {
                        self.input = s.to_owned();
                        self.mode = Confirm;
                    } else {
                        self.notice = "请输入完整 HTTP(S) 地址".into();
                    }
                }
                _ => {}
            }
            return false;
        }
        if self.mode == Preview {
            match k {
                Esc => {
                    self.preview = None;
                    self.input.clear();
                    self.mode = Main;
                }
                Char('e') => {
                    self.preview = None;
                    self.fetch(Fields);
                    self.mode = Address;
                }
                Enter => {
                    if let Some(row) = self.preview.as_ref().and_then(|result| result.row) {
                        self.sel[3] = row;
                        self.tab = 3;
                        self.preview = None;
                        self.input.clear();
                        self.mode = Main;
                    }
                }
                Down | Char('j') => {
                    if let Some(result) = &self.preview {
                        self.pick = (self.pick + 1).min(result.lines.len().saturating_sub(1));
                    }
                }
                Up | Char('k') => self.pick = self.pick.saturating_sub(1),
                _ => {}
            }
            return false;
        }
        if self.mode == Confirm {
            let url = std::mem::take(&mut self.input);
            self.mode = Main;
            if matches!(k, Enter | Char('y' | 'Y')) {
                self.act(Job::Subscribe(url));
            } else {
                self.notice = "已取消".into();
            }
            return false;
        }
        if k == Char('?') {
            self.help = true;
            return false;
        }
        self.sync_trace_cache();
        let cached_len = self.cached_rows().map(<[String]>::len);
        let row_count = if self.tab == 0 && self.mode == Mode::Main && !self.dns_panel {
            self.home_entries().len()
        } else if let Some(len) = cached_len {
            len
        } else {
            self.rows().len()
        };
        let max = row_count.saturating_sub(1);
        let i = self.selection(max + 1);
        let pos = match k {
            Down | Char('j') => Some(i + 1),
            Up | Char('k') => Some(i.saturating_sub(1)),
            Home | Char('g') => Some(0),
            End | Char('G') => Some(max),
            PageDown => Some(i + self.page),
            PageUp => Some(i.saturating_sub(self.page)),
            _ => None,
        };
        if let Some(n) = pos {
            if self.mode == Main {
                self.sel[self.tab] = if self.tab == 2 && n >= max {
                    usize::MAX
                } else {
                    n.min(max)
                }
            } else {
                self.pick = n.min(max)
            }
            return false;
        }
        if self.mode != Main {
            match k {
                Esc | Left | Char('q' | 'h') => self.mode = Main,
                Char('t' | 'r') if self.mode == Picker => self.fetch(Nodes),
                Enter | Char(' ') if self.mode == Strategy => {
                    self.mode = Main;
                    let target = self.lane.take().unwrap_or_default();
                    self.act(Job::Strategy(target, i));
                }
                Enter | Char(' ') if self.mode == Policy => {
                    self.change = Some(Edit::Mode(i));
                    self.mode = Apply;
                }
                Enter | Char(' ') if self.mode == Interval => {
                    self.interval = [1, 2, 5, 10][i];
                    self.mode = Main;
                }
                Enter | Char(' ')
                    if !self.pending.contains(&Nodes) && !self.errors.contains_key(&Nodes) =>
                {
                    if let Some(name) = self.get(Nodes)[i]["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                    {
                        self.mode = Main;
                        let job = match self.lane.take() {
                            Some(lane) => Job::SwitchLane(lane, name),
                            None => Job::Switch(name),
                        };
                        self.act(job);
                    }
                }
                _ => {}
            }
            return false;
        }
        if self.dns_panel {
            self.dns_key(k, i);
            return false;
        }
        if self.linux_gateway
            && self.tab == 5
            && !self.busy
            && (k == Char('D') || (matches!(k, Enter | Char(' ')) && i == 9))
        {
            self.dns_panel = true;
            self.sel[5] = 0;
            self.act(Job::Dns(crate::dns::Task::Read));
            return false;
        }
        let tab = match k {
            Right | Tab | Char('l') => Some((self.tab + 1) % 6),
            Left | BackTab | Char('h') => Some((self.tab + 5) % 6),
            Char(c @ '1'..='6') => Some(c as usize - '1' as usize),
            _ => None,
        };
        if let Some(t) = tab {
            self.tab = t;
            self.poll(true);
            return false;
        }
        match k {
            Char('q') => return true,
            Char('r') => self.poll(true),
            Char('p') if matches!(self.tab, 0 | 3) && !self.busy => {
                self.input.clear();
                self.fetch(Fields);
                self.mode = Address;
            }
            Char('t') if self.tab == 0 && !self.busy => {
                self.notice = "正在探测节点…".into();
                self.fetch(Nodes);
            }
            Char('w') if self.tab == 2 && self.linux_gateway => {
                self.events = !self.events;
                self.sel[2] = usize::MAX;
            }
            Char('D') if self.tab == 1 => {
                self.dns_view = !self.dns_view;
                self.sel[1] = 0;
                self.poll(true);
            }
            Enter if self.tab == 1 => {
                if let Some(row) = self.trace_targets.get(i).copied().flatten()
                    && !self.errors.contains_key(&Fields)
                {
                    self.sel[3] = row;
                    self.tab = 3;
                } else {
                    self.notice = "没有唯一可定位的规则，按 D 查看 DNS 决策".into();
                }
            }
            Char('n' | 's') if self.tab == 3 && !self.busy => {
                self.input.clear();
                self.mode = Editing(if k == Char('n') {
                    Field::Group
                } else {
                    Field::Rule
                });
            }
            Char('s') if self.tab == 0 && self.linux_gateway && !self.busy => {
                let action = self.home_entries()[i].action.clone();
                if let crate::home::Action::Pick(lane) = action {
                    self.mode = Strategy;
                    self.pick =
                        match crate::home::strategies()[lane.as_deref().unwrap_or("")]["mode"]
                            .as_str()
                        {
                            Some("auto") => 1,
                            Some("failover") => 2,
                            _ => 0,
                        };
                    self.lane = lane;
                } else {
                    self.notice = "请先选择漏网之鱼或独立分流组".into();
                }
            }
            Char('m') if self.tab == 0 && self.linux_gateway && !self.busy => {
                self.mode = Policy;
                self.pick = 1;
            }

            Char('a' | 'A') if self.tab == 3 && !self.busy => {
                self.input.clear();
                self.mode = Editing(if k == Char('a') {
                    Field::Direct
                } else {
                    Field::App
                });
            }
            Char('d') if self.tab == 3 && !self.busy => {
                let mut row = 2;
                for (key, field) in [
                    ("direct", Some(Field::Direct)),
                    ("route_rules", Some(Field::Rule)),
                    ("apps_direct", Some(Field::App)),
                ] {
                    let count = self.get(Fields)[key].as_array().map_or(0, Vec::len);
                    if i >= row && i < row + count {
                        if let Some(f) = field {
                            self.change =
                                Some(Edit::Remove(f, text(&self.get(Fields)[key][i - row])));
                            self.mode = Apply;
                        }
                        break;
                    }
                    row += count;
                }
                if self.mode == Main {
                    self.notice = "请选择网段、路由规则或直连应用".into();
                }
            }
            Enter | Char(' ')
                if !self.busy && ((self.tab == 3 && i == 0) || (self.tab == 5 && i > 0)) =>
            {
                if self.get(Fields).is_null() || self.errors.contains_key(&Fields) {
                    self.notice = "请先刷新配置".into();
                    return false;
                }
                // The standalone settings omit the two gateway rows before DNS.
                let i = if self.tab == 5 && !self.linux_gateway && i >= 5 {
                    i + 2
                } else {
                    i
                };
                let (f, key) = match (self.tab, i) {
                    (3, 0) => (Field::China, "china_direct"),
                    (5, 2) => (Field::Mtu, "mtu"),
                    (5, 3) => (Field::TunMtu, "tun_mtu"),
                    (5, 4) => (Field::Fec, "fec_enabled"),
                    (5, 5) => (Field::Gateway, "gateway_enabled"),
                    (5, 7) => (Field::Dns, "dns"),
                    (5, 8) => (Field::Apps, "apps_enabled"),
                    _ => {
                        self.notice = "此项只读".into();
                        return false;
                    }
                };
                if matches!(f, Field::Gateway | Field::Fec | Field::China | Field::Apps) {
                    let enabled = self.get(Fields)[key].as_bool().unwrap_or(false);
                    self.change = Some(Edit::Set(f, (!enabled).to_string()));
                    self.mode = Apply;
                } else {
                    self.input.clear();
                    self.mode = Editing(f);
                }
            }
            Enter | Char(' ') if self.tab == 0 && !self.busy => {
                use crate::home::Action;
                let action = self.home_entries()[i].action.clone();
                match action {
                    Action::Pick(lane) => {
                        if self.linux_gateway
                            && crate::home::strategies()[lane.as_deref().unwrap_or("")]["mode"]
                                .is_string()
                        {
                            self.notice = "按 s 改为手动后可固定节点".into();
                            return false;
                        }
                        self.lane = lane;
                        self.mode = Picker;
                        self.pick = 0;
                        self.data.remove(&Nodes);
                        self.fetch(Nodes);
                    }
                    Action::Toggle(field, key) => {
                        if let Some(old) = self.get(Fields)[key]
                            .as_bool()
                            .filter(|_| !self.errors.contains_key(&Fields))
                        {
                            self.change = Some(Edit::Set(field, (!old).to_string()));
                            self.mode = Apply;
                        } else {
                            self.notice = "当前开关状态未知，请刷新配置".into();
                        }
                    }
                    Action::Rules(index) => {
                        self.tab = 3;
                        self.sel[3] = index;
                        self.poll(true);
                    }
                }
            }
            Enter | Char(' ') if self.tab == 5 && i == 0 => {
                self.mode = Interval;
                self.pick = [1, 2, 5, 10]
                    .iter()
                    .position(|s| *s == self.interval)
                    .unwrap_or(1);
            }
            Char('a') if matches!(self.tab, 0 | 4) && !self.busy => {
                self.mode = Url;
                self.input.clear();
            }
            Char('u' | 'U')
                if self.tab == 4 && !self.busy && self.get(Provider)["configured"] == true =>
            {
                self.act(Job::Subscribe(String::new()))
            }
            Char('/') if self.tab == 1 => {
                self.input = self.filter.clone();
                self.mode = Search;
            }
            Esc if self.tab == 1 => self.filter.clear(),
            Char('v') if self.tab == 2 => {
                self.level = (self.level + 1) % 3;
                self.sel[2] = usize::MAX;
                let log_cache = self.build_log_rows();
                self.log_cache = log_cache;
            }
            _ => {}
        }
        false
    }
}
