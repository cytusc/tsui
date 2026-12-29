//! Yamabiko's full HTTP control endpoint on Windows. TCP remains for observations.
use super::{SHARED, child_exited, lab_process};
use std::{
    io::{Read, Write},
    net::TcpStream,
    os::windows::io::{AsRawSocket, FromRawSocket},
    path::Path,
    process::Child,
    time::Duration,
};
use windows_sys::Win32::Networking::WinSock::*;

fn connect_child(path: &Path, child: &Child) -> Result<TcpStream, String> {
    let _ = std::net::TcpStream::connect_timeout(
        &"127.0.0.1:0".parse().unwrap(),
        Duration::from_millis(1),
    );
    let path = path.to_str().ok_or("管理套接字路径无效")?.as_bytes();
    let mut addr = SOCKADDR_UN {
        sun_family: AF_UNIX,
        ..Default::default()
    };
    if path.len() >= addr.sun_path.len() {
        return Err("管理套接字路径过长".into());
    }
    for (dst, &b) in addr.sun_path.iter_mut().zip(path) {
        *dst = b as _;
    }
    // The TCP ownership probe initializes Winsock before this call. The stream
    // owns the socket on all return paths. Never send a request before peer verification.
    let stream = unsafe {
        let raw = socket(AF_UNIX as i32, SOCK_STREAM, 0);
        if raw == INVALID_SOCKET {
            return Err("无法创建本地管理套接字".into());
        }
        let stream = TcpStream::from_raw_socket(raw as _);
        if connect(
            raw,
            (&raw const addr).cast(),
            size_of::<SOCKADDR_UN>() as i32,
        ) != 0
        {
            return Err("本地管理套接字尚未就绪".into());
        }
        let mut pid = 0u32;
        let mut size = 0;
        if WSAIoctl(
            stream.as_raw_socket() as _,
            SIO_AF_UNIX_GETPEERPID,
            std::ptr::null(),
            0,
            (&raw mut pid).cast(),
            4,
            &mut size,
            std::ptr::null_mut(),
            None,
        ) != 0
            // Winsock can report zero bytes even when it wrote the correct PID.
            || !matches!(size, 0 | 4)
            || pid == 0
            || pid != child.id()
            || child_exited(child, 0)
        {
            return Err("本地管理套接字不属于受管内核".into());
        }
        stream
    };
    Ok(stream)
}

pub(super) fn send(
    config: &Path,
    child: &Child,
    method: &str,
    route: &str,
    body: &[u8],
    timeout: Option<u64>,
) -> Result<ureq::Response, String> {
    let mut stream = connect_child(&config.with_extension("sock"), child)?;
    let exchange = || -> std::io::Result<String> {
        let timeout = Some(Duration::from_secs(timeout.unwrap_or(30)));
        stream.set_read_timeout(timeout)?;
        stream.set_write_timeout(timeout)?;
        write!(
            stream,
            "{method} {route} HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )?;
        stream.write_all(body)?;
        let mut raw = String::new();
        stream.take(5 << 20).read_to_string(&mut raw)?;
        Ok(raw)
    };
    exchange()
        .map_err(|_| "本地管理请求失败")?
        .parse()
        .map_err(|_| "本地管理响应无效".into())
}

pub(super) fn request_child(
    agent: &ureq::Agent,
    base: &str,
    (config, child): (&Path, &Child),
    method: &str,
    route: &str,
    body: &[u8],
    timeout: Option<u64>,
) -> Result<ureq::Response, Box<ureq::Error>> {
    let denied = || ureq::Error::from(std::io::Error::other("控制端口不属于受管内核"));
    let address = base
        .strip_prefix("http://")
        .and_then(|a| a.parse().ok())
        .ok_or_else(denied)?;
    if child_exited(child, 0) || !lab_process::owns_listener(child, address) {
        return Err(denied().into());
    }
    if config.with_extension("sock").exists() {
        let response = send(config, child, method, route, body, timeout)
            .map_err(|error| ureq::Error::from(std::io::Error::other(error)))?;
        if response.status() >= 400 {
            return Err(Box::new(ureq::Error::Status(response.status(), response)));
        }
        return Ok(response);
    }
    let request = agent
        .request(method, &format!("{base}{route}"))
        .timeout(Duration::from_secs(timeout.unwrap_or(30)));
    if method == "GET" {
        request.call()
    } else {
        request.send_bytes(body)
    }
    .map_err(Box::new)
}

pub(crate) fn request(
    agent: &ureq::Agent,
    base: &str,
    method: &str,
    route: &str,
    body: &[u8],
    timeout: Option<u64>,
) -> Option<Result<ureq::Response, Box<ureq::Error>>> {
    let shared = SHARED.get().filter(|s| s.base == base)?;
    let config = shared.config.as_deref()?;
    let slot = shared.kernel.lock().expect("kernel process");
    let child = slot.as_ref().filter(|child| !child_exited(child, 0))?;
    Some(request_child(
        agent,
        base,
        (config, child),
        method,
        route,
        body,
        timeout,
    ))
}
