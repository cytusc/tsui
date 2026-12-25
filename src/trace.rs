use crate::{
    api::Readout::*,
    app::{App, text},
};
use serde_json::Value;
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddrV4},
};

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub fn cidr_bits(cidr: &str, ip: Ipv4Addr) -> Option<u32> {
    let (net, bits) = cidr.split_once('/')?;
    let bits = bits.parse::<u32>().ok()?;
    (bits <= 32 && (net.parse::<Ipv4Addr>().ok()?.to_bits() ^ ip.to_bits()).leading_zeros() >= bits)
        .then_some(bits)
}

pub(crate) struct CidrRule {
    network: u32,
    mask: u32,
    bits: u32,
    rule: String,
}

#[derive(Default)]
pub(crate) struct RuleIndex {
    lookup: HashMap<String, usize>,
    cidrs: Vec<CidrRule>,
}

impl RuleIndex {
    pub(crate) fn build(cfg: &Value) -> Self {
        let rules = list(&cfg["route_rules"]);
        let offset = 2 + list(&cfg["direct"]).len();
        let mut lookup = HashMap::with_capacity(rules.len());
        let mut cidrs = Vec::new();
        for (i, value) in rules.iter().enumerate() {
            let Some(rule) = value.as_str() else {
                continue;
            };
            lookup.entry(rule.to_owned()).or_insert(offset + i);
            let mut parts = rule.split(',').map(str::trim);
            let Some(kind) = parts.next() else {
                continue;
            };
            if !matches!(kind, "cidr" | "ip-cidr" | "ip") {
                continue;
            }
            let Some((network, bits)) = parts.next().and_then(|cidr| cidr.split_once('/')) else {
                continue;
            };
            let Ok(bits) = bits.parse::<u32>() else {
                continue;
            };
            if bits > 32 {
                continue;
            }
            let Ok(network) = network.parse::<Ipv4Addr>() else {
                continue;
            };
            let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
            cidrs.push(CidrRule {
                network: u32::from(network),
                mask,
                bits,
                rule: rule.to_owned(),
            });
        }
        Self { lookup, cidrs }
    }

    fn lookup(&self, rule: &str) -> Option<usize> {
        self.lookup.get(rule).copied()
    }

    fn match_cidr(&self, ip: Ipv4Addr) -> Option<&str> {
        let ip = u32::from(ip);
        let mut best: Option<(u32, &str)> = None;
        for entry in &self.cidrs {
            if (ip ^ entry.network) & entry.mask == 0
                && best.is_none_or(|(bits, _)| entry.bits >= bits)
            {
                best = Some((entry.bits, entry.rule.as_str()));
            }
        }
        best.map(|(_, rule)| rule)
    }
}

pub(crate) fn recent_index(names: &Value) -> HashMap<u32, Vec<String>> {
    let mut index: HashMap<u32, Vec<String>> = HashMap::new();
    for row in list(&names["recent"]) {
        let Some(by) = row["by"].as_str() else {
            continue;
        };
        for addr in list(&row["addrs"]) {
            if let Some(ip) = addr.as_str().and_then(|s| s.parse::<Ipv4Addr>().ok()) {
                index.entry(u32::from(ip)).or_default().push(by.to_owned());
            }
        }
    }
    for items in index.values_mut() {
        items.sort_unstable();
        items.dedup();
    }
    index
}

impl App {
    pub fn traced(&self) -> Vec<(String, Option<usize>)> {
        let filter = self.filter.to_lowercase();
        let index = &self.rule_index;
        let lookup = |rule: &str| index.lookup(rule);
        let names_ok = !self.errors.contains_key(&Names);
        let recent = if names_ok {
            list(&self.get(Names)["recent"])
        } else {
            &[][..]
        };
        let mut out = Vec::new();
        if self.dns_view {
            for row in recent {
                let rule = row["by"].as_str().unwrap_or_default();
                let line = format!(
                    "{}  {}  {}  {}",
                    text(&row["type"]),
                    text(&row["name"]),
                    text(&row["verdict"]),
                    rule
                );
                push_filtered(&mut out, line, lookup(rule), &filter);
            }
        } else {
            for n in list(self.get(Connections)) {
                let remote = text(&n["remote"]);
                let mut info = String::new();
                let mut target = None;
                if let Ok(addr) = remote.parse::<SocketAddrV4>() {
                    let matches: &[String] = if names_ok {
                        self.recent_index
                            .get(&u32::from(*addr.ip()))
                            .map(Vec::as_slice)
                            .unwrap_or_default()
                    } else {
                        &[]
                    };
                    let cidr = index.match_cidr(*addr.ip());
                    match (matches, cidr) {
                        ([], Some(r)) => {
                            info = format!("CIDR 匹配 {r}");
                            target = lookup(r);
                        }
                        ([r], None) => {
                            info = format!("DNS 关联 {r}");
                            target = lookup(r);
                        }
                        ([], None) => {}
                        _ => {
                            let mut candidate = matches.join(" / ");
                            if let Some(r) = cidr {
                                if !candidate.is_empty() {
                                    candidate.push_str(" / ");
                                }
                                candidate.push_str(r);
                            }
                            info = format!("候选 {candidate}");
                        }
                    }
                }
                let line = format!(
                    "{}  {remote}  {info}  {}  PID {}  {}",
                    text(&n["proto"]),
                    text(&n["app"]),
                    text(&n["pid"]),
                    text(&n["local"])
                );
                push_filtered(&mut out, line, target, &filter);
            }
        }
        out
    }
}

fn push_filtered(
    out: &mut Vec<(String, Option<usize>)>,
    line: String,
    target: Option<usize>,
    filter: &str,
) {
    if filter.is_empty() || line.to_lowercase().contains(filter) {
        out.push((line, target));
    }
}
