use crate::{api, app, geo, groups, view, web};
use api::{Job, Readout};
use crossterm::{
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind,
        KeyModifiers,
    },
    execute,
};
use std::{
    env, io,
    time::{Duration, Instant},
};

#[cfg(windows)]
fn default_web_root() -> Result<std::path::PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("web"));
        candidates.push(dir.join("web").join("dist"));
    }
    if let Ok(cwd) = env::current_dir() {
        candidates.push(cwd.join("web").join("dist"));
        candidates.push(cwd.join("web"));
    }
    candidates
        .into_iter()
        .find(|path| path.join("index.html").is_file())
        .ok_or_else(|| {
            "找不到 Web 构建目录，请将 web 目录放在程序旁，或运行：tsubasa-tui tray web/dist 8787"
                .into()
        })
}

pub fn run() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if env::args().nth(1).as_deref() == Some("kernel-switch") {
        return crate::kernel::executor();
    }
    let mut args = env::args().skip(1);
    #[cfg(windows)]
    if env::args().nth(1).as_deref() == Some("--elevated-kernel") {
        return crate::tray::run_elevated_kernel(env::args_os().skip(2).collect());
    }
    if let Some(mode) = env::args().nth(1)
        && matches!(
            mode.as_str(),
            "update-executor" | "--update-executor" | "update-recover" | "--update-recover"
        )
    {
        let Some(path) = env::args().nth(2) else {
            return Ok(());
        };
        let result = if mode.contains("executor") {
            crate::update::executor_entry(&path)
        } else {
            crate::update::recover_entry(&path)
        };
        if let Err(err) = result {
            crate::update::log_executor_error(&format!("{mode} 失败：{err}"));
        }
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    if env::args().nth(1).as_deref() == Some("host") {
        return crate::host::run(args.skip(1).collect()).map_err(|e| e.to_string());
    }
    let mut addr = None;
    let mut status = false;
    #[cfg(windows)]
    let mut elevated_run = false;
    #[cfg(windows)]
    let mut local_pilot = false;
    #[cfg(windows)]
    let mut tui = false;
    let mut panel = None;
    #[cfg(windows)]
    let mut yamabiko = None;
    #[cfg(windows)]
    let mut yamabiko_config = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-control" | "--control" => addr = Some(args.next().ok_or("缺少控制地址")?),
            #[cfg(windows)]
            "--elevated-run" => elevated_run = true,
            #[cfg(windows)]
            "--local-pilot" => local_pilot = true,
            #[cfg(windows)]
            "--yamabiko" => {
                yamabiko = Some(std::path::PathBuf::from(
                    args.next().ok_or("缺少 yamabiko 路径")?,
                ))
            }
            #[cfg(windows)]
            "--config" => {
                yamabiko_config = Some(std::path::PathBuf::from(
                    args.next().ok_or("缺少 yamabiko 配置路径")?,
                ))
            }
            "status" => status = true,
            "tui" => {
                #[cfg(windows)]
                {
                    tui = true;
                }
            }
            "web" => {
                let root = args.next().ok_or("需要 Web 构建目录，如 web/dist")?;
                let port = args.next().map_or(Ok(8787), |port| {
                    port.parse::<u16>().map_err(|_| "无效的 Web 端口")
                })?;
                if status || args.next().is_some() {
                    return Err("用法：tsubasa-tui [--control 地址] web 目录 [端口]".into());
                }
                panel = Some((std::path::PathBuf::from(root), port, false));
                break;
            }
            #[cfg(windows)]
            "tray" => {
                let root = match args.next() {
                    Some(root) => std::path::PathBuf::from(root),
                    None => default_web_root()?,
                };
                let port = args.next().map_or(Ok(8787), |port| {
                    port.parse::<u16>().map_err(|_| "无效的 Web 端口")
                })?;
                if status || args.next().is_some() {
                    return Err("用法：tsubasa-tui [--control 地址] tray [web目录] [端口]".into());
                }
                panel = Some((root, port, true));
                break;
            }
            #[cfg(not(windows))]
            "tray" => return Err("系统托盘仅支持 Windows".into()),
            #[cfg(target_os = "linux")]
            "tun-addr" => return crate::tunaddr::run(args.collect()),
            "dns-cn" => {
                let (rules, _) = geo::load("geosite", "cn", "direct")?;
                use std::io::Write;
                let mut stdout = io::BufWriter::new(io::stdout().lock());
                for rule in rules.iter() {
                    writeln!(stdout, "{rule}").map_err(|e| e.to_string())?;
                }
                return stdout.flush().map_err(|e| e.to_string());
            }
            "init-groups" => {
                let src = args.next().ok_or("需要源配置路径")?;
                let dest = args.next().ok_or("需要新配置路径")?;
                return groups::prepare(src.as_ref(), dest.as_ref(), args);
            }
            "check-endpoints" => {
                let path = args.next().ok_or("需要 Yamabiko 配置路径")?;
                let raw = std::fs::read_to_string(&path)
                    .map_err(|err| format!("无法读取 Yamabiko 配置：{err}"))?;
                if !crate::config::has_endpoints(&raw)? {
                    return Err("尚未配置代理节点，请先在 Web 面板的订阅页导入节点或订阅".into());
                }
                return Ok(());
            }
            "-h" | "--help" => {
                #[cfg(windows)]
                println!(
                    "tsubasa-tui [--control 127.0.0.1:9301] [--yamabiko 路径] [--config 路径] [status | tui | web 目录 [端口] | tray [web目录] [端口]]\nWindows 无参数运行进入系统托盘并启动已选内核；--local-pilot 允许在普通权限下启动托盘。左键单击托盘图标在浏览器打开 Web 控制面板。tui 进入终端界面。"
                );
                #[cfg(not(windows))]
                println!(
                    "tsubasa-tui [--control 127.0.0.1:9301] [status | web 目录 [端口]]\n仅连接本机 yamabiko。进入 TUI 后按 ? 查看帮助。"
                );
                return Ok(());
            }
            _ => return Err("未知参数，使用 --help 查看用法".into()),
        }
    }
    #[cfg(windows)]
    if panel.is_none() && !status && !tui {
        // Windows 独立客户端：双击 exe 即进入托盘并提供 Web 面板。
        panel = Some((default_web_root()?, 8787, true));
    }
    #[cfg(windows)]
    if panel.as_ref().is_some_and(|(_, _, tray)| *tray) {
        crate::tray::set_paths(yamabiko, yamabiko_config);
        if addr.is_none() {
            addr = crate::tray::config_path()
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|raw| {
                    raw.trim_start_matches('\u{feff}')
                        .parse::<toml_edit::DocumentMut>()
                        .ok()
                })
                .and_then(|doc| doc.get("control")?.as_str().map(str::to_owned))
                .filter(|value| !value.trim().is_empty());
        }
    }
    let addr = addr.as_deref().unwrap_or("127.0.0.1:9301").trim();
    let addr = addr.trim_start_matches("http://").trim_end_matches('/');
    let addr = addr
        .strip_prefix("localhost:")
        .map(|p| format!("127.0.0.1:{p}"))
        .unwrap_or_else(|| addr.to_owned());
    let socket = addr
        .parse::<std::net::SocketAddr>()
        .map_err(|_| "控制地址格式应为 127.0.0.1:端口")?;
    if !socket.ip().is_loopback() {
        return Err("请使用本机回环地址连接控制接口".into());
    }
    let base = format!("http://{socket}");
    #[cfg(windows)]
    if let Some((_, port, true)) = &panel
        && !elevated_run
        && !local_pilot
        && !(crate::tray::pilot_preferred() && crate::tray::pilot_preferred_proxy())
        && !crate::tray::is_elevated()
    {
        if crate::web::panel_already_running(*port) {
            crate::tray::open_url(&format!("http://127.0.0.1:{port}"));
            return Ok(());
        }
        if let Err(err) = crate::tray::relaunch_elevated() {
            crate::tray::show_startup_error(&err);
        }
        return Ok(());
    }
    if let Some((root, port, tray)) = panel {
        return web::serve(&base, root.as_path(), port, tray);
    }
    if status {
        let v = api::request(&api::agent(), &base, Job::Get(Readout::Status)).1?;
        println!(
            "出口 {}  加密 {}  ↓ {}  ↑ {}",
            app::text(&v["active"]),
            app::text(&v["stats"]["secured"]),
            app::bytes(v["stats"]["bytes_down"].as_u64().unwrap_or(0)),
            app::bytes(v["stats"]["bytes_up"].as_u64().unwrap_or(0))
        );
        return Ok(());
    }
    let mut terminal = ratatui::try_init().map_err(|e| e.to_string())?;
    let result = (|| -> io::Result<()> {
        execute!(io::stdout(), EnableBracketedPaste)?;
        let (tx, rx) = api::worker(base);
        let mut a = app::App::new(tx);
        let mut next = Instant::now();
        let mut dirty = true;
        loop {
            if Instant::now() >= next {
                a.poll(false);
                next = Instant::now() + Duration::from_secs(a.interval);
                dirty = true;
            }
            for answer in rx.try_iter() {
                a.receive(answer);
                dirty = true;
            }
            if dirty {
                terminal.draw(|f| view::draw(f, &mut a))?;
                dirty = false;
            }
            if event::poll(Duration::from_millis(100))? {
                dirty = true;
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => {
                        if k.code == KeyCode::Char('c')
                            && k.modifiers.contains(KeyModifiers::CONTROL)
                            || a.key(k.code)
                        {
                            break;
                        }
                    }
                    Event::Paste(s) => a.paste(&s),
                    _ => {}
                }
            }
        }
        Ok(())
    })();
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    result.map_err(|e| e.to_string())
}
