use crate::{
    api::Job,
    app::{App, Mode, text},
    config::{Edit, Field},
};
use crossterm::event::KeyCode::*;
use serde_json::Value;
use std::process::Command;

pub enum Task {
    Read,
    Save(String),
    Test(String),
}

pub fn run(task: Task) -> Result<Value, String> {
    if std::env::var_os("TSU_HOST_DNS").is_none() {
        return Err("请在 N1 上使用 tsu 启动过滤 DNS 管理".into());
    }
    // The control API is in tsu-gw. A loopback filter and the relay live on the host.
    let mut cmd = Command::new("/usr/bin/nsenter");
    cmd.args([
        "--net=/proc/1/ns/net",
        "/opt/tsu/tsubasa-tui",
        "host",
        "dns",
        "panel",
    ]);
    match task {
        Task::Read => cmd.arg("read"),
        Task::Save(addr) => cmd.arg("save").arg(addr),
        Task::Test(name) => cmd.arg("test").arg(name),
    };
    let data = cmd.output().map_err(|_| "无法启动宿主机 DNS 管理工具")?;
    if !data.status.success() {
        let msg = String::from_utf8_lossy(&data.stderr);
        return Err(msg
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("无法读取宿主机过滤 DNS 配置")
            .to_owned());
    }
    serde_json::from_slice(&data.stdout).map_err(|_| "DNS 管理响应无效".into())
}

impl App {
    pub fn dns_rows(&self) -> Vec<String> {
        let d = &self.dns_info;
        let saved = text(&d["saved"]);
        let active = text(&d["active"]);
        let pending = if !d["active"].is_null() && active != saved {
            " · 待重启"
        } else {
            ""
        };
        let mut rows = vec![
            format!("已保存      {saved}{pending}  › 修改"),
            format!("恢复默认    {}  ›", text(&d["default"])),
            "运行检测    UDP / TCP / 广告过滤  ›".into(),
            "对比解析    输入域名  ›".into(),
            format!("运行中      {active}"),
        ];
        if d["domain"].is_string() {
            rows.extend([
                "连通性 · 已保存上游 / www.baidu.com".into(),
                format!("UDP  {}", text(&d["udp"])),
                format!("TCP  {}", text(&d["tcp"])),
                "广告过滤 · doubleclick.net".into(),
                format!("上游  {}", text(&d["ad"])),
                format!("中继  {}", text(&d["relay_ad"])),
                format!("A 记录 · {}", text(&d["domain"])),
                format!("上游  {}", text(&d["origin"])),
                format!("中继  {}", text(&d["relay"])),
            ]);
        }
        rows
    }
    pub fn dns_key(&mut self, k: crossterm::event::KeyCode, i: usize) {
        if matches!(k, Esc | Char('q' | 'h') | Left) {
            self.dns_panel = false;
            self.sel[5] = 9;
            return;
        }
        if self.busy {
            return;
        }
        let row = match k {
            Char('r') => {
                self.act(Job::Dns(Task::Read));
                return;
            }
            Char('t') => 2,
            Char('c') => 3,
            Char('e') => 0,
            Char('d') => 1,
            Enter | Char(' ') => i,
            _ => return,
        };
        self.input.clear();
        match row {
            0 => self.mode = Mode::Editing(Field::Upstream),
            1 => {
                self.change = Some(Edit::Set(Field::Upstream, "default".into()));
                self.mode = Mode::Apply;
            }
            2 => self.act(Job::Dns(Task::Test("www.example.org".into()))),
            3 => self.mode = Mode::Editing(Field::Compare),
            _ => self.notice = "只读 · t 重新检测，c 输入其他域名".into(),
        }
    }
}
