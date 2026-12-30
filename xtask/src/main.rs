//! Release tooling, intentionally separate from the shipped binaries.
use ring::signature::KeyPair;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
type Files = BTreeMap<String, Vec<u8>>;
const WIN: &str = "x86_64-pc-windows-msvc";
const ARM: &str = "aarch64-unknown-linux-musl";
fn output(tool: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(tool).args(args).output()?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
    }
    Ok(String::from_utf8(out.stdout)?.trim().into())
}
fn notices(target: &str) -> Result<Vec<u8>> {
    let platform = if target == WIN {
        "Windows x64"
    } else {
        "Linux ARM64"
    };
    let mut text = format!("Third-party materials included with the {platform} build.\n");
    let home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|p| p.join(".cargo")))
        .ok_or("CARGO_HOME")?;
    let roots = fs::read_dir(home.join("registry/src"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let deps = output(
        "cargo",
        &[
            "tree", "--locked", "--target", target, "--prefix", "none", "--format", "{p}",
        ],
    )?;
    let mut crates = BTreeSet::new();
    for row in deps.lines().skip(1) {
        let mut words = row.split_whitespace();
        let name = words.next().ok_or("crate")?;
        let version = words.next().ok_or("version")?.trim_start_matches('v');
        crates.insert(format!("{name}-{version}"));
    }
    for label in crates {
        let dir = roots
            .iter()
            .map(|r| r.join(&label))
            .find(|p| p.is_dir())
            .ok_or_else(|| format!("missing {label}"))?;
        let mut licenses = BTreeSet::new();
        for entry in fs::read_dir(dir)? {
            let p = entry?.path();
            if p.is_file()
                && ["license", "copying", "copyright", "notice"]
                    .iter()
                    .any(|s| {
                        p.file_name()
                            .unwrap()
                            .to_string_lossy()
                            .to_lowercase()
                            .starts_with(s)
                    })
            {
                licenses.insert(p);
            }
        }
        if licenses.is_empty() {
            return Err(format!("Missing third-party license for {label}").into());
        }
        for p in licenses {
            text += &format!(
                "\n--- {label} / {} ---\n{}\n",
                p.file_name().unwrap().to_string_lossy(),
                fs::read_to_string(&p)?
            )
        }
    }
    let rust =
        PathBuf::from(output("rustc", &["--print", "sysroot"])?).join("share/doc/rust/licenses");
    for name in ["MIT.txt", "Apache-2.0.txt"] {
        text += "\n--- Rust standard library ---\n";
        text += &fs::read_to_string(rust.join(name))?
    }
    web_notices(&mut text)?;
    Ok(text.into_bytes())
}
fn web_notices(text: &mut String) -> Result<()> {
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let listed = output(
        npm,
        &[
            "--prefix",
            "web",
            "ls",
            "--omit=dev",
            "--all",
            "--parseable",
        ],
    )
    .map_err(|e| format!("npm ls failed while collecting Web panel licenses: {e}"))?;
    let root = fs::canonicalize("web")?;
    let mut dirs = BTreeSet::new();
    for line in listed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let dir = fs::canonicalize(line)?;
        if dir != root {
            dirs.insert(dir);
        }
    }
    if dirs.is_empty() {
        return Err("Missing Web panel dependencies (run npm --prefix web ci)".into());
    }
    for dir in dirs {
        let mut licenses = BTreeSet::new();
        for entry in fs::read_dir(&dir)? {
            let p = entry?.path();
            if p.is_file()
                && ["license", "copying", "copyright", "notice"]
                    .iter()
                    .any(|s| {
                        p.file_name()
                            .unwrap()
                            .to_string_lossy()
                            .to_lowercase()
                            .starts_with(s)
                    })
            {
                licenses.insert(p);
            }
        }
        if licenses.is_empty() {
            continue;
        }
        let rel = dir
            .strip_prefix(&root)?
            .to_string_lossy()
            .replace('\\', "/");
        for p in licenses {
            text.push_str(&format!(
                "\n--- web/{rel} / {} ---\n{}\n",
                p.file_name().unwrap().to_string_lossy(),
                fs::read_to_string(&p)?
            ));
        }
    }
    Ok(())
}
fn digest(p: &Path) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(fs::read(p)?)))
}
fn cached(url: &str, hash: &str, key: &str) -> Result<PathBuf> {
    if let Some(p) = env::var_os(key) {
        return Ok(p.into());
    }
    fs::create_dir_all("build/cache")?;
    let p = Path::new("build/cache").join(url.rsplit('/').next().unwrap());
    if p.is_file() && digest(&p)? == hash {
        return Ok(p);
    }
    let part = p.with_extension("zip.part");
    let status = Command::new("curl")
        .args([
            "-qfsSL",
            "--retry",
            "2",
            "--max-time",
            "60",
            "-A",
            "tsui-packager",
            url,
            "-o",
        ])
        .arg(&part)
        .status()?;
    if !status.success() || digest(&part)? != hash {
        let _ = fs::remove_file(part);
        return Err(format!("download or checksum failed for {url}").into());
    }
    fs::rename(part, &p)?;
    Ok(p)
}
fn extract(path: PathBuf, names: &[(&str, &str)], flat: bool, files: &mut Files) -> Result {
    let mut archive = ZipArchive::new(File::open(path)?)?;
    for &(key, dest) in names {
        let i = archive
            .file_names()
            .position(|n| {
                let Ok(n) = n else { return false };
                let name = n.replace('\\', "/");
                if flat {
                    name.rsplit('/').next().unwrap().eq_ignore_ascii_case(key)
                } else {
                    name == key
                }
            })
            .ok_or_else(|| format!("missing {key}"))?;
        let mut data = Vec::new();
        archive.by_index(i)?.read_to_end(&mut data)?;
        files.insert(dest.into(), data);
    }
    Ok(())
}
fn pe(data: &[u8], subsystem: Option<u8>) -> Result {
    let offset = u32::from_le_bytes(data.get(60..64).ok_or("invalid PE")?.try_into()?) as usize;
    if !data.starts_with(b"MZ")
        || data.get(offset..offset + 6) != Some(b"PE\0\0\x64\x86")
        || subsystem.is_some_and(|n| data.get(offset + 92..offset + 94) != Some(&[n, 0]))
    {
        return Err("wrong Windows x64 executable or subsystem".into());
    }
    Ok(())
}
fn windows(files: &mut Files) -> Result {
    for (bin, name, sub) in [
        ("tsui-desktop", "tsubasa-tui.exe", 2),
        ("tsubasa-tui", "tsubasa-cli.exe", 3),
    ] {
        let data = fs::read(format!("target/{WIN}/release/{bin}.exe"))?;
        pe(&data, Some(sub))?;
        files.insert(name.into(), data);
    }
    let python = if cfg!(windows) { "python" } else { "python3" };
    let release = output(python, &["-B", "scripts/yamabiko_release.py"])?;
    let (version, expected) = release.split_once(' ').ok_or("invalid Yamabiko release")?;
    let number = version.strip_prefix('v').ok_or("invalid Yamabiko tag")?;
    let path = cached(
        &format!(
            "https://github.com/AFK-in-RL/yamabiko/releases/download/{version}/yamabiko-{number}-windows-amd64.zip"
        ),
        expected,
        "YAMABIKO_ZIP",
    )?;
    if digest(&path)? != expected {
        return Err(format!("Yamabiko {version} SHA256 mismatch").into());
    }
    println!("Packaging Yamabiko {version} (SHA256 {expected})");
    extract(
        path,
        &[
            ("yamabiko.exe", "yamabiko.exe"),
            ("yamabiko.example.toml", "yamabiko.example.toml"),
            ("LICENSE", "licenses/yamabiko-LICENSE.txt"),
            ("NOTICE", "licenses/yamabiko-NOTICE.txt"),
            (
                "THIRD-PARTY-LICENSES.txt",
                "licenses/yamabiko-THIRD-PARTY-LICENSES.txt",
            ),
        ],
        true,
        files,
    )?;
    files.insert(
        "yamabiko.version".into(),
        format!("{version}\n").into_bytes(),
    );
    if let Some(path) = env::var_os("WINTUN_DLL") {
        files.insert("wintun.dll".into(), fs::read(path)?);
    } else {
        let path = cached(
            "https://www.wintun.net/builds/wintun-0.14.1.zip",
            "07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51",
            "WINTUN_ZIP",
        )?;
        extract(
            path,
            &[
                ("wintun/bin/amd64/wintun.dll", "wintun.dll"),
                ("wintun/LICENSE.txt", "licenses/wintun-LICENSE.txt"),
                ("wintun/README.md", "licenses/wintun-README.md"),
            ],
            false,
            files,
        )?;
    }
    pe(&files["yamabiko.exe"], None)?;
    pe(&files["wintun.dll"], None)?;
    if let Some(path) = env::var_os("TSULAB_ZIP") {
        bundle_tsu_lab(path.into(), files)?;
    }
    Ok(())
}
fn bundle_tsu_lab(path: PathBuf, files: &mut Files) -> Result {
    const SHA256: &str = "47af19396daa5d58e66744d0cc55d0a840d0f5396732299ad5c1fcab6ce604af";
    if digest(&path)? != SHA256 {
        return Err("TsuLab 0.1.4 ZIP SHA256 mismatch".into());
    }
    extract(
        path,
        &[
            ("tsu-lab.exe", "tsu-lab.exe"),
            ("LICENSE", "licenses/tsu-lab-LICENSE.txt"),
            ("NOTICE", "licenses/tsu-lab-NOTICE.txt"),
            (
                "LICENSE-meow-proxy",
                "licenses/tsu-lab-meow-proxy-LICENSE.txt",
            ),
        ],
        true,
        files,
    )?;
    files.insert("TsuLab.md".into(), fs::read("docs/tsu-lab-pilot.md")?);
    pe(&files["tsu-lab.exe"], Some(3))?;
    println!("Packaging TsuLab 0.1.4 (SHA256 {SHA256})");
    Ok(())
}

fn web(dir: &Path, files: &mut Files) -> Result {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            web(&p, files)?
        } else {
            files.insert(
                format!(
                    "web/{}",
                    p.strip_prefix("web/dist")?
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
                fs::read(p)?,
            );
        }
    }
    Ok(())
}
fn archive(target: &str) -> Result {
    let cfg = fs::read_to_string("Cargo.toml")?.parse::<toml_edit::DocumentMut>()?;
    let version = cfg["package"]["version"]
        .as_str()
        .ok_or("missing version")?;
    let win = target == WIN;
    let base = format!(
        "tsui-v{version}-{}",
        if win { "windows-x64" } else { "linux-arm64" }
    );
    fs::create_dir_all("dist")?;
    let mut files = Files::new();
    web(Path::new("web/dist"), &mut files)?;
    if !files.contains_key("web/index.html") {
        return Err("missing Web panel".into());
    }
    files.insert("THIRD_PARTY_NOTICES.txt".into(), notices(target)?);
    for f in ["SECURITY.md", "CHANGELOG.md"] {
        files.insert(f.into(), fs::read(f)?);
    }
    files.insert(
        "README.md".into(),
        fs::read(if win {
            "deploy/README.windows.md"
        } else {
            "deploy/README.md"
        })?,
    );
    let license = "licenses/v2fly-domain-list-community.txt";
    files.insert(license.into(), fs::read(format!("deploy/{license}"))?);
    let (path, manifest, extra_manifest) = if win {
        windows(&mut files)?;
        let path = format!("dist/{base}.zip");
        let mut zip = ZipWriter::new(File::create(&path)?);
        for (name, data) in files {
            zip.start_file(
                format!("{base}/{name}"),
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )?;
            zip.write_all(&data)?;
        }
        zip.finish()?;
        (path, format!("dist/{base}.zip.sha256"), None)
    } else {
        for name in ["tsu-linux-arm64", "tsu-dns"] {
            let data = fs::read(format!("build/{name}"))?;
            if !data.starts_with(b"\x7fELF") || data.get(18..20) != Some(b"\xb7\x00") {
                return Err("not ARM64 ELF".into());
            }
            files.insert(name.into(), data);
        }
        for f in [
            "install.sh",
            "tsu",
            "gateway",
            "tsu-gateway.service",
            "tsu-web.service",
            "tsu-web.socket",
            "tsu-web-proxy.service",
        ] {
            files.insert(f.into(), fs::read(format!("deploy/{f}"))?);
        }
        files.insert(
            "network.toml.example".into(),
            fs::read("configs/network.toml.example")?,
        );
        let path = format!("dist/{base}.tar.gz");
        let gz = flate2::GzBuilder::new()
            .mtime(0)
            .write(File::create(&path)?, flate2::Compression::default());
        let mut tar = tar::Builder::new(gz);
        for (name, data) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(
                if matches!(
                    name.as_str(),
                    "tsu-linux-arm64" | "tsu-dns" | "gateway" | "tsu" | "install.sh"
                ) {
                    0o755
                } else {
                    0o644
                },
            );
            h.set_mtime(0);
            h.set_cksum();
            tar.append_data(&mut h, format!("{base}/{name}"), &data[..])?;
        }
        tar.into_inner()?.finish()?;
        (
            path,
            "dist/SHA256SUMS".into(),
            Some(format!("dist/{base}.tar.gz.sha256")),
        )
    };
    let sum = digest(Path::new(&path))?;
    let line = format!(
        "{sum}  {}\n",
        Path::new(&path).file_name().unwrap().to_string_lossy()
    );
    fs::write(manifest, &line)?;
    if let Some(extra) = extra_manifest {
        fs::write(extra, &line)?;
    }
    println!("{path} {sum}");
    Ok(())
}
fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}
fn decode_hex(text: &str) -> Result<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return Err("odd-length hex".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "invalid hex".into()))
        .collect()
}
fn unpacked_zip(path: &Path) -> Result<u64> {
    let mut archive = ZipArchive::new(File::open(path)?)?;
    let mut total = 0u64;
    for i in 0..archive.len() {
        let file = archive.by_index(i)?;
        if !file.is_dir() {
            total += file.size();
        }
    }
    Ok(total)
}
fn unpacked_tar(path: &Path) -> Result<u64> {
    let gz = flate2::read::GzDecoder::new(File::open(path)?);
    let mut archive = tar::Archive::new(gz);
    let mut total = 0u64;
    for entry in archive.entries()? {
        let entry = entry?;
        if entry.header().entry_type().is_file() {
            total += entry.size();
        }
    }
    Ok(total)
}
/// 汇总两平台安装包为签名更新清单（update.json + update.json.sig）。
fn manifest() -> Result {
    let cfg = fs::read_to_string("Cargo.toml")?.parse::<toml_edit::DocumentMut>()?;
    let version = cfg["package"]["version"]
        .as_str()
        .ok_or("missing version")?;
    let tag = format!("v{version}");
    if env::var("GITHUB_REF_TYPE").as_deref() == Ok("tag") && env::var("GITHUB_REF_NAME")? != tag {
        return Err(format!("release tag must match Cargo.toml: {tag}").into());
    }
    let min_version = env::var("TSUI_UPDATE_MIN_VERSION")
        .ok()
        .map(|s| s.trim().trim_start_matches('v').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "0.0.0".into());
    let layout = env::var("TSUI_UPDATE_LAYOUT")
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1);
    let via = env::var("TSUI_UPDATE_VIA")
        .ok()
        .map(|s| s.trim().trim_start_matches('v').to_string())
        .filter(|s| !s.is_empty());
    let win_name = format!("tsui-v{version}-windows-x64.zip");
    let arm_name = format!("tsui-v{version}-linux-arm64.tar.gz");
    let win_path = Path::new("dist").join(&win_name);
    let arm_path = Path::new("dist").join(&arm_name);
    for path in [&win_path, &arm_path] {
        if !path.is_file() {
            return Err(format!("missing {}", path.display()).into());
        }
    }
    let win_sum = digest(&win_path)?;
    let arm_sum = digest(&arm_path)?;
    let win_size = fs::metadata(&win_path)?.len();
    let arm_size = fs::metadata(&arm_path)?.len();
    let win_unpacked = unpacked_zip(&win_path)?;
    let arm_unpacked = unpacked_tar(&arm_path)?;
    let via_line = via
        .as_ref()
        .map(|v| format!("  \"via\": \"{v}\",\n"))
        .unwrap_or_default();
    let body = format!(
        "{{\n  \"version\": \"{version}\",\n  \"tag\": \"{tag}\",\n  \"min_version\": \"{min_version}\",\n  \"layout\": {layout},\n{via_line}  \"platforms\": {{\n    \"windows-x64\": {{\n      \"asset\": \"{win_name}\",\n      \"size\": {win_size},\n      \"sha256\": \"{win_sum}\",\n      \"unpacked_bytes\": {win_unpacked},\n      \"min_version\": \"{min_version}\",\n      \"layout\": {layout},\n      \"restart\": [\"web\", \"tray\"]\n    }},\n    \"linux-arm64\": {{\n      \"asset\": \"{arm_name}\",\n      \"size\": {arm_size},\n      \"sha256\": \"{arm_sum}\",\n      \"unpacked_bytes\": {arm_unpacked},\n      \"min_version\": \"{min_version}\",\n      \"layout\": {layout},\n      \"restart\": [\"web\"]\n    }}\n  }}\n}}\n"
    );
    let key_text = env::var("TSUI_UPDATE_SIGNING_KEY")
        .map_err(|_| "TSUI_UPDATE_SIGNING_KEY is required to sign update.json")?;
    let seed = decode_hex(key_text.trim().trim_start_matches("0x"))?;
    let seed = seed
        .get(..32)
        .ok_or("TSUI_UPDATE_SIGNING_KEY must be a 32-byte hex seed")?;
    let pair = ring::signature::Ed25519KeyPair::from_seed_unchecked(seed)
        .map_err(|_| "invalid TSUI_UPDATE_SIGNING_KEY")?;
    let signature = pair.sign(body.as_bytes());
    fs::write("dist/update.json", body.as_bytes())?;
    fs::write(
        "dist/update.json.sig",
        format!("{}\n", hex_encode(signature.as_ref())),
    )?;
    println!(
        "dist/update.json {} public_key {}",
        hex_encode(&Sha256::digest(body.as_bytes())),
        hex_encode(pair.public_key().as_ref())
    );
    Ok(())
}
fn notes() -> Result {
    let cfg = fs::read_to_string("Cargo.toml")?.parse::<toml_edit::DocumentMut>()?;
    let version = cfg["package"]["version"]
        .as_str()
        .ok_or("missing version")?;
    let changelog = fs::read_to_string("CHANGELOG.md")?;
    let marker = format!("## [{version}]");
    let start = changelog
        .find(&marker)
        .ok_or_else(|| format!("missing CHANGELOG section for {version}"))?;
    let body_start = changelog[start..]
        .find('\n')
        .map(|offset| start + offset + 1)
        .ok_or("invalid CHANGELOG section")?;
    let rest = &changelog[body_start..];
    let end = rest.find("\n## ").unwrap_or(rest.len());
    let body = rest[..end].trim();
    if body.is_empty() {
        return Err(format!("empty CHANGELOG section for {version}").into());
    }
    let base = format!("tsui-v{version}-windows-x64");
    let mut zip = ZipArchive::new(File::open(format!("dist/{base}.zip"))?)?;
    let mut kernel = String::new();
    zip.by_name(&format!("{base}/yamabiko.version"))?
        .read_to_string(&mut kernel)?;
    let kernel = kernel.trim();
    if kernel.is_empty() {
        return Err("missing bundled Yamabiko version".into());
    }
    println!("{body}\n\nWindows x64 内置 Yamabiko {kernel}。");
    Ok(())
}

fn main() -> Result {
    env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())?;
    match env::args().nth(1).as_deref() {
        Some("linux") => archive(ARM),
        Some("windows") => archive(WIN),
        Some("manifest") => manifest(),
        Some("notes") => notes(),
        _ => Err("expected linux, windows, manifest or notes".into()),
    }
}
