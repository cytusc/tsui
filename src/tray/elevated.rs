use super::{CANCEL_MESSAGE, child_exited, display_path, start_detached, stop_child, wide};
use std::{
    ffi::OsString,
    fs::OpenOptions,
    io,
    mem::{size_of, zeroed},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0,
    },
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    Storage::FileSystem::FILE_SHARE_READ,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
        Threading::{
            CreateEventW, GetCurrentProcess, INFINITE, OpenProcess, OpenProcessToken,
            PROCESS_DUP_HANDLE, PROCESS_SYNCHRONIZE, SetEvent, WaitForMultipleObjects,
            WaitForSingleObject,
        },
    },
    UI::{
        Shell::{SEE_MASK_NO_CONSOLE, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
        WindowsAndMessaging::SW_HIDE,
    },
};

const START: usize = 0;
const STOP: usize = 1;
const SHUTDOWN: usize = 2;
const RUNNING: usize = 3;
const IDLE: usize = 4;
const FAILED: usize = 5;
const EVENT_COUNT: usize = 6;

pub(super) struct ElevatedKernel {
    process: OwnedHandle,
    events: Vec<OwnedHandle>,
}

/// 当前进程是否已通过 UAC 获得管理员令牌。
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut size = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        ) != 0;
        CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

impl ElevatedKernel {
    pub(super) fn launch(
        exe: &Path,
        core: &Path,
        config: &Path,
        base: &str,
    ) -> Result<Self, String> {
        // Unnamed events are shared only with the approved helper. The command protocol
        // can start or stop this core and carries no executable paths after launch.
        let events: Vec<_> = (0..EVENT_COUNT)
            .map(|_| unsafe { CreateEventW(null(), 0, 0, null()) })
            .map(|handle| own_handle(handle, "无法创建内核控制事件"))
            .collect::<Result<_, _>>()?;
        let mut args = format!(
            "--elevated-kernel {} \"{}\" \"{}\" \"{base}\"",
            std::process::id(),
            display_path(core),
            display_path(config),
        );
        for event in &events {
            args.push_str(&format!(" {}", event.as_raw_handle() as usize));
        }
        let process = launch_elevated(exe, &args)?;
        if wait_any(&[process.as_raw_handle(), events[IDLE].as_raw_handle()])? != 1 {
            return Err("无法初始化内核管理员辅助进程".into());
        }
        Ok(Self { process, events })
    }

    pub(super) fn is_running(&self) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) != WAIT_OBJECT_0 }
    }

    pub(super) fn start(&self) -> Result<(), String> {
        self.request(START, "无法以管理员身份启动 yamabiko")
            .map(|_| ())
    }

    pub(super) fn stop(&self) -> Result<bool, String> {
        self.request(STOP, "无法停止以管理员身份运行的 yamabiko")
    }

    pub(super) fn shutdown(&self) -> Result<(), String> {
        if self.is_running() {
            signal(&self.events[SHUTDOWN])?;
            if unsafe { WaitForSingleObject(self.process.as_raw_handle(), 2_000) } != WAIT_OBJECT_0
            {
                return Err("无法关闭内核管理员辅助进程".into());
            }
        }
        Ok(())
    }

    fn request(&self, command: usize, failure: &str) -> Result<bool, String> {
        signal(&self.events[command])?;
        let responses = [
            self.process.as_raw_handle(),
            self.events[RUNNING].as_raw_handle(),
            self.events[IDLE].as_raw_handle(),
            self.events[FAILED].as_raw_handle(),
        ];
        match wait_any(&responses)? {
            1 => Ok(true),
            2 => Ok(false),
            3 => Err(failure.into()),
            _ => Err("内核管理员辅助进程已退出".into()),
        }
    }
}

pub fn run_elevated_kernel(args: Vec<OsString>) -> Result<(), String> {
    let [pid, core, config, base, event_args @ ..] = args.as_slice() else {
        return Err("无效的内核启动参数".into());
    };
    if event_args.len() != EVENT_COUNT {
        return Err("无效的内核控制事件参数".into());
    }
    let pid = pid
        .to_str()
        .and_then(|pid| pid.parse().ok())
        .ok_or("无效的 TSUI 进程 ID")?;
    let core = Path::new(core);
    let config = Path::new(config);
    let base = base.to_str().ok_or("无效的内核控制地址")?;
    let parent = own_handle(
        unsafe { OpenProcess(PROCESS_DUP_HANDLE | PROCESS_SYNCHRONIZE, 0, pid) },
        "无法连接 TSUI 进程",
    )?;
    let events: Vec<_> = event_args
        .iter()
        .map(|arg| duplicate_event(&parent, arg))
        .collect::<Result<_, _>>()?;
    // Keep the authorized executable open for this session and release it for an update.
    let _core_file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(core)
        .map_err(|err| format!("无法打开 yamabiko：{err}"))?;
    let _job = kernel_job(false)?;
    signal(&events[IDLE])?;
    let control = [
        parent.as_raw_handle(),
        events[SHUTDOWN].as_raw_handle(),
        events[STOP].as_raw_handle(),
        events[START].as_raw_handle(),
    ];
    let mut kernel = None;
    loop {
        let result = match wait_any(&control)? {
            0 | 1 => return Ok(()),
            2 => stop_child(&mut kernel, base, Some(config)),
            _ => (|| {
                if kernel.as_ref().is_none_or(|child| child_exited(child, 0)) {
                    kernel = Some(start_detached(core, config)?);
                }
                super::wait_online(
                    base,
                    config,
                    kernel.as_ref().expect("new Yamabiko child"),
                    std::time::Duration::from_secs(15),
                )?;
                Ok(true)
            })(),
        };
        let response = match result {
            Ok(true) => RUNNING,
            Ok(false) => IDLE,
            Err(err) => {
                eprintln!("{err}");
                FAILED
            }
        };
        signal(&events[response])?;
    }
}

fn duplicate_event(parent: &OwnedHandle, arg: &OsString) -> Result<OwnedHandle, String> {
    let source: usize = arg
        .to_str()
        .and_then(|arg| arg.parse().ok())
        .ok_or("无效的内核控制事件")?;
    let mut event = null_mut();
    if unsafe {
        DuplicateHandle(
            parent.as_raw_handle(),
            source as HANDLE,
            GetCurrentProcess(),
            &mut event,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    } == 0
    {
        return Err(format!(
            "无法连接内核控制事件：{}",
            io::Error::last_os_error()
        ));
    }
    own_handle(event, "无法连接内核控制事件")
}

fn own_handle(handle: HANDLE, error: &str) -> Result<OwnedHandle, String> {
    if handle.is_null() {
        return Err(format!("{error}：{}", io::Error::last_os_error()));
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn signal(event: &OwnedHandle) -> Result<(), String> {
    if unsafe { SetEvent(event.as_raw_handle()) } == 0 {
        return Err(format!(
            "无法发送内核控制事件：{}",
            io::Error::last_os_error()
        ));
    }
    Ok(())
}

fn wait_any(handles: &[HANDLE]) -> Result<u32, String> {
    let result =
        unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE) };
    if (WAIT_OBJECT_0..WAIT_OBJECT_0 + handles.len() as u32).contains(&result) {
        Ok(result - WAIT_OBJECT_0)
    } else {
        Err(format!(
            "等待内核控制事件失败：{}",
            io::Error::last_os_error()
        ))
    }
}

pub(super) fn kernel_job(allow_updater: bool) -> Result<OwnedHandle, String> {
    let job = own_handle(
        unsafe { CreateJobObjectW(null(), null()) },
        "无法创建内核进程组",
    )?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // Only children explicitly requesting CREATE_BREAKAWAY_FROM_JOB leave the tray job.
    if allow_updater {
        limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    }
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), GetCurrentProcess()) == 0
    } {
        return Err(format!(
            "无法配置内核进程组：{}",
            io::Error::last_os_error()
        ));
    }
    Ok(job)
}

#[test]
fn tray_job_keeps_kernel_but_releases_updater() {
    use std::os::windows::{io::IntoRawHandle, process::CommandExt};
    use std::process::{Command, Stdio};
    use windows_sys::Win32::System::{
        JobObjects::IsProcessInJob, Threading::CREATE_BREAKAWAY_FROM_JOB,
    };

    const MODE: &str = "TSUI_TEST_TRAY_JOB";
    let child = |mode: &str| {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.arg("tray_job_keeps_kernel_but_releases_updater")
            .env(MODE, mode);
        cmd
    };
    match std::env::var(MODE).as_deref() {
        Ok("probe") => {
            std::io::stdin().read_line(&mut String::new()).unwrap();
        }
        Ok("tray") => {
            // Let Windows close the job on process exit, just like the real tray.
            let job = kernel_job(true).unwrap().into_raw_handle();
            for (flags, expected) in [(0, true), (CREATE_BREAKAWAY_FROM_JOB, false)] {
                let mut process = child("probe")
                    .creation_flags(flags)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap();
                let mut member = 0;
                let ok = unsafe { IsProcessInJob(process.as_raw_handle(), job, &mut member) };
                assert!(process.wait().unwrap().success());
                assert_ne!(ok, 0);
                assert_eq!(member != 0, expected);
            }
        }
        _ => {
            // Assigning the test runner itself would affect unrelated tests.
            let output = child("tray").output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
        }
    }
}

pub(super) fn launch_elevated(exe: &Path, args: &str) -> Result<OwnedHandle, String> {
    let verb = wide("runas");
    let file = wide(&display_path(exe));
    let params = wide(args);
    let dir = wide(&display_path(exe.parent().unwrap_or(Path::new("."))));
    let mut info: SHELLEXECUTEINFOW = unsafe { zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.lpDirectory = dir.as_ptr();
    info.nShow = SW_HIDE;
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let error = io::Error::last_os_error();
        return Err(if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            CANCEL_MESSAGE.into()
        } else {
            format!("无法以管理员身份启动 TSUI：{error}")
        });
    }
    own_handle(info.hProcess, "无法取得管理员进程句柄")
}
