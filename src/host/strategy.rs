use super::*;
const POLICY: &str = "/etc/tsu/strategies.json";
const STATE: &str = "/run/tsu/selection.json";
pub(super) fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .build()
}

pub(super) fn api(agent: &ureq::Agent, path: &str, post: bool, seconds: u64) -> Result<Value> {
    let r = agent
        .request(
            if post { "POST" } else { "GET" },
            &format!("http://127.0.0.1:19349/{path}"),
        )
        .timeout(std::time::Duration::from_secs(seconds))
        .call()?;
    if r.status() != 200 {
        return Err("live change unavailable".into());
    }
    Ok(serde_json::from_reader(r.into_reader())?)
}
fn status(agent: &ureq::Agent) -> Result<Value> {
    api(agent, "status", false, 10)
}
fn lane<'a>(s: &'a Value, t: &str) -> Option<&'a Value> {
    s["lanes"].as_array()?.iter().find(|l| l["name"] == t)
}
fn exit<'a>(s: &'a Value, t: &str) -> Option<&'a str> {
    if t.is_empty() {
        s["active"].as_str()
    } else {
        lane(s, t)?["exit"].as_str()
    }
}
fn switch(agent: &ureq::Agent, t: &str, name: &str) -> Result {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("exit", name)
        .append_pair("lane", t)
        .finish();
    if exit(&api(agent, &format!("switch?{query}"), true, 25)?, t) != Some(name) {
        return Err("exit did not change".into());
    }
    Ok(())
}
fn choose<'a>(
    policy: &Value,
    old: &str,
    scores: &[(&'a str, f64)],
    failed: bool,
    h: &mut Value,
    now: f64,
) -> Option<&'a str> {
    if h["current"] != old {
        *h = json!({"current":old})
    }
    let bad = if failed {
        h["bad"].as_u64().unwrap_or(0) + 1
    } else {
        0
    };
    h["bad"] = json!(bad);
    let usable = scores.iter().copied().filter(|(n, _)| {
        h["avoid"][*n].as_f64().unwrap_or_default() <= now && !(failed && *n == old)
    });
    let best = usable.clone().min_by(|a, b| a.1.total_cmp(&b.1));
    let mut pick = None;
    if failed && bad >= 2 {
        pick = best
    } else if !failed && now >= h["hold"].as_f64().unwrap_or_default() {
        if policy["mode"] == "failover" {
            pick = usable
                .into_iter()
                .find(|(n, _)| *n != old && policy["primary"] == *n)
        } else if let Some((_, current)) = scores.iter().find(|(n, _)| *n == old) {
            pick = best.filter(|(_, ms)| current - ms >= 30f64.max(current * 0.2))
        }
    }
    let name = pick.map(|p| p.0);
    let repeat = h["candidate"].as_str() == name;
    h["candidate"] = json!(name);
    name.filter(|_| failed || repeat)
}
fn tick(p: &Value, healthy: bool, state_file: &str) -> Result {
    let policies = p.as_object().ok_or("invalid policy")?;
    if policies.is_empty() || !enabled()? {
        return Ok(());
    }
    let mut state = read(state_file)?;
    let now: f64 = fs::read_to_string("/proc/uptime")?
        .split_whitespace()
        .next()
        .ok_or("uptime")?
        .parse()?;
    if state["healthy"] == healthy && now < state["next"].as_f64().unwrap_or_default() {
        return Ok(());
    }
    state["healthy"] = json!(healthy);
    state["next"] = json!(now + if healthy { 60. } else { 8. });
    save(state_file, &state.to_string())?;
    let agent = http_agent();
    let s = status(&agent)?;
    let nodes = api(&agent, "nodes", false, 10)?;
    let scores = nodes
        .as_array()
        .ok_or("nodes")?
        .iter()
        .filter_map(|n| Some((n["name"].as_str()?, n["rtt_ms"].as_f64()?, n["ok"] == true)))
        .filter(|(_, ms, ok)| *ok && *ms > 0.)
        .map(|(n, ms, _)| (n, ms))
        .collect::<Vec<_>>();
    for (target, policy) in policies {
        let Some(old) = exit(&s, target) else {
            continue;
        };
        if !target.is_empty() && !healthy {
            continue;
        }
        let failed = if target.is_empty() {
            !healthy
        } else {
            lane(&s, target).is_some_and(|l| l["closed"] == true && l["starting"] != true)
        };
        let h = &mut state["history"][target];
        let Some(name) = choose(policy, old, &scores, failed, h, now) else {
            continue;
        };
        if exit(&status(&agent)?, target) != Some(old) {
            continue;
        }
        let mut ok = switch(&agent, target, name).is_ok();
        if ok && target.is_empty() && !super::pilot::probe().unwrap_or(false) {
            ok = false;
            let _ = switch(&agent, target, old);
        }
        let label = if target.is_empty() { "default" } else { target };
        if ok {
            h["current"] = json!(name);
            h["bad"] = json!(0);
            h["candidate"] = Value::Null;
            h["hold"] = json!(now + 300.);
            println!(
                "EXIT {label} {} switched",
                policy["mode"].as_str().unwrap_or_default()
            )
        } else {
            h["avoid"][name] = json!(now + 300.);
            println!("EXIT {label} switch failed")
        }
    }
    save(state_file, &state.to_string())
}
pub(super) fn enabled() -> Result<bool> {
    Ok(config(CORE)?
        .get("gateway")
        .and_then(|g| g.get("enabled"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false))
}
pub(super) fn run(args: &[&str]) -> Result {
    let lock = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/run/tsu/strategy.lock")?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) if args.first() == Some(&"tick") => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    let (policy_file, state_file, args) = match args {
        ["lab", rest @ ..] if Path::new("/etc/tsu/isolated-lab").exists() => {
            ("/run/tsu/lab.json", "/run/tsu/lab-state.json", rest)
        }
        _ => (POLICY, STATE, args),
    };
    let mut policies = read(policy_file)?;
    match args {
        ["tick", health] => return tick(&policies, *health == "ok", state_file),
        ["show"] => {}
        ["set", t, mode] => {
            match *mode {
                "manual" => {
                    policies.as_object_mut().ok_or("invalid policy")?.remove(*t);
                }
                "auto" | "failover" => {
                    let agent = http_agent();
                    policies[*t] = json!({"mode":mode,"primary":exit(&status(&agent)?,t).ok_or("unknown lane")?})
                }
                _ => return Err("bad mode".into()),
            }
            if policies == json!({}) {
                remove(policy_file)?
            } else {
                save(policy_file, &policies.to_string())?
            }
            remove(state_file)?;
        }
        _ => return Err("invalid strategy command".into()),
    }
    println!("{policies}");
    Ok(())
}

#[test]
fn hysteresis_and_failback() {
    let mut p = json!({"mode":"auto","primary":"A"});
    let mut h = json!({});
    let scores = [("A", 200.), ("B", 60.)];
    assert_eq!(choose(&p, "A", &scores, false, &mut h, 60.), None);
    assert_eq!(choose(&p, "A", &scores, false, &mut h, 120.), Some("B"));
    assert_eq!(
        choose(&p, "A", &[("A", 100.), ("B", 88.)], false, &mut h, 180.),
        None
    );
    assert_eq!(choose(&p, "A", &[("B", 100.)], false, &mut h, 240.), None);
    p["mode"] = json!("failover");
    assert_eq!(choose(&p, "A", &scores, true, &mut h, 245.), None);
    assert_eq!(choose(&p, "A", &scores, true, &mut h, 255.), Some("B"));
    assert_eq!(choose(&p, "B", &scores, false, &mut h, 300.), None);
    assert_eq!(choose(&p, "B", &scores, false, &mut h, 360.), Some("A"));
    h["hold"] = json!(700);
    assert_eq!(choose(&p, "B", &scores, false, &mut h, 400.), None);
    assert_eq!(choose(&p, "B", &[], true, &mut h, 405.), None);
}
