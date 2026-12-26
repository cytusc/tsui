//! Windows 版内置内核的上游更新。
//!
//! 查询 AFK-in-RL/yamabiko 的最新发布，下载 Windows x64 归档并替换同目录的
//! `yamabiko.exe`。仅在 Windows 编译。

use serde_json::Value;
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};

const LATEST_API: &str = "https://api.github.com/repos/AFK-in-RL/yamabiko/releases/latest";
const VERSION_FILE: &str = "yamabiko.version";
const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_EXE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub version: String,
    pub asset_name: String,
    pub asset_url: String,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(120))
        .timeout_write(Duration::from_secs(30))
        .user_agent(concat!("TSUI/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// 读取与本机内核放在一起的已安装版本号。
pub fn installed_version(core: &Path) -> Option<String> {
    let raw = fs::read_to_string(core.with_file_name(VERSION_FILE)).ok()?;
    let version = raw.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

/// 查询上游最新发布。
pub fn latest_release() -> Result<Release, String> {
    let response = agent().get(LATEST_API).call().map_err(|err| match err {
        ureq::Error::Status(403, _) => "上游更新接口请求受限，请稍后再试".to_owned(),
        ureq::Error::Status(code, _) => format!("查询上游版本失败（HTTP {code}）"),
        _ => "无法连接 GitHub 查询上游内核版本".to_owned(),
    })?;
    let mut body = String::new();
    response
        .into_reader()
        .take(2 * 1024 * 1024)
        .read_to_string(&mut body)
        .map_err(|_| "读取上游版本信息失败".to_owned())?;
    let json: Value = serde_json::from_str(&body).map_err(|_| "无法解析上游版本信息")?;
    parse_release(&json)
}

fn parse_release(json: &Value) -> Result<Release, String> {
    let tag = json["tag_name"]
        .as_str()
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .ok_or("上游发布信息缺少版本号")?
        .to_owned();
    let version = tag.trim_start_matches('v').to_owned();
    let assets = json["assets"]
        .as_array()
        .ok_or("上游发布信息缺少下载列表")?;
    let (asset_name, asset_url) = assets
        .iter()
        .filter_map(|asset| {
            Some((
                asset["name"].as_str()?.to_owned(),
                asset["browser_download_url"].as_str()?.to_owned(),
            ))
        })
        .find(|(name, _)| is_windows_asset(name))
        .ok_or("上游发布中没有 Windows x64 归档")?;
    Ok(Release {
        tag,
        version,
        asset_name,
        asset_url,
    })
}

fn is_windows_asset(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".zip") && lower.contains("windows") && lower.contains("amd64")
}

fn parse_version(text: &str) -> Option<Vec<u64>> {
    let cleaned = text
        .trim()
        .trim_start_matches('v')
        .split(['-', '+', ' '])
        .next()?;
    let parts = cleaned
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then_some(parts)
}

/// 上游版本是否比当前版本更新；当前版本未知时允许更新。
pub fn is_newer(latest: &str, current: &str) -> bool {
    if current.contains("-perf.") || latest.contains("-perf.") {
        return crate::kernel::newer(latest, current);
    }
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => {
            for index in 0..latest.len().max(current.len()) {
                let left = latest.get(index).copied().unwrap_or(0);
                let right = current.get(index).copied().unwrap_or(0);
                if left != right {
                    return left > right;
                }
            }
            false
        }
        (Some(_), None) => true,
        _ => !latest.trim().eq_ignore_ascii_case(current.trim()),
    }
}

/// 下载上游归档，只把其中的 `yamabiko.exe` 暂存到目标内核旁边。
pub fn download_staged(release: &Release, core: &Path) -> Result<PathBuf, String> {
    let zip_path = env::temp_dir().join(format!(
        "tsui-yamabiko-{}-{}.zip",
        release.version,
        std::process::id()
    ));
    let result = (|| -> Result<PathBuf, String> {
        let response = agent()
            .get(&release.asset_url)
            .call()
            .map_err(|err| match err {
                ureq::Error::Status(code, _) => format!("下载上游内核失败（HTTP {code}）"),
                _ => "下载上游内核失败".to_owned(),
            })?;
        let mut file =
            fs::File::create(&zip_path).map_err(|err| format!("无法创建临时文件：{err}"))?;
        let copied = io::copy(
            &mut response.into_reader().take(MAX_ARCHIVE_BYTES),
            &mut file,
        )
        .map_err(|err| format!("下载上游内核失败：{err}"))?;
        if copied >= MAX_ARCHIVE_BYTES {
            return Err("上游内核归档超过大小限制".into());
        }
        drop(file);
        extract_exe(&zip_path, core, &release.asset_name)
    })();
    let _ = fs::remove_file(&zip_path);
    result
}

fn extract_exe(zip_path: &Path, core: &Path, asset_name: &str) -> Result<PathBuf, String> {
    let file = fs::File::open(zip_path).map_err(|err| format!("无法打开上游内核归档：{err}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|_| format!("无法解析上游归档 {asset_name}"))?;
    let index = (0..archive.len())
        .find_map(|index| {
            let entry = archive.by_index(index).ok()?;
            let path = entry.name().ok()?;
            let name = path.rsplit(['/', '\\']).next().unwrap_or("");
            name.eq_ignore_ascii_case("yamabiko.exe").then_some(index)
        })
        .ok_or("上游归档中没有 yamabiko.exe")?;
    let name = core
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("yamabiko.exe");
    let staged = core.with_file_name(format!("{name}.new"));
    let entry = archive
        .by_index(index)
        .map_err(|_| "无法读取上游归档中的 yamabiko.exe")?;
    let mut out = fs::File::create(&staged).map_err(|err| format!("无法写入新内核：{err}"))?;
    let copied = io::copy(&mut entry.take(MAX_EXE_BYTES), &mut out)
        .map_err(|err| format!("无法写入新内核：{err}"))?;
    if !(2..MAX_EXE_BYTES).contains(&copied) {
        let _ = fs::remove_file(&staged);
        return Err("上游 yamabiko.exe 大小异常".into());
    }
    drop(out);
    let mut header = [0u8; 2];
    fs::File::open(&staged)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|_| "无法校验新内核".to_owned())?;
    if &header != b"MZ" {
        let _ = fs::remove_file(&staged);
        return Err("上游文件不是有效的 Windows 可执行文件".into());
    }
    Ok(staged)
}

/// 用暂存的新内核替换旧文件，并记录已安装版本。
pub fn install_staged(staged: &Path, core: &Path, version: &str) -> Result<(), String> {
    let file_name = core
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("yamabiko.exe")
        .to_owned();
    let backup = core.with_file_name(format!("{file_name}.old"));
    let _ = fs::remove_file(&backup);
    let had_old = core.exists();
    if had_old {
        fs::rename(core, &backup)
            .map_err(|err| format!("无法替换正在使用的内核文件，请先退出占用它的程序：{err}"))?;
    }
    if let Err(err) = fs::rename(staged, core) {
        if had_old {
            let _ = fs::rename(&backup, core);
        }
        let _ = fs::remove_file(staged);
        return Err(format!("无法安装新内核：{err}"));
    }
    let _ = fs::remove_file(&backup);
    fs::write(core.with_file_name(VERSION_FILE), format!("{version}\n"))
        .map_err(|err| format!("内核已更新，但无法写入版本记录：{err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("tsui-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn stages_and_installs_upstream_exe() {
        let dir = temp_dir("updater-stage");
        let zip_path = dir.join("asset.zip");
        write_zip(
            &zip_path,
            &[
                ("bundle/README.md", b"readme"),
                ("bundle/yamabiko.exe", b"MZnew-kernel"),
            ],
        );
        let core = dir.join("yamabiko.exe");
        fs::write(&core, b"MZold-kernel").unwrap();
        let staged = extract_exe(&zip_path, &core, "asset.zip").unwrap();
        assert_eq!(staged, dir.join("yamabiko.exe.new"));
        assert_eq!(fs::read(&staged).unwrap(), b"MZnew-kernel");
        assert_eq!(fs::read(&core).unwrap(), b"MZold-kernel");

        install_staged(&staged, &core, "v310.31").unwrap();
        assert_eq!(fs::read(&core).unwrap(), b"MZnew-kernel");
        assert!(!staged.exists());
        assert!(!dir.join("yamabiko.exe.old").exists());
        assert_eq!(installed_version(&core).as_deref(), Some("v310.31"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_invalid_upstream_archives() {
        let dir = temp_dir("updater-reject");
        let core = dir.join("yamabiko.exe");
        let zip_path = dir.join("bad.zip");
        write_zip(&zip_path, &[("bundle/yamabiko.exe", b"not-pe")]);
        assert!(extract_exe(&zip_path, &core, "bad.zip").is_err());
        assert!(!dir.join("yamabiko.exe.new").exists());

        write_zip(&zip_path, &[("bundle/README.md", b"readme")]);
        assert!(extract_exe(&zip_path, &core, "bad.zip").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires GitHub API access"]
    fn fetches_latest_release() {
        let release = latest_release().unwrap();
        assert!(version_is_plausible(&release.version));
        assert!(release.asset_name.contains("windows"));
        assert!(release.asset_name.contains("amd64"));
    }

    fn version_is_plausible(version: &str) -> bool {
        version
            .trim_start_matches('v')
            .split('.')
            .all(|part| part.parse::<u64>().is_ok())
    }

    #[test]
    fn compares_upstream_versions() {
        assert!(is_newer("v310.30", "310.29"));
        assert!(!is_newer("v310.30", "v310.30"));
        assert!(!is_newer("310.29", "v310.30"));
        assert!(is_newer("310.30", "未知"));
        assert!(is_newer("310.30.1", "310.30"));
    }

    #[test]
    fn picks_windows_amd64_archive() {
        let release = parse_release(&json!({
            "tag_name": "v310.30",
            "assets": [
                { "name": "yamabiko-310.30-linux-arm64.tar.gz", "browser_download_url": "https://example.invalid/linux" },
                { "name": "yamabiko-310.30-windows-amd64.zip", "browser_download_url": "https://example.invalid/windows" }
            ]
        }))
        .unwrap();
        assert_eq!(release.version, "310.30");
        assert_eq!(release.asset_name, "yamabiko-310.30-windows-amd64.zip");
        assert_eq!(release.asset_url, "https://example.invalid/windows");
    }
}
