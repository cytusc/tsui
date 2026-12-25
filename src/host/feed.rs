use super::*;
use std::{io::Read, process::Stdio};
use tiny_http::{Method, Response, Server};
const MAX: u64 = 4 * 1024 * 1024;
fn fetch(source: &str) -> Result<String> {
    let url = url::Url::parse(source)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("invalid feed scheme".into());
    }
    // Keep the private subscription URL off the process command line.
    let mut child = Command::new("curl")
        .args([
            "-qfsL",
            "--max-time",
            "6",
            "--proto",
            "=http,https",
            "-A",
            "Mozilla/5.0",
            "-H",
            "Cache-Control: no-cache",
            "--config",
            "-",
        ])
        .stdout(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = writeln!(child.stdin.take().unwrap(), "url = {}", json!(url.as_str()));
    let mut buf = Vec::new();
    let result = child
        .stdout
        .take()
        .unwrap()
        .take(MAX + 1)
        .read_to_end(&mut buf);
    let status = child.wait()?;
    sent?;
    result?;
    if !status.success() || buf.len() as u64 > MAX {
        return Err("source unavailable".into());
    }
    let data: Value = serde_json::from_slice(&buf)?;
    let content = data.get("data").unwrap_or(&data)["content"]
        .as_str()
        .ok_or("no feed content")?;
    let mut payload = String::new();
    for line in content
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("tsubasa://"))
    {
        if url::Url::parse(line)?.host_str().is_none() {
            return Err("invalid node".into());
        }
        payload.push_str(line);
        payload.push('\n');
    }
    if payload.is_empty() {
        return Err("empty feed".into());
    }
    Ok(payload)
}
pub(super) fn run() -> Result {
    let source = fs::read_to_string("/etc/tsu/substore-source")?;
    let server = Server::http("127.0.0.1:19350").map_err(|e| e.to_string())?;
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for req in server.incoming_requests() {
                    if req.url() != "/tsu" || req.method() != &Method::Get {
                        let _ = req.respond(Response::empty(404));
                        continue;
                    }
                    match fetch(source.trim()).or_else(|_| fetch(source.trim())) {
                        Ok(body) => {
                            let _ = req.respond(Response::from_string(body).with_header(
                                tiny_http::Header::from_bytes("Cache-Control", "no-store").unwrap(),
                            ));
                        }
                        Err(_) => {
                            let _ = req.respond(Response::empty(502));
                        }
                    }
                }
            });
        }
    });
    Ok(())
}
