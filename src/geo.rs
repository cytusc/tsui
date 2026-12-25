use prost::{Message, bytes::Bytes};
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

struct CachedGeo {
    stamp: (u64, Option<SystemTime>),
    rules: Arc<[String]>,
    skipped: usize,
}

const MAX_CACHE_ENTRIES: usize = 16;

type GeoCacheKey = (String, String, String);
static CACHE: OnceLock<Mutex<HashMap<GeoCacheKey, CachedGeo>>> = OnceLock::new();

// Both V2Fly lists contain length-delimited lists. Decode just the requested
// entry's records, so an IPv4 import doesn't allocate every CIDR worldwide.
#[derive(Clone, Message)]
struct Lists {
    #[prost(bytes = "bytes", repeated, tag = "1")]
    entries: Vec<Bytes>,
}
#[derive(Clone, Message)]
struct Key {
    #[prost(string, tag = "1")]
    code: String,
}
#[derive(Clone, Message)]
struct Entry {
    #[prost(bytes = "bytes", repeated, tag = "2")]
    records: Vec<Bytes>,
    #[prost(bool, tag = "3")]
    reverse: bool,
}
#[derive(Clone, Message)]
struct Site {
    #[prost(uint32, tag = "1")]
    kind: u32,
    #[prost(string, tag = "2")]
    name: String,
}
#[derive(Clone, Message)]
struct Net {
    #[prost(bytes = "vec", tag = "1")]
    ip: Vec<u8>,
    #[prost(uint32, tag = "2")]
    bits: u32,
}

pub fn valid_domain(name: &str) -> bool {
    name.len() <= 253
        && name.contains('.')
        && name.parse::<std::net::IpAddr>().is_err()
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

fn read<T: Message + Default>(b: Bytes) -> Result<T, String> {
    T::decode(b).map_err(|_| "Geo 数据文件损坏或格式不支持".into())
}

fn expand(
    bytes: Bytes,
    site: bool,
    code: &str,
    target: &str,
) -> Result<(Vec<String>, usize), String> {
    let mut out = Vec::new();
    let mut skipped = 0;
    for entry in read::<Lists>(bytes)?.entries {
        if !read::<Key>(entry.clone())?.code.eq_ignore_ascii_case(code) {
            continue;
        }
        let row = read::<Entry>(entry)?;
        if !site && row.reverse {
            return Err("不支持反向 GeoIP 列表".into());
        }
        for item in row.records {
            if site {
                let d = read::<Site>(item)?;
                let name = d.name.trim_end_matches('.').to_ascii_lowercase();
                if matches!(d.kind, 2 | 3) && valid_domain(&name) {
                    let kind = if d.kind == 2 { "suffix" } else { "domain" };
                    out.push(format!("{kind},{name},{target}"));
                } else {
                    skipped += 1;
                }
            } else {
                let n = read::<Net>(item)?;
                if let Ok(ip) = <[u8; 4]>::try_from(n.ip)
                    && (1..=32).contains(&n.bits)
                {
                    let ip =
                        Ipv4Addr::from_bits(u32::from_be_bytes(ip) & (u32::MAX << (32 - n.bits)));
                    out.push(format!("cidr,{ip}/{},{target}", n.bits));
                } else {
                    skipped += 1;
                }
            }
        }
        if out.is_empty() {
            return Err("分类中没有兼容的域名或 IPv4 网段".into());
        }
        return Ok((out, skipped));
    }
    Err(format!("数据文件中未找到分类 {code}"))
}

pub fn load(kind: &str, code: &str, target: &str) -> Result<(Arc<[String]>, usize), String> {
    let file = match kind {
        "geosite" => "GeoSite.dat",
        "geoip" => "GeoIP.dat",
        _ => return Err("格式为 geosite,分类,组名 或 geoip,分类,组名".into()),
    };
    let path = if cfg!(windows) {
        std::env::current_exe()
            .map_err(|_| "无法确定 TSUI 的安装位置")?
            .with_file_name(file)
    } else {
        Path::new("/etc/tsu").join(file)
    };
    let meta = std::fs::metadata(&path).map_err(|_| format!("无法读取 {}", path.display()))?;
    let stamp = (meta.len(), meta.modified().ok());
    let key = (kind.to_owned(), code.to_owned(), target.to_owned());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.get(&key)
            && cached.stamp == stamp
        {
            return Ok((cached.rules.clone(), cached.skipped));
        }
    }
    let bytes = std::fs::read(&path).map_err(|_| format!("无法读取 {}", path.display()))?;
    let (rules, skipped) = expand(bytes.into(), kind == "geosite", code, target)?;
    let rules: Arc<[String]> = rules.into();
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= MAX_CACHE_ENTRIES
        && !guard.contains_key(&key)
        && let Some(old) = guard.keys().next().cloned()
    {
        guard.remove(&old);
    }
    guard.insert(
        key,
        CachedGeo {
            stamp,
            rules: rules.clone(),
            skipped,
        },
    );
    Ok((rules, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(data: Vec<Bytes>) -> Bytes {
        let mut entry = Key {
            code: "EXAMPLE".into(),
        }
        .encode_to_vec();
        entry.extend(
            Entry {
                records: data,
                reverse: false,
            }
            .encode_to_vec(),
        );
        Lists {
            entries: vec![entry.into()],
        }
        .encode_to_vec()
        .into()
    }
    #[test]
    fn geosite_and_geoip() {
        let b = fixture(
            [2, 3, 1]
                .map(|kind| {
                    Site {
                        kind,
                        name: "example.org".into(),
                    }
                    .encode_to_vec()
                    .into()
                })
                .to_vec(),
        );
        let (r, s) = expand(b, true, "example", "work").unwrap();
        assert_eq!(r, ["suffix,example.org,work", "domain,example.org,work"]);
        assert_eq!(s, 1);
        let b = fixture(vec![
            Net {
                ip: vec![192, 0, 2, 0],
                bits: 24,
            }
            .encode_to_vec()
            .into(),
        ]);
        assert_eq!(
            expand(b, false, "example", "work").unwrap().0,
            ["cidr,192.0.2.0/24,work"]
        );
    }
}
