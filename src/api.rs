#[cfg(test)]
mod tests;

use serde_json::{Value, json};
use std::{
    io::Read,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Readout {
    Status,
    Connections,
    Names,
    Logs,
    Fields,
    Provider,
    Nodes,
}
impl Readout {
    fn path(self) -> &'static str {
        match self {
            Self::Status => "/status",
            Self::Connections => "/connections",
            Self::Names => "/names",
            Self::Logs => "/logs",
            Self::Fields => "/config/fields",
            Self::Provider => "/subscription",
            Self::Nodes => "/nodes",
        }
    }
}

pub enum Job {
    Get(Readout),
    Logs(u64),
    Switch(String),
    SwitchLane(String, String),
    Subscribe(String),
    Save(crate::config::Edit),
    Dns(crate::dns::Task),
    Strategy(String, usize),
}
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Fetch(Readout),
    Switched,
    Subscribed,
    Saved,
    Dns,
    Strategy,
}
pub type Reply = (Kind, Result<Value, String>);

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(2))
        .timeout(Duration::from_secs(30))
        .build()
}

pub(crate) fn control(
    agent: &ureq::Agent,
    base: &str,
    method: &str,
    path: &str,
    query: &[(&str, &str)],
    body: &[u8],
    timeout: Option<u64>,
) -> Result<ureq::Response, Box<ureq::Error>> {
    let mut route = path.to_owned();
    if !query.is_empty() {
        route.push('?');
        route.push_str(
            &url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(query)
                .finish(),
        );
    }
    #[cfg(windows)]
    if let Some(response) =
        crate::tray::local_control::request(agent, base, method, &route, body, timeout)
    {
        return response;
    }
    let mut request = agent.request(method, &format!("{base}{route}"));
    if let Some(seconds) = timeout {
        request = request.timeout(Duration::from_secs(seconds));
    }
    if method == "GET" {
        request.call()
    } else {
        request.send_bytes(body)
    }
    .map_err(Box::new)
}

pub fn request(agent: &ureq::Agent, base: &str, job: Job) -> Reply {
    let (kind, response) = match job {
        Job::Strategy(lane, mode) => {
            return (Kind::Strategy, crate::home::save_strategy(&lane, mode));
        }
        Job::Dns(task) => return (Kind::Dns, crate::dns::run(task)),
        Job::Save(edit) => return (Kind::Saved, crate::config::save(agent, base, edit)),
        Job::Get(r) => (
            Kind::Fetch(r),
            control(
                agent,
                base,
                "GET",
                r.path(),
                &[],
                &[],
                Some(if r == Readout::Nodes { 10 } else { 4 }),
            ),
        ),
        Job::Logs(since) => (
            Kind::Fetch(Readout::Logs),
            control(
                agent,
                base,
                "GET",
                "/logs",
                &[("after", &since.to_string())],
                &[],
                Some(4),
            ),
        ),
        Job::SwitchLane(lane, name) => (
            Kind::Switched,
            control(
                agent,
                base,
                "POST",
                "/switch",
                &[("exit", &name), ("lane", &lane)],
                &[],
                None,
            ),
        ),
        Job::Switch(name) => (
            Kind::Switched,
            control(
                agent,
                base,
                "POST",
                "/switch",
                &[("exit", &name)],
                &[],
                None,
            ),
        ),
        Job::Subscribe(url) => (
            Kind::Subscribed,
            control(
                agent,
                base,
                "POST",
                "/subscription",
                &[],
                url.as_bytes(),
                None,
            ),
        ),
    };
    // Do not include a request URL, response body or credentials in errors.
    let result = response
        .map_err(|e| match *e {
            ureq::Error::Status(502, res) if kind == Kind::Subscribed => {
                let mut body = String::new();
                let _ = res.into_reader().take(1024).read_to_string(&mut body);
                match body
                    .trim()
                    .strip_prefix("fetch: subscribe: HTTP ")
                    .and_then(|s| s.parse::<u16>().ok())
                {
                    Some(code) => format!("订阅源返回 HTTP {code}"),
                    None => "订阅获取或节点解析失败 (HTTP 502)".into(),
                }
            }
            ureq::Error::Status(code, _) => format!("控制接口返回 HTTP {code}"),
            _ => "控制接口不可达或超时".to_owned(),
        })
        .and_then(|res| {
            if !(200..300).contains(&res.status()) {
                return Err(format!("控制接口返回 HTTP {}", res.status()));
            }
            if kind == Kind::Switched {
                return Ok(json!({"restart":res.status()==202}));
            }
            if kind == Kind::Subscribed {
                // rc.3 reports the imported count in a plain text acknowledgement.
                let mut note = String::new();
                let _ = res.into_reader().take(256).read_to_string(&mut note);
                let count = note
                    .split_once(" nodes from the subscription")
                    .and_then(|(n, _)| n.parse::<u64>().ok());
                return Ok(json!({"nodes":count}));
            }
            let mut data = Vec::new();
            res.into_reader()
                .take(4 << 20)
                .read_to_end(&mut data)
                .map_err(|_| "读取响应失败")?;
            let mut v: Value = serde_json::from_slice(&data).map_err(|_| "无效的控制接口响应")?;
            Ok(match kind {
                Kind::Fetch(Readout::Provider) => json!({
                    "configured":v["url"].as_str().is_some_and(|u|!u.is_empty()),
                    "nodes":v["nodes"],"updated":v["updated"]
                }),
                Kind::Fetch(Readout::Fields) => {
                    // 与 yamabiko 的 GET /config/fields（cfgFields）字段名一致；
                    // 凭据、节点链接与订阅原始内容不在白名单内。
                    let country = v["domestic"]
                        .as_str()
                        .filter(|code| !code.is_empty())
                        .map(|code| code != "none");
                    let supports_lanes = v["tun_addr"]
                        .as_str()
                        .is_some_and(|addr| !addr.trim().is_empty())
                        && !crate::config::is_proxy_mode(
                            v["mode"].as_str(),
                            v["socks_listen"].as_str(),
                        )
                        && ["node_specs", "nodes"]
                            .iter()
                            .any(|key| v[*key].as_array().is_some_and(|nodes| !nodes.is_empty()));
                    let mut safe = serde_json::Map::new();
                    for k in [
                        // 基础
                        "active",
                        "lanes",
                        "names_enabled",
                        "tun",
                        "tun_addr",
                        "mtu",
                        "tun_mtu",
                        "china_direct",
                        "domestic",
                        "direct",
                        "route_rules",
                        "apps_direct",
                        "apps_proxy",
                        "fec_enabled",
                        "route_ipv6",
                        "gateway_enabled",
                        "gateway_lan",
                        "dns",
                        "apps_enabled",
                        // 高级：传输与线路
                        "transport",
                        "tcp_sni",
                        "tcp_insecure",
                        "max_rate",
                        "socks_listen",
                        "window",
                        "policy",
                        "calibrate",
                        "pmtu",
                        "keepalive",
                        "hop",
                        "reorder",
                        "reorder_hold",
                        "reorder_depth",
                        "conn_window",
                        "paths",
                        // 高级：FEC / 拥塞控制 / 混淆
                        "fec_gen",
                        "fec_min",
                        "fec_target",
                        "fec_harq",
                        "cc_enabled",
                        "cc_compete",
                        "obfs_enabled",
                        "obfs_prefix",
                        "look",
                        "look_name",
                        // 高级：路由与域名分流
                        "route_refresh",
                        "route_split",
                        "traffic_lookup",
                        "names_auto",
                        "names_remember",
                        "names_domestic",
                        "names_probe",
                        "names_subnet",
                        "names_serve_stale",
                        // 高级：流模式 / 应用分流 / 进程接口
                        "streams_tcp",
                        "streams_udp",
                        "apps_smart_dns",
                        "apps_smart",
                        "control",
                        "metrics",
                        "mode",
                        "socks_allow",
                        "socks_no_key",
                        "verbose",
                        "report",
                        "autotune",
                    ] {
                        let value = v
                            .as_object_mut()
                            .and_then(|object| object.remove(k))
                            .unwrap_or(Value::Null);
                        safe.insert(k.to_owned(), value);
                    }
                    if let Some(country) = country {
                        safe.insert("china_direct".into(), Value::Bool(country));
                    }
                    safe.insert("supports_lanes".into(), Value::Bool(supports_lanes));
                    Value::Object(safe)
                }
                _ => v,
            })
        });
    (kind, result)
}

fn spawn_worker(base: String, jobs: Receiver<Job>, answers: Sender<Reply>) {
    thread::spawn(move || {
        let http = agent();
        for job in jobs {
            if answers.send(request(&http, &base, job)).is_err() {
                break;
            }
        }
    });
}

pub fn worker(base: String) -> (Sender<Job>, Receiver<Reply>) {
    let (tx, jobs) = mpsc::channel::<Job>();
    let (answers, rx) = mpsc::channel::<Reply>();
    let (fast_tx, fast_rx) = mpsc::channel::<Job>();
    let (slow_tx, slow_rx) = mpsc::channel::<Job>();
    let (act_tx, act_rx) = mpsc::channel::<Job>();
    spawn_worker(base.clone(), fast_rx, answers.clone());
    spawn_worker(base.clone(), slow_rx, answers.clone());
    spawn_worker(base, act_rx, answers);
    thread::spawn(move || {
        for job in jobs {
            let target = match &job {
                Job::Get(Readout::Nodes) => &slow_tx,
                Job::Get(_) | Job::Logs(_) => &fast_tx,
                _ => &act_tx,
            };
            if target.send(job).is_err() {
                break;
            }
        }
    });
    (tx, rx)
}
