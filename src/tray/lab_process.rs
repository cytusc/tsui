use crate::lab::{self, Projection, Selection};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::null,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::ERROR_INSUFFICIENT_BUFFER,
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
        TCP_TABLE_OWNER_PID_LISTENER,
    },
    Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Threading::CREATE_NO_WINDOW,
    },
};

pub(super) fn selection_path(config: &Path) -> PathBuf {
    config.with_extension("tsui-kernel.json")
}

pub(super) fn load(path: Option<&Path>) -> Selection {
    path.and_then(|path| fs::read(selection_path(path)).ok())
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

pub(super) fn save(path: &Path, selected: &Selection) -> Result<(), String> {
    let target = selection_path(path);
    let temp = target.with_extension(format!("json.{}.tmp", std::process::id()));
    let data = serde_json::to_vec_pretty(selected).map_err(|_| "无法序列化内核选择")?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| "无法暂存内核选择")?;
    let result = file.write_all(&data).and_then(|_| file.sync_all());
    drop(file);
    if result.and_then(|()| fs::rename(&temp, &target)).is_err() {
        let _ = fs::remove_file(&temp);
        return Err("无法保存内核选择".into());
    }
    Ok(())
}

fn command(exe: &Path) -> Command {
    let mut command = Command::new(exe);
    command
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
        .env_remove("TSULAB_SUBSCRIPTION")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn wait(child: &mut Child, timeout: Duration) -> Result<std::process::ExitStatus, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(exit) = child.try_wait().map_err(|_| "无法读取 TsuLab 退出状态")? {
            return Ok(exit);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("TsuLab 命令超时".into());
        }
        thread::sleep(Duration::from_millis(25));
    }
}

pub(super) fn version(exe: &Path) -> Result<String, String> {
    if !exe.is_file() {
        return Err("请将 tsu-lab.exe 放在 TSUI 程序同目录".into());
    }
    let mut child = command(exe)
        .arg("--version")
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "无法执行 tsu-lab.exe --version")?;
    if !wait(&mut child, Duration::from_secs(2))?.success() {
        return Err("TsuLab 版本查询失败".into());
    }
    let mut text = String::new();
    child
        .stdout
        .take()
        .ok_or("无法读取 TsuLab 版本")?
        .take(128)
        .read_to_string(&mut text)
        .map_err(|_| "无法读取 TsuLab 版本")?;
    let tag = text
        .trim()
        .strip_prefix("tsu-lab ")
        .and_then(|s| s.strip_suffix(" (Rust)"))
        .filter(|tag| !tag.is_empty() && tag.bytes().all(|c| c.is_ascii_digit() || c == b'.'))
        .ok_or("无法识别 TsuLab 版本")?;
    Ok(tag.into())
}

// Check the actual listener owner. A successful HTTP probe cannot establish ownership.
pub(super) fn owns_listener(child: &Child, address: SocketAddr) -> bool {
    let family = if address.is_ipv4() { 2 } else { 23 };
    let mut size = 0;
    let table = |data, size| unsafe {
        GetExtendedTcpTable(data, size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0)
    };
    if table(std::ptr::null_mut(), &mut size) != ERROR_INSUFFICIENT_BUFFER {
        return false;
    }
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    if table(data.as_mut_ptr().cast(), &mut size) != 0 {
        return false;
    }
    let Some((&count, rows)) = data.split_first() else {
        return false;
    };
    let matches = |pid, port| pid == child.id() && u16::from_be(port as u16) == address.port();
    match address.ip() {
        std::net::IpAddr::V4(ip) => rows
            .as_chunks::<{ size_of::<MIB_TCPROW_OWNER_PID>() / 4 }>()
            .0
            .iter()
            .take(count as usize)
            .any(|row| {
                let entry = unsafe { row.as_ptr().cast::<MIB_TCPROW_OWNER_PID>().read() };
                matches(entry.dwOwningPid, entry.dwLocalPort)
                    && entry.dwLocalAddr.to_ne_bytes() == ip.octets()
            }),
        std::net::IpAddr::V6(ip) => rows
            .as_chunks::<{ size_of::<MIB_TCP6ROW_OWNER_PID>() / 4 }>()
            .0
            .iter()
            .take(count as usize)
            .any(|row| {
                let entry = unsafe { row.as_ptr().cast::<MIB_TCP6ROW_OWNER_PID>().read() };
                matches(entry.dwOwningPid, entry.dwLocalPort) && entry.ucLocalAddr == ip.octets()
            }),
    }
}

fn job() -> Result<OwnedHandle, String> {
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err("无法创建 TsuLab 进程组".into());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err("无法配置 TsuLab 进程组".into());
    }
    Ok(job)
}

#[derive(Clone)]
pub(super) struct Plan {
    pub(super) version: String,
    pub(super) nodes: Vec<Value>,
    pub(super) active: String,
    config: toml_edit::DocumentMut,
    address: SocketAddr,
    proxy_address: SocketAddr,
}

fn with_config<T>(
    config: &toml_edit::DocumentMut,
    f: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "tsui-tsu-lab-{}-{}.toml",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let path = std::path::absolute(path).map_err(|_| "无法解析 TsuLab 临时配置路径")?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(&path)
        .map_err(|_| "无法创建 TsuLab 临时配置")?;
    file.write_all(config.to_string().as_bytes())
        .map_err(|_| "无法写入 TsuLab 临时配置")?;
    f(&path)
}

pub(super) fn inspect(exe: &Path, entries: &[String]) -> Result<Vec<Value>, String> {
    let payload = serde_json::to_vec(entries).map_err(|_| "节点序列化失败")?;
    pipe_nodes(exe, "--inspect-nodes", payload, Some(entries.len()))
}

pub(crate) fn subscription_entries(body: &str, entries: &[String]) -> Result<Vec<String>, String> {
    let exe = std::env::current_exe()
        .map_err(|_| "无法定位内核")?
        .with_file_name("tsu-lab.exe");
    if matches!(version(&exe)?.as_str(), "0.1.2" | "0.1.1" | "0.1.0") {
        return Err("请升级 TsuLab 至 0.1.4".into());
    }
    if entries.is_empty() {
        return pipe_nodes(&exe, "--split-mihomo", body.as_bytes().to_vec(), None)?
            .into_iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "无效节点响应".to_owned())
            })
            .collect();
    }
    let checked = inspect(&exe, entries)?;
    Ok(entries
        .iter()
        .zip(checked)
        .filter(|(_, meta)| meta.is_object())
        .map(|(s, _)| s.clone())
        .collect())
}

fn pipe_nodes(
    exe: &Path,
    flag: &str,
    payload: Vec<u8>,
    count: Option<usize>,
) -> Result<Vec<Value>, String> {
    let mut child = command(exe)
        .arg(flag)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "无法启动节点检查")?;
    let mut stdin = child.stdin.take().ok_or("无法写入节点")?;
    let mut stdout = child.stdout.take().ok_or("无法读取节点")?;
    let writer = thread::spawn(move || stdin.write_all(&payload));
    let reader = thread::spawn(move || {
        serde_json::from_reader::<_, Vec<Value>>((&mut stdout).take(8 * 1024 * 1024))
    });
    if !wait(&mut child, Duration::from_secs(5))?.success() {
        return Err("节点检查失败".into());
    }
    writer
        .join()
        .ok()
        .and_then(Result::ok)
        .ok_or("无法发送节点")?;
    reader
        .join()
        .ok()
        .and_then(Result::ok)
        .filter(|v| count.is_none_or(|n| v.len() == n))
        .ok_or("节点检查响应无效".into())
}

fn kernel_error(child: &mut Child, fallback: &str) -> String {
    let mut text = String::new();
    if let Some(pipe) = child.stderr.take() {
        let _ = pipe.take(4096).read_to_string(&mut text);
    }
    text.lines()
        .rev()
        .find(|line| line.starts_with("tsu-lab: "))
        .map_or_else(
            || fallback.to_owned(),
            |line| format!("{fallback}（{line}）"),
        )
}

fn wait_network_job(job: &OwnedHandle) -> Result<(), String> {
    use windows_sys::Win32::System::JobObjects::{
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation,
        QueryInformationJobObject,
    };
    let deadline = Instant::now() + Duration::from_secs(9);
    loop {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let ok = unsafe {
            QueryInformationJobObject(
                job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of_val(&info) as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err("无法确认 TsuLab 网络助手状态".into());
        }
        if info.ActiveProcesses == 0 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("等待 TsuLab 网络助手清理超时".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub(super) fn verify_released(exe: &Path) -> Result<(), String> {
    let mut child = command(exe)
        .arg("--managed-released")
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "无法确认 TsuLab 网卡已释放")?;
    if !wait(&mut child, Duration::from_secs(9))?.success() {
        return Err(kernel_error(&mut child, "TsuLab 网卡清理未确认"));
    }
    Ok(())
}

impl Plan {
    pub(super) fn rule_fields(&self, fields: &mut Value) {
        if !self.tun() {
            return;
        }
        if let Some(route) = self.config.get("route") {
            for (key, field) in [("rules", "route_rules"), ("direct", "direct")] {
                if let Some(values) = route.get(key).and_then(toml_edit::Item::as_array) {
                    fields[field] = json!(
                        values
                            .iter()
                            .filter_map(toml_edit::Value::as_str)
                            .collect::<Vec<_>>()
                    );
                }
            }
            let domestic = route.get("domestic").and_then(toml_edit::Item::as_str);
            fields["china_direct"] = json!(
                domestic != Some("none")
                    && route.get("china-direct").and_then(toml_edit::Item::as_bool) != Some(false)
            );
            let ipv6 = route.get("ipv6").and_then(toml_edit::Item::as_str);
            fields["route_ipv6"] = json!(match ipv6 {
                Some("proxy") => "tunnel",
                Some("block") => "block",
                _ => "direct",
            });
        }
        for (key, field) in [("tun", "tun"), ("tun-addr", "tun_addr")] {
            if let Some(value) = self.config.get(key).and_then(toml_edit::Item::as_str) {
                fields[field] = json!(value);
            }
        }
        if let Some(value) = self
            .config
            .get("tun-mtu")
            .and_then(toml_edit::Item::as_integer)
        {
            fields["tun_mtu"] = json!(value);
        }
        if let Some(values) = self.config.get("dns").and_then(toml_edit::Item::as_array) {
            fields["dns"] = json!(
                values
                    .iter()
                    .filter_map(toml_edit::Value::as_str)
                    .collect::<Vec<_>>()
            );
        }
        if let Some(names) = self.config.get("names") {
            fields["names_auto"] = json!(
                names
                    .get("auto")
                    .and_then(toml_edit::Item::as_bool)
                    .unwrap_or(true)
            );
        } else {
            fields["names_auto"] = json!(true);
        }
        fields["supports_lanes"] = json!(true);
    }

    pub(super) fn tun(&self) -> bool {
        self.config["mode"].as_str() == Some("adapter")
    }
    pub(super) fn lane_exit(&self, lane: &str) -> Option<String> {
        self.config
            .get("lanes")
            .and_then(|lanes| lanes.get(lane))
            .and_then(toml_edit::Item::as_str)
            .map(str::to_owned)
    }
    pub(super) fn set_lane(&mut self, lane: &str, exit: &str) {
        if let Some(item) = self
            .config
            .get_mut("lanes")
            .and_then(toml_edit::Item::as_table_like_mut)
            .and_then(|lanes| lanes.get_mut(lane))
        {
            *item = toml_edit::value(exit);
        }
    }
    pub(super) fn prepare(exe: &Path, raw: &str, active: &str) -> Result<Self, String> {
        Self::prepare_selection(exe, raw, active, None)
    }

    pub(super) fn prepare_refresh(
        exe: &Path,
        raw: &str,
        original: &str,
        active: &str,
    ) -> Result<Self, String> {
        Self::prepare_selection(exe, raw, active, Some(original))
    }

    fn prepare_selection(
        exe: &Path,
        raw: &str,
        active: &str,
        original: Option<&str>,
    ) -> Result<Self, String> {
        let version = version(exe)?;
        let reservation =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| "无法分配 TsuLab 控制端口")?;
        let address = reservation
            .local_addr()
            .map_err(|_| "无法读取 TsuLab 控制端口")?;
        let inspect_nodes = |entries: &[String]| {
            if matches!(version.as_str(), "0.1.2" | "0.1.1" | "0.1.0") {
                Ok(vec![])
            } else {
                inspect(exe, entries)
            }
        };
        let Projection {
            config,
            nodes,
            proxy_address,
        } = if let Some(original) = original {
            lab::project_refresh_from_with(raw, original, address, active, inspect_nodes)
        } else {
            lab::project_with(raw, address, active, inspect_nodes)
        }?;
        let tun = config["mode"].as_str() == Some("adapter");
        if tun {
            super::pilot::tun_available(exe)?;
        }
        with_config(&config, |path| {
            let mut child = command(exe)
                .arg("--config")
                .arg(path)
                .arg(if tun {
                    "--managed-preflight"
                } else {
                    "--check"
                })
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|_| "无法执行 TsuLab 配置预检")?;
            if !wait(&mut child, Duration::from_secs(if tun { 18 } else { 3 }))?.success() {
                return Err(kernel_error(&mut child, "TsuLab 配置预检失败"));
            }
            Ok(())
        })?;
        Ok(Self {
            version,
            nodes,
            active: config["active"].as_str().unwrap_or_default().into(),
            config,
            address,
            proxy_address,
        })
    }

    pub(super) fn selection_key(&self, name: &str) -> String {
        if name == "direct" {
            return name.to_owned();
        }
        self.nodes
            .iter()
            .find(|n| n["name"] == name && n["persistent"] == true && n["supported"] == true)
            .and_then(|n| n["id"].as_str())
            .map_or_else(|| name.to_owned(), |id| format!("@tsui:{id}"))
    }

    pub(super) fn set_active(&mut self, name: &str) {
        self.active = name.into();
        self.config["active"] = toml_edit::value(name);
    }

    pub(super) fn launch(self, exe: &Path) -> Result<Process, String> {
        // The previous kernel may use this port until it has stopped.
        drop(
            TcpListener::bind(self.proxy_address)
                .map_err(|err| format!("TsuLab 代理端口不可用或已被占用：{err}"))?,
        );
        let tun = self.tun();
        let job = job()?;
        let base = format!("http://{}", self.address);
        let logs = Arc::new(Mutex::new(RuntimeLogs::default()));
        with_config(&self.config, |path| {
            let mut command = command(exe);
            command.arg("--config").arg(path).stderr(Stdio::piped());
            if tun {
                command.arg("--supervised").stdin(Stdio::piped());
            }
            let mut child = command.spawn().map_err(|_| "无法启动 TsuLab")?;
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0
            {
                let _ = child.kill();
                let _ = child.wait();
                return Err("无法将 TsuLab 纳入宿主退出回收".into());
            }
            if tun
                && !child
                    .stdin
                    .take()
                    .is_some_and(|mut pipe| pipe.write_all(&[1]).is_ok())
            {
                let _ = child.kill();
                let _ = child.wait();
                return Err("无法向受管 TsuLab 发送启动许可".into());
            }
            let deadline = Instant::now() + Duration::from_secs(if tun { 45 } else { 4 });
            let agent = agent();
            let expected = format!("tsu-lab-{}", self.version);
            loop {
                if let Some(exit) = child.try_wait().map_err(|_| "无法读取 TsuLab 状态")? {
                    return Err(kernel_error(
                        &mut child,
                        &format!("TsuLab 启动后退出（{exit}）"),
                    ));
                }
                if owns_listener(&child, self.address)
                    && owns_listener(&child, self.proxy_address)
                    && read(&agent, &base, "status").is_ok_and(|s| {
                        s["version"] == expected
                            && (!tun || s["tun"] == true)
                            && s["active"] == self.active
                            && s["exits"].is_array()
                    })
                {
                    logs.lock()
                        .unwrap()
                        .push(format!("TsuLab {} 已启动", self.version));
                    if let Some(pipe) = child.stderr.take() {
                        let logs = Arc::clone(&logs);
                        thread::spawn(move || {
                            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                                logs.lock().unwrap().push(line);
                            }
                        });
                    }
                    return Ok(child);
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("TsuLab 自有控制接口未就绪".into());
                }
                thread::sleep(Duration::from_millis(50));
            }
        })
        .map_err(|error| {
            if tun && let Err(cleanup) = wait_network_job(&job).and_then(|()| verify_released(exe))
            {
                return format!("{error}，{cleanup}");
            }
            error
        })
        .map(|child| Process {
            plan: self,
            exe: exe.to_owned(),
            child,
            base,
            logs,
            _job: job,
        })
    }
}

pub(super) fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout(Duration::from_millis(800))
        .build()
}

pub(super) fn preview_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout(Duration::from_secs(12))
        .build()
}

pub(super) fn read(agent: &ureq::Agent, base: &str, route: &str) -> Result<Value, String> {
    read_request(agent.get(&format!("{base}/{route}")))
}

pub(super) fn read_request(request: ureq::Request) -> Result<Value, String> {
    let response = request.call().map_err(|_| "TsuLab 控制接口不可用")?;
    serde_json::from_reader(response.into_reader().take(1 << 20))
        .map_err(|_| "TsuLab 控制响应无效".into())
}

fn switch_failure(error: ureq::Error, target: &str) -> String {
    match error {
        ureq::Error::Status(code, response) => {
            let mut body = Vec::new();
            let _ = response.into_reader().take(1 << 16).read_to_end(&mut body);
            let body = String::from_utf8_lossy(&body);
            let body = body.trim();
            if body.is_empty() {
                format!("TsuLab 拒绝切换{target}（HTTP {code}）")
            } else {
                format!("TsuLab 拒绝切换{target}（HTTP {code}）：{body}")
            }
        }
        ureq::Error::Transport(error) => format!("TsuLab 控制接口不可用：{error}"),
    }
}

#[derive(Default)]
struct RuntimeLogs {
    last: u64,
    lines: VecDeque<(u64, String)>,
}

impl RuntimeLogs {
    fn push(&mut self, line: String) {
        if self.lines.len() == 400 {
            self.lines.pop_front();
        }
        self.last += 1;
        self.lines.push_back((self.last, line));
    }
}

pub(super) struct Process {
    pub(super) plan: Plan,
    exe: PathBuf,
    pub(super) child: Child,
    pub(super) base: String,
    logs: Arc<Mutex<RuntimeLogs>>,
    _job: OwnedHandle,
}

impl Process {
    pub(super) fn logs(&self, since: u64) -> Value {
        let logs = self.logs.lock().unwrap();
        let lines = logs
            .lines
            .iter()
            .filter(|(id, _)| *id > since)
            .map(|(_, text)| json!({"text":text}))
            .collect::<Vec<_>>();
        json!({"last":logs.last,"lines":lines})
    }

    pub(super) fn online(&self) -> bool {
        !super::child_exited(&self.child, 0) && owns_listener(&self.child, self.plan.address)
    }

    pub(super) fn stop(&mut self) -> Result<(), String> {
        if self.online()
            && agent()
                .post(&format!("{}/quit", self.base))
                .send_bytes(&[])
                .is_ok()
            && super::child_exited(&self.child, if self.plan.tun() { 10000 } else { 1500 })
        {
            return self.verify_released();
        }
        if !super::child_exited(&self.child, 0) {
            let _ = self.child.kill();
        }
        if !super::child_exited(&self.child, 1500) {
            return Err("无法停止 TSUI 创建的 TsuLab 进程".into());
        }
        self.verify_released()
    }

    fn verify_released(&self) -> Result<(), String> {
        if self.plan.tun() {
            wait_network_job(&self._job)?;
            verify_released(&self.exe)?;
        }
        Ok(())
    }

    pub(super) fn switch(&self, name: &str) -> Result<(), String> {
        if !self.online() {
            return Err("TsuLab 未运行".into());
        }
        let query: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("exit", name)
            .finish();
        let agent = agent();
        agent
            .post(&format!("{}/switch?{query}", self.base))
            .send_bytes(&[])
            .map_err(|error| switch_failure(error, "节点"))?;
        if read(&agent, &self.base, "status")?["active"] != name {
            return Err("无法确认 TsuLab 节点选择".into());
        }
        Ok(())
    }

    pub(super) fn switch_lane(&self, lane: &str, exit: &str) -> Result<(), String> {
        if !self.online() {
            return Err("TsuLab 未运行".into());
        }
        let query: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("lane", lane)
            .append_pair("exit", exit)
            .finish();
        let agent = agent();
        agent
            .post(&format!("{}/switch?{query}", self.base))
            .send_bytes(&[])
            .map_err(|error| switch_failure(error, "分流组出口"))?;
        let status = read(&agent, &self.base, "status")?;
        let confirmed = status["lanes"].as_array().is_some_and(|lanes| {
            lanes
                .iter()
                .any(|item| item["name"] == json!(lane) && item["exit"] == json!(exit))
        });
        if !confirmed {
            return Err("无法确认 TsuLab 分流组出口".into());
        }
        Ok(())
    }
}
