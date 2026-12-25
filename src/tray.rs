//! Windows 系统托盘：显示 Web 控制面板、切换 TUN 模式与开机启动。
//!
//! 仅在 Windows 编译；Linux 版不包含此模块。

mod elevated;

use self::elevated::{ElevatedKernel, kernel_job, launch_elevated};
pub use self::elevated::{is_elevated, run_elevated_kernel};
use crate::{api, config, updater};
use serde_json::Value;
use std::{
    env,
    ffi::c_void,
    fs,
    io::Read,
    mem::{size_of, zeroed},
    os::windows::{
        io::{AsRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command},
    ptr::{null, null_mut},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicIsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WAIT_OBJECT_0, WPARAM},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject, HBITMAP,
    },
    System::{
        Console::{GetConsoleProcessList, GetConsoleWindow},
        LibraryLoader::GetModuleHandleW,
        Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey,
            RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
        },
        Threading::{CREATE_NO_WINDOW, TerminateProcess, WaitForSingleObject},
    },
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
            Shell_NotifyIconW, ShellExecuteW,
        },
        WindowsAndMessaging::{
            AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
            DestroyIcon, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, HICON, HMENU,
            ICONINFO, IDC_ARROW, IDI_APPLICATION, IDYES, LoadCursorW, LoadIconW,
            MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MF_CHECKED,
            MF_SEPARATOR, MF_STRING, MSG, MessageBoxW, PostMessageW, PostQuitMessage,
            RegisterClassExW, RegisterWindowMessageW, SW_HIDE, SW_SHOWNORMAL, SetForegroundWindow,
            ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
            TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
            WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
        },
    },
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "TSUI";
const WM_TRAY: u32 = WM_APP + 1;
const WM_REFRESH: u32 = WM_APP + 2;
const ID_SHOW: u32 = 1;
const ID_TUN: u32 = 2;
const ID_STARTUP: u32 = 3;
const ID_QUIT: u32 = 4;
const ID_RESTART: u32 = 5;
const ID_UPDATE: u32 = 6;
const ID_CONFIG: u32 = 7;
pub const CANCEL_MESSAGE: &str = "已取消管理员授权，未开始重新加载";

struct Shared {
    base: String,
    panel_url: String,
    exe: PathBuf,
    web_root: PathBuf,
    port: u16,
    core: Option<PathBuf>,
    config: Option<PathBuf>,
    tun: AtomicBool,
    busy: AtomicBool,
    kernel: Mutex<Option<Child>>,
    elevated: Mutex<Option<ElevatedKernel>>,
    _job: Option<OwnedHandle>,
    hwnd: AtomicIsize,
    icon_on: AtomicIsize,
    icon_off: AtomicIsize,
    taskbar_created: u32,
}

static SHARED: OnceLock<Shared> = OnceLock::new();
static PATHS: OnceLock<(Option<PathBuf>, Option<PathBuf>)> = OnceLock::new();

/// 记录命令行传入的 yamabiko 可执行文件与配置路径（优先于环境变量和自动查找）。
pub fn set_paths(core: Option<PathBuf>, config: Option<PathBuf>) {
    let _ = PATHS.set((core, config));
}

/// 在后台线程创建托盘图标并开始消息循环，不阻塞 Web 服务。
pub fn start(base: &str, panel_url: &str, web_root: &Path, port: u16) {
    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("tsubasa-tui.exe"));
    let (core, config) = resolve_paths();
    let control = base.strip_prefix("http://").unwrap_or(base);
    if let Some(path) = &config
        && let Err(err) = config::ensure_windows_config(path, control)
    {
        eprintln!("{err}");
    }
    let taskbar_created = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
    // 已提权启动的托盘进程把自身与内核放进同一 Job，退出时一并清理内核。
    let job = if is_elevated() {
        match kernel_job() {
            Ok(job) => Some(job),
            Err(err) => {
                eprintln!("{err}");
                None
            }
        }
    } else {
        None
    };
    let shared = Shared {
        base: base.to_owned(),
        panel_url: panel_url.to_owned(),
        exe,
        web_root: web_root.to_path_buf(),
        port,
        core,
        config,
        tun: AtomicBool::new(false),
        busy: AtomicBool::new(false),
        kernel: Mutex::new(None),
        elevated: Mutex::new(None),
        _job: job,
        hwnd: AtomicIsize::new(0),
        icon_on: AtomicIsize::new(0),
        icon_off: AtomicIsize::new(0),
        taskbar_created,
    };
    if SHARED.set(shared).is_err() {
        return;
    }
    let shared = SHARED.get().expect("tray state");
    if let Err(err) = thread::Builder::new()
        .name("tsui-tray".into())
        .spawn(move || run_tray(shared))
    {
        eprintln!("TSUI 托盘启动失败：{err}");
    }
}

/// 解析同目录 yamabiko.toml 路径但不创建文件，供 Web 面板离线编辑配置使用。
pub fn config_path() -> Option<PathBuf> {
    resolve_paths().1
}

fn resolve_paths() -> (Option<PathBuf>, Option<PathBuf>) {
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));
    let overrides = PATHS.get().cloned().unwrap_or((None, None));
    let path = |explicit: Option<PathBuf>, variable: &str, name: &str| {
        explicit
            .or_else(|| env::var_os(variable).map(PathBuf::from))
            .or_else(|| exe_dir.as_ref().map(|dir| dir.join(name)))
            .map(absolute)
    };
    let core = path(overrides.0, "YAMABIKO_CORE", "yamabiko.exe");
    let config_path = path(overrides.1, "YAMABIKO_CONFIG", "yamabiko.toml");
    (core, config_path)
}

fn absolute(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        text.into_owned()
    }
}

fn quote_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// 以 UAC 管理员权限重新启动 TSUI 托盘进程，后续内核重启都直接复用该进程令牌。
pub fn relaunch_elevated() -> Result<(), String> {
    let exe = env::current_exe().map_err(|err| format!("无法定位 TSUI 程序：{err}"))?;
    let mut params = String::from("--elevated-run");
    for arg in env::args_os().skip(1) {
        if arg == "--elevated-run" {
            continue;
        }
        params.push(' ');
        params.push_str(&quote_arg(&arg.to_string_lossy()));
    }
    let _process = launch_elevated(&exe, &params).map_err(|err| {
        if err == CANCEL_MESSAGE {
            "已取消管理员授权，TSUI 未启动".into()
        } else {
            err
        }
    })?;
    Ok(())
}

/// 供更新执行器以管理员权限启动面板，沿用当前启动参数。
pub fn spawn_elevated(exe: &Path, args: &str) -> Result<std::os::windows::io::OwnedHandle, String> {
    launch_elevated(exe, args)
}

pub fn command_arg(arg: &str) -> String {
    quote_arg(arg)
}

/// 更新切换前准备：停止由 TSUI 管理的受管内核并移除托盘图标，返回更新前内核是否在线。
/// 外部内核不会被终止，新面板启动后会直接沿用。
pub fn prepare_update_exit() -> Result<bool, String> {
    let Some(shared) = SHARED.get() else {
        return Ok(false);
    };
    if shared.busy.swap(true, Ordering::SeqCst) {
        return Err("内核正在操作中，请稍候再试".into());
    }
    let online = kernel_fields(&shared.base).is_some();
    if let Err(err) = stop_owned_kernel(shared) {
        shared.busy.store(false, Ordering::SeqCst);
        return Err(err);
    }
    if let Ok(mut elevated) = shared.elevated.lock() {
        *elevated = None;
    }
    let hwnd = shared.hwnd.load(Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        remove_icon(shared, hwnd);
    }
    Ok(online)
}

fn run_tray(shared: &'static Shared) {
    hide_console_if_owned();
    unsafe {
        let icon_on = make_icon(true);
        let icon_off = make_icon(false);
        shared.icon_on.store(icon_on as isize, Ordering::SeqCst);
        shared.icon_off.store(icon_off as isize, Ordering::SeqCst);
        let fields = kernel_fields(&shared.base);
        shared
            .tun
            .store(fields.as_ref().is_some_and(is_tun), Ordering::SeqCst);
        let offline = fields.is_none();

        let hinst = GetModuleHandleW(null());
        let class_name = wide("TSUI.TrayWindow");
        let mut wc: WNDCLASSEXW = zeroed();
        wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = hinst;
        wc.lpszClassName = class_name.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassExW(&wc);

        let title = wide("TSUI");
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            eprintln!("TSUI 托盘：无法创建消息窗口");
            return;
        }
        shared.hwnd.store(hwnd as isize, Ordering::SeqCst);
        add_icon(shared, hwnd);

        thread::Builder::new()
            .name("tsui-tray-poll".into())
            .spawn(move || poll_loop(shared))
            .ok();

        // 托盘与内核是一个整体：托盘启动时若内核未运行，同步启动内核。
        if offline {
            auto_start(shared);
        }

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn poll_loop(shared: &'static Shared) {
    loop {
        thread::sleep(Duration::from_secs(1));
        let now = probe_tun(&shared.base);
        if shared.tun.swap(now, Ordering::SeqCst) != now {
            let hwnd = shared.hwnd.load(Ordering::SeqCst) as HWND;
            if !hwnd.is_null() {
                unsafe {
                    PostMessageW(hwnd, WM_REFRESH, 0, 0);
                }
            }
        }
    }
}

fn hide_console_if_owned() {
    unsafe {
        let mut pids = [0u32; 2];
        let count = GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32);
        if count == 1 {
            let hwnd = GetConsoleWindow();
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let shared = SHARED.get();
        match msg {
            WM_TRAY => {
                let event = (lparam as u32) & 0xFFFF;
                if let Some(shared) = shared {
                    match event {
                        WM_LBUTTONUP => open_panel(shared),
                        WM_RBUTTONUP => show_menu(shared, hwnd),
                        _ => {}
                    }
                }
                0
            }
            WM_REFRESH => {
                if let Some(shared) = shared {
                    refresh_icon(shared);
                }
                0
            }
            WM_CLOSE => {
                if let Some(shared) = shared {
                    quit(shared, hwnd);
                }
                0
            }
            WM_DESTROY => {
                if let Some(shared) = shared {
                    remove_icon(shared, hwnd);
                }
                PostQuitMessage(0);
                0
            }
            _ => {
                if let Some(shared) = shared
                    && shared.taskbar_created != 0
                    && msg == shared.taskbar_created
                {
                    add_icon(shared, hwnd);
                    return 0;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
    }
}

fn icon_handle(shared: &Shared, tun: bool) -> HICON {
    let raw = if tun {
        shared.icon_on.load(Ordering::SeqCst)
    } else {
        shared.icon_off.load(Ordering::SeqCst)
    };
    if raw == 0 { null_mut() } else { raw as HICON }
}

fn tip_text(tun: bool) -> &'static str {
    if tun {
        "TSUI · TUN 已启用"
    } else {
        "TSUI · TUN 已关闭"
    }
}

unsafe fn fill_nid(nid: &mut NOTIFYICONDATAW, hwnd: HWND, icon: HICON, tip: &str, flags: u32) {
    unsafe {
        *nid = zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = flags;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon;
        let text = wide(tip);
        let len = text.len().min(nid.szTip.len());
        nid.szTip[..len].copy_from_slice(&text[..len]);
    }
}

fn add_icon(shared: &Shared, hwnd: HWND) {
    unsafe {
        let tun = shared.tun.load(Ordering::SeqCst);
        let mut nid: NOTIFYICONDATAW = zeroed();
        fill_nid(
            &mut nid,
            hwnd,
            icon_handle(shared, tun),
            tip_text(tun),
            NIF_MESSAGE | NIF_ICON | NIF_TIP,
        );
        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            eprintln!("TSUI 托盘：无法添加托盘图标");
        }
    }
}

fn refresh_icon(shared: &Shared) {
    let hwnd = shared.hwnd.load(Ordering::SeqCst) as HWND;
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let tun = shared.tun.load(Ordering::SeqCst);
        let mut nid: NOTIFYICONDATAW = zeroed();
        fill_nid(
            &mut nid,
            hwnd,
            icon_handle(shared, tun),
            tip_text(tun),
            NIF_ICON | NIF_TIP,
        );
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn remove_icon(shared: &Shared, hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &nid);
        let on = shared.icon_on.swap(0, Ordering::SeqCst) as HICON;
        let off = shared.icon_off.swap(0, Ordering::SeqCst) as HICON;
        if !on.is_null() {
            DestroyIcon(on);
        }
        if !off.is_null() {
            DestroyIcon(off);
        }
    }
}

fn show_menu(shared: &'static Shared, hwnd: HWND) {
    unsafe {
        let tun = shared.tun.load(Ordering::SeqCst);
        let startup = autostart_enabled();
        let menu: HMENU = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let show = wide("打开面板");
        let config_label = wide("编辑内核配置");
        let tun_label = wide("TUN 模式");
        let restart_label = wide("重启内核");
        let update_label = wide("检查内核更新");
        let startup_label = wide("开机启动");
        let quit_label = wide("退出");
        AppendMenuW(menu, MF_STRING, ID_SHOW as usize, show.as_ptr());
        AppendMenuW(menu, MF_STRING, ID_CONFIG as usize, config_label.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(
            menu,
            MF_STRING | if tun { MF_CHECKED } else { 0 },
            ID_TUN as usize,
            tun_label.as_ptr(),
        );
        AppendMenuW(menu, MF_STRING, ID_RESTART as usize, restart_label.as_ptr());
        AppendMenuW(menu, MF_STRING, ID_UPDATE as usize, update_label.as_ptr());
        AppendMenuW(
            menu,
            MF_STRING | if startup { MF_CHECKED } else { 0 },
            ID_STARTUP as usize,
            startup_label.as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, ID_QUIT as usize, quit_label.as_ptr());

        let mut point: POINT = zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenuEx(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            point.x,
            point.y,
            hwnd,
            null(),
        ) as u32;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);

        match command {
            ID_SHOW => open_panel(shared),
            ID_CONFIG => open_config(shared),
            ID_TUN => toggle_tun(shared),
            ID_RESTART => restart_kernel(shared),
            ID_UPDATE => update_kernel(shared),
            ID_STARTUP => toggle_startup(shared),
            ID_QUIT => quit(shared, hwnd),
            _ => {}
        }
    }
}

/// 在默认浏览器中打开 URL；失败返回 false。
pub fn open_url(url: &str) -> bool {
    unsafe {
        let verb = wide("open");
        let url = wide(url);
        let result = ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
        (result as isize) > 32
    }
}

fn open_panel(shared: &Shared) {
    if !open_url(&shared.panel_url) {
        message_box("无法打开默认浏览器，请手动访问面板地址。", MB_ICONWARNING);
    }
}

fn open_config(shared: &Shared) {
    let Some(path) = shared.config.as_ref() else {
        message_box("找不到内核配置路径。", MB_ICONWARNING);
        return;
    };
    if Command::new("notepad.exe").arg(path).spawn().is_err() {
        message_box("无法打开内核配置。", MB_ICONWARNING);
    }
}

fn quit(shared: &Shared, hwnd: HWND) {
    if shared.busy.swap(true, Ordering::SeqCst) {
        message_box("正在处理内核操作，请稍后退出。", MB_ICONINFORMATION);
        return;
    }
    if let Err(err) = stop_owned_kernel(shared) {
        shared.busy.store(false, Ordering::SeqCst);
        message_box(&err, MB_ICONWARNING);
        return;
    }
    remove_icon(shared, hwnd);
    std::process::exit(0);
}

fn toggle_startup(shared: &Shared) {
    let result = if autostart_enabled() {
        set_autostart(false, "")
    } else {
        set_autostart(true, &startup_command(shared))
    };
    if let Err(err) = result {
        message_box(&err, MB_ICONWARNING);
    }
}

fn startup_command(shared: &Shared) -> String {
    let control = shared.base.strip_prefix("http://").unwrap_or(&shared.base);
    let mut command = format!(
        "{} --control {}",
        quote_arg(&display_path(&shared.exe)),
        control
    );
    if let Some(core) = &shared.core {
        command.push_str(&format!(" --yamabiko {}", quote_arg(&display_path(core))));
    }
    if let Some(config) = &shared.config {
        command.push_str(&format!(" --config {}", quote_arg(&display_path(config))));
    }
    command.push_str(&format!(
        " tray {} {}",
        quote_arg(&display_path(&shared.web_root)),
        shared.port
    ));
    command
}

pub fn show_startup_error(error: &str) {
    message_box(error, MB_ICONWARNING);
}

fn message_box(text: &str, flags: u32) {
    let text = wide(text);
    let title = wide("TSUI");
    unsafe {
        MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | flags);
    }
}

fn confirm_box(text: &str) -> bool {
    let text = wide(text);
    let title = wide("TSUI");
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

fn probe_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(400))
            .timeout(Duration::from_millis(900))
            .build()
    })
}

fn kernel_fields(base: &str) -> Option<Value> {
    let response = probe_agent()
        .get(&format!("{base}/config/fields"))
        .call()
        .ok()?;
    if response.status() != 200 {
        return None;
    }
    serde_json::from_reader(response.into_reader().take(1 << 20)).ok()
}

fn is_tun(fields: &Value) -> bool {
    let tun_addr = fields["tun_addr"].as_str().unwrap_or("").trim();
    !tun_addr.is_empty()
        && !config::is_proxy_mode(fields["mode"].as_str(), fields["socks_listen"].as_str())
}

fn probe_tun(base: &str) -> bool {
    kernel_fields(base).is_some_and(|fields| is_tun(&fields))
}

fn post_refresh(shared: &Shared) {
    let hwnd = shared.hwnd.load(Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        unsafe {
            PostMessageW(hwnd, WM_REFRESH, 0, 0);
        }
    }
}

fn finish_kernel_action(shared: &Shared, result: Result<(), String>, quiet_cancel: bool) {
    let now = probe_tun(&shared.base);
    shared.tun.store(now, Ordering::SeqCst);
    shared.busy.store(false, Ordering::SeqCst);
    post_refresh(shared);
    if let Err(err) = result
        && !(quiet_cancel && err == CANCEL_MESSAGE)
    {
        message_box(&err, MB_ICONWARNING);
    }
}

fn auto_start(shared: &'static Shared) {
    if shared.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = thread::Builder::new()
        .name("tsui-autostart".into())
        .spawn(move || {
            let resume = crate::update::take_kernel_resume();
            let ready = shared
                .config
                .as_ref()
                .and_then(|path| fs::read_to_string(path).ok())
                .and_then(|raw| config::has_endpoints(&raw).ok())
                .unwrap_or(false);
            let result = if kernel_fields(&shared.base).is_some() {
                Ok(())
            } else if resume == Some(false) {
                // 升级前受管内核处于离线状态：保持离线，不自动恢复。
                Ok(())
            } else if !ready {
                // 基础配置不含节点/订阅：等待用户在 Web 面板添加后再手动重启内核。
                Ok(())
            } else {
                start_kernel(shared, false)
            };
            finish_kernel_action(shared, result, true);
        });
}

/// 在 Web 应用任务线程中运行，返回实际的取消或启动错误。
pub fn restart_for_web() -> Result<(), String> {
    let shared = SHARED
        .get()
        .ok_or("托盘模式未运行，无法从 Web 面板重启内核")?;
    if shared.busy.swap(true, Ordering::SeqCst) {
        return Err("内核正在操作中，请稍候重试".into());
    }
    let result = restart_managed(shared);
    finish_kernel_action(shared, Ok(()), false);
    result
}

fn toggle_tun(shared: &'static Shared) {
    if shared.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = thread::Builder::new()
        .name("tsui-tun".into())
        .spawn(move || {
            let result = if probe_tun(&shared.base) {
                stop_managed_kernel(shared).map(|_| ())
            } else {
                start_kernel(shared, true)
            };
            finish_kernel_action(shared, result, false);
        });
}

fn stop_managed_kernel(shared: &Shared) -> Result<bool, String> {
    if stop_owned_kernel(shared)? {
        return Ok(true);
    }
    if kernel_fields(&shared.base).is_some() {
        return Err("控制地址已被其他内核占用，请先关闭该内核。".into());
    }
    Ok(false)
}

fn stop_owned_kernel(shared: &Shared) -> Result<bool, String> {
    let mut kernel = shared.kernel.lock().expect("kernel process");
    if stop_child(&mut kernel, &shared.base)? {
        return Ok(true);
    }
    let mut elevated = shared.elevated.lock().expect("elevated kernel");
    match elevated.as_ref() {
        Some(session) if session.is_running() => session.stop(),
        _ => {
            *elevated = None;
            Ok(false)
        }
    }
}

fn child_exited(child: &Child, timeout: u32) -> bool {
    unsafe { WaitForSingleObject(child.as_raw_handle(), timeout) == WAIT_OBJECT_0 }
}

fn stop_child(kernel: &mut Option<Child>, base: &str) -> Result<bool, String> {
    let Some(process) = kernel.as_ref() else {
        return Ok(false);
    };
    if child_exited(process, 0) {
        *kernel = None;
        return Ok(false);
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(1))
        .build();
    if agent.post(&format!("{base}/quit")).send_bytes(&[]).is_ok() && child_exited(process, 4000) {
        *kernel = None;
        return Ok(true);
    }
    // The upstream control server may not have started yet.
    if !child_exited(process, 0) {
        unsafe { TerminateProcess(process.as_raw_handle(), 1) };
    }
    if !child_exited(process, 2000) {
        return Err("无法停止由 TSUI 启动的内核。请检查管理员权限。".into());
    }
    *kernel = None;
    Ok(true)
}

static KERNEL_RESTARTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn kernel_restarts() -> u32 {
    KERNEL_RESTARTS.load(Ordering::SeqCst)
}

fn restart_kernel(shared: &'static Shared) {
    if shared.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    thread::spawn(move || {
        let result = restart_managed(shared);
        finish_kernel_action(shared, result, true);
    });
}

fn restart_managed(shared: &Shared) -> Result<(), String> {
    let config = shared.config.as_ref().ok_or("找不到 yamabiko.toml")?;
    let raw = fs::read_to_string(config).map_err(|_| "找不到 yamabiko.toml")?;
    if !config::has_endpoints(&raw)? {
        return Err("尚未配置节点或订阅，请先在 Web 面板导入".into());
    }
    if !config::is_proxy_config(&raw) && !is_elevated() {
        // Get consent before stopping the current kernel.
        ensure_elevated(shared)?;
    }
    stop_managed_kernel(shared)?;
    start_kernel(shared, false)?;
    KERNEL_RESTARTS.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

fn update_kernel(shared: &'static Shared) {
    if shared.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = thread::Builder::new()
        .name("tsui-update".into())
        .spawn(move || {
            let result = run_update(shared);
            shared.busy.store(false, Ordering::SeqCst);
            let now = probe_tun(&shared.base);
            shared.tun.store(now, Ordering::SeqCst);
            post_refresh(shared);
            match result {
                Ok(Some(message)) => message_box(&message, MB_ICONINFORMATION),
                Ok(None) => {}
                Err(err) => message_box(&err, MB_ICONWARNING),
            }
        });
}

fn run_update(shared: &Shared) -> Result<Option<String>, String> {
    let core = shared
        .core
        .clone()
        .ok_or("找不到 yamabiko.exe：请确认内核位于程序目录中")?;
    let current = updater::installed_version(&core)
        .or_else(|| kernel_status_version(&shared.base))
        .unwrap_or_else(|| "未知".into());
    let release = updater::latest_release()?;
    if !updater::is_newer(&release.version, &current) {
        return Ok(Some(format!(
            "当前内核 {current} 已是最新版本（上游 {}）。",
            release.tag
        )));
    }
    let prompt = format!(
        "发现上游 yamabiko 内核新版本 {}（当前 {}）。\n\n是否下载并替换程序目录中的 {}？\n更新期间会短暂停止内核。",
        release.tag,
        current,
        core.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("yamabiko.exe")
    );
    if !confirm_box(&prompt) {
        return Ok(None);
    }
    let staged = updater::download_staged(&release, &core)?;
    let was_online = match stop_managed_kernel(shared) {
        Ok(was_running) => was_running,
        Err(err) => {
            let _ = fs::remove_file(&staged);
            return Err(err);
        }
    };
    // Release the executable held by the elevated session before replacing it.
    if let Some(session) = shared.elevated.lock().expect("elevated kernel").as_ref()
        && let Err(err) = session.shutdown()
    {
        let _ = fs::remove_file(&staged);
        return Err(err);
    }
    if let Err(err) = updater::install_staged(&staged, &core, &release.tag) {
        let restart = was_online
            .then(|| start_kernel(shared, false).err())
            .flatten();
        return Err(match restart {
            Some(restart) => format!("更新失败：{err}；并且旧内核重启失败：{restart}"),
            None => format!("更新失败：{err}"),
        });
    }
    if was_online {
        start_kernel(shared, false)
            .map_err(|err| format!("内核已更新到 {}，但重新启动失败：{err}", release.tag))?;
    }
    Ok(Some(format!("内核已更新到 {}。", release.tag)))
}

fn kernel_status_version(base: &str) -> Option<String> {
    let (_, value) = api::request(&api::agent(), base, api::Job::Get(api::Readout::Status));
    let value = value.ok()?;
    value["version"].as_str().map(str::to_owned)
}

/// `force_tun` switches the configuration to TUN before starting the kernel.
fn start_kernel(shared: &Shared, force_tun: bool) -> Result<(), String> {
    let core = shared.core.as_ref().ok_or(
        "找不到 yamabiko.exe：请将其放在 tsubasa-tui.exe 同目录，或设置环境变量 YAMABIKO_CORE",
    )?;
    let config = shared.config.as_ref().ok_or(
        "找不到 yamabiko.toml：请将其放在 tsubasa-tui.exe 同目录，或设置环境变量 YAMABIKO_CONFIG",
    )?;
    let raw = fs::read_to_string(config).map_err(|_| "无法读取 yamabiko.toml".to_owned())?;
    if !config::has_endpoints(&raw)? {
        return Err("尚未配置节点或订阅：请先在 Web 面板添加节点或订阅".into());
    }
    let direct = is_elevated();
    if force_tun {
        if !direct {
            ensure_elevated(shared)?;
        }
        stop_managed_kernel(shared)?;
    } else if kernel_fields(&shared.base).is_some() {
        return Ok(());
    }
    if force_tun || !config::is_proxy_config(&raw) {
        config::enable_tun_file(config)?;
        if direct {
            let mut kernel = shared.kernel.lock().expect("kernel process");
            if kernel
                .as_ref()
                .is_none_or(|process| child_exited(process, 0))
            {
                *kernel = Some(start_detached(core, config)?);
            }
        } else {
            ensure_elevated(shared)?;
            shared
                .elevated
                .lock()
                .expect("elevated kernel")
                .as_ref()
                .expect("active elevated session")
                .start()?;
        }
    } else {
        let mut kernel = shared.kernel.lock().expect("kernel process");
        if kernel
            .as_ref()
            .is_none_or(|process| child_exited(process, 0))
        {
            *kernel = Some(start_detached(core, config)?);
        }
    }
    wait_online(&shared.base, Duration::from_secs(15))
}

fn ensure_elevated(shared: &Shared) -> Result<(), String> {
    let mut elevated = shared.elevated.lock().expect("elevated kernel");
    if elevated.as_ref().is_some_and(ElevatedKernel::is_running) {
        return Ok(());
    }
    let core = shared.core.as_ref().ok_or("找不到 yamabiko.exe")?;
    let config = shared.config.as_ref().ok_or("找不到 yamabiko.toml")?;
    *elevated = Some(ElevatedKernel::launch(
        &shared.exe,
        core,
        config,
        &shared.base,
    )?);
    Ok(())
}

fn start_detached(core: &Path, config: &Path) -> Result<Child, String> {
    Command::new(core)
        .current_dir(core.parent().unwrap_or(Path::new(".")))
        .arg("-config")
        .arg(config)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|err| format!("无法启动 yamabiko：{err}"))
}

fn wait_online(base: &str, timeout: Duration) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_millis(300))
        .timeout(Duration::from_millis(800))
        .build();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if agent
            .get(&format!("{base}/status"))
            .call()
            .is_ok_and(|response| response.status() == 200)
        {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Err("已请求启动 yamabiko，但控制接口未就绪；请检查 yamabiko.exe、wintun.dll 与配置".into())
}

fn reg_open(access: u32) -> Option<HKEY> {
    let key = wide(RUN_KEY);
    let mut hkey: HKEY = null_mut();
    let result = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, access, &mut hkey) };
    (result == 0).then_some(hkey)
}

fn autostart_enabled() -> bool {
    let Some(hkey) = reg_open(KEY_QUERY_VALUE) else {
        return false;
    };
    let name = wide(RUN_VALUE);
    let mut len = 0u32;
    let result = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            null(),
            null_mut(),
            null_mut(),
            &mut len,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    result == 0 && len > 0
}

fn set_autostart(enabled: bool, command: &str) -> Result<(), String> {
    let Some(hkey) = reg_open(KEY_SET_VALUE) else {
        return Err("无法打开开机启动注册表项".into());
    };
    let name = wide(RUN_VALUE);
    let result = unsafe {
        if enabled {
            let data = wide(command);
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(hkey, name.as_ptr())
        }
    };
    unsafe {
        RegCloseKey(hkey);
    }
    // 删除一个本就不存在的值视为成功。
    if result == 0 || (!enabled && result == 2) {
        Ok(())
    } else {
        Err(format!("无法更新开机启动设置（错误 {result}）"))
    }
}

fn make_icon(active: bool) -> HICON {
    const SIZE: usize = 32;
    let (cr, cg, cb) = if active {
        (34.0, 197.0, 94.0)
    } else {
        (100.0, 116.0, 139.0)
    };
    let mut pixels = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (mut r_sum, mut g_sum, mut b_sum, mut covered) = (0.0, 0.0, 0.0, 0.0);
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f64 + (sx as f64 + 0.5) / 4.0;
                    let py = y as f64 + (sy as f64 + 0.5) / 4.0;
                    let dx = px - 15.5;
                    let dy = py - 15.5;
                    if dx * dx + dy * dy > 14.5 * 14.5 {
                        continue;
                    }
                    let in_t = ((7.5..=24.5).contains(&px) && (9.0..=13.0).contains(&py))
                        || ((13.5..=18.5).contains(&px) && (13.0..=24.0).contains(&py));
                    let (r, g, b) = if in_t {
                        (255.0, 255.0, 255.0)
                    } else {
                        (cr, cg, cb)
                    };
                    r_sum += r;
                    g_sum += g;
                    b_sum += b;
                    covered += 1.0;
                }
            }
            if covered > 0.0 {
                let coverage = covered / 16.0;
                let i = (y * SIZE + x) * 4;
                pixels[i] = ((b_sum / covered) * coverage) as u8;
                pixels[i + 1] = ((g_sum / covered) * coverage) as u8;
                pixels[i + 2] = ((r_sum / covered) * coverage) as u8;
                pixels[i + 3] = (coverage * 255.0) as u8;
            }
        }
    }
    unsafe { icon_from_pixels(&pixels).unwrap_or_else(|| LoadIconW(null_mut(), IDI_APPLICATION)) }
}

unsafe fn icon_from_pixels(pixels: &[u8]) -> Option<HICON> {
    unsafe {
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = 32;
        bmi.bmiHeader.biHeight = -32;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = null_mut();
        let color: HBITMAP =
            CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if color.is_null() || bits.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        let mask_bits = [0u8; 128];
        let mask: HBITMAP = CreateBitmap(32, 32, 1, 1, mask_bits.as_ptr() as *const c_void);
        if mask.is_null() {
            DeleteObject(color);
            return None;
        }
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        (!icon.is_null()).then_some(icon)
    }
}
