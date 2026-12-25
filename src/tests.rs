use super::*;
use api::{Job, Kind, Readout::*};
use app::{App, Mode};
use crossterm::event::KeyCode::*;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;
use std::sync::mpsc::{Receiver, channel};

fn setup() -> (App, Receiver<Job>) {
    let (tx, rx) = channel();
    let mut app = App::new(tx);
    app.linux_gateway = true;
    (app, rx)
}
fn screen(a: &mut App, w: u16, h: u16) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| view::draw(f, a)).unwrap();
    t.backend()
        .buffer()
        .content()
        .iter()
        // Wide glyphs leave a blank continuation cell in TestBackend.
        .map(|c| c.symbol().trim())
        .collect()
}
#[test]
fn standalone_profile_keeps_core_controls_and_uses_platform_instructions() {
    let (tx, rx) = channel();
    let mut a = App::new(tx);
    assert_eq!(a.linux_gateway, cfg!(target_os = "linux"));
    a.linux_gateway = false;
    let saved = json!({
        "dns": ["192.0.2.1"],
        "gateway_enabled": true,
        "china_direct": true,
        "route_rules": ["suffix,example.org,proxy"]
    });
    a.receive((Kind::Fetch(Fields), Ok(saved.clone())));
    assert!(!screen(&mut a, 80, 24).contains("局域网网关"));
    a.key(Char('m'));
    a.key(Char('s'));
    assert!(a.mode == Mode::Main);
    a.key(Char('p'));
    assert!(matches!(rx.try_recv(), Ok(Job::Get(Fields))));
    a.receive((Kind::Fetch(Fields), Ok(saved)));
    a.paste("www.example.org");
    a.key(Enter);
    let view = screen(&mut a, 80, 24);
    assert!(view.contains("suffix,example.org,proxy"));
    assert!(!view.contains("过滤上游"));
    a.key(Esc);

    a.tab = 5;
    a.key(Char('D'));
    assert!(!a.dns_panel);
    assert!(!screen(&mut a, 80, 24).contains("网关配置"));
    assert!(a.rows()[5].starts_with("内核 DNS"));
    a.sel[5] = 5;
    a.key(Enter);
    assert!(a.mode == Mode::Editing(config::Field::Dns));
    a.key(Esc);
    a.receive((Kind::Saved, Ok(json!("内核 DNS"))));
    assert!(a.notice.contains("重启 yamabiko"));
}

#[test]
fn trace_to_rule_and_avoid_ambiguous_ips() {
    let (mut a, _rx) = setup();
    a.tab = 1;
    a.receive((Kind::Fetch(Fields),Ok(json!({"direct":["10.1.0.0/16"],"route_rules":["suffix,example.org,media","cidr,192.0.2.0/24,media"]}))));
    a.receive((
        Kind::Fetch(Connections),
        Ok(json!([{"remote":"192.0.2.10:443"},{"remote":"203.0.113.3:443"}])),
    ));
    a.receive((
        Kind::Fetch(Names),
        Ok(json!({"recent":[{"addrs":["203.0.113.3"],"by":"suffix,example.org,media"}]})),
    ));
    assert_eq!(a.traced()[0].1, Some(4));
    a.filter = "example".into();
    a.key(Enter);
    assert_eq!((a.tab, a.sel[3]), (3, 3));
    a.tab = 1;
    a.receive((Kind::Fetch(Names),Ok(json!({"recent":[{"addrs":["203.0.113.3"],"by":"suffix,example.org,media"},{"addrs":["203.0.113.3"],"by":"suffix,other.org,games"}]}))));
    assert_eq!(a.traced()[0].1, None);
    a.key(Char('D'));
    assert_eq!(a.traced()[0].1, Some(3));
}
#[test]
fn trace_cache_reuses_and_invalidates_on_filter_dns_view_and_rules() {
    let (mut a, _rx) = setup();
    a.receive((
        Kind::Fetch(Fields),
        Ok(json!({
            "direct": ["10.1.0.0/16"],
            "route_rules": ["suffix,example.org,media", "cidr,192.0.2.0/24,media"]
        })),
    ));
    a.receive((
        Kind::Fetch(Connections),
        Ok(json!([
            {"remote": "192.0.2.10:443", "proto": "tcp"},
            {"remote": "203.0.113.3:443", "proto": "tcp"}
        ])),
    ));
    a.receive((
        Kind::Fetch(Names),
        Ok(json!({"recent": [{"addrs": ["203.0.113.3"], "by": "suffix,example.org,media"}]})),
    ));
    a.tab = 1;

    let before = a.trace_builds();
    a.key(Down);
    let built = a.trace_builds();
    assert_eq!(built, before + 1);
    assert_eq!(a.rows().len(), 2);
    // 连续移动光标与重绘不重建缓存
    a.key(Down);
    a.key(Up);
    let _ = screen(&mut a, 80, 24);
    assert_eq!(a.trace_builds(), built);

    // 过滤词变化后缓存失效，结果与 traced() 一致
    a.key(Char('/'));
    a.paste("example");
    a.key(Enter);
    assert_eq!(a.rows().len(), 1);
    assert_eq!(a.trace_builds(), built + 1);
    assert!(a.rows()[0].contains("DNS 关联"));
    a.key(Enter);
    assert_eq!((a.tab, a.sel[3]), (3, 3));

    // DNS 视图切换要刷新缓存
    a.tab = 1;
    a.filter.clear();
    a.rows();
    let after_filter = a.trace_builds();
    a.key(Char('D'));
    let dns_rows = a.rows();
    assert_eq!(a.trace_builds(), after_filter + 1);
    assert!(dns_rows[0].contains("suffix,example.org,media"));
    a.key(Char('D'));
    assert_eq!(a.rows().len(), 2);
    let before_rules = a.trace_builds();
    assert_eq!(before_rules, after_filter + 2);

    // 规则列表更新后，跳转目标随新索引更新
    a.receive((
        Kind::Fetch(Fields),
        Ok(json!({
            "direct": ["10.1.0.0/16"],
            "route_rules": [
                "domain,other.org,media",
                "suffix,example.org,media",
                "cidr,192.0.2.0/24,media"
            ]
        })),
    ));
    a.rows();
    assert_eq!(a.trace_builds(), before_rules + 1);
    a.sel[1] = 1;
    a.key(Enter);
    assert_eq!((a.tab, a.sel[3]), (3, 4));
}

#[test]
fn trace_cache_updates_when_names_fail_and_recover() {
    let (mut a, _rx) = setup();
    a.receive((
        Kind::Fetch(Fields),
        Ok(json!({
            "direct": ["10.1.0.0/16"],
            "route_rules": ["suffix,example.org,media", "cidr,192.0.2.0/24,media"]
        })),
    ));
    let names = json!({"recent": [{"addrs": ["203.0.113.3"], "by": "suffix,example.org,media"}]});
    a.receive((
        Kind::Fetch(Connections),
        Ok(json!([
            {"remote": "192.0.2.10:443", "proto": "tcp"},
            {"remote": "203.0.113.3:443", "proto": "tcp"}
        ])),
    ));
    a.receive((Kind::Fetch(Names), Ok(names.clone())));
    a.tab = 1;
    assert!(a.rows()[1].contains("DNS 关联"));

    a.receive((Kind::Fetch(Names), Err("boom".into())));
    let rows = a.rows();
    assert!(!rows[1].contains("DNS 关联"));
    let builds = a.trace_builds();

    a.receive((Kind::Fetch(Names), Ok(names)));
    let rows = a.rows();
    assert!(rows[1].contains("DNS 关联"));
    assert_eq!(a.trace_builds(), builds + 1);
}

#[test]
fn preview_address_from_the_overview_and_jump_to_its_rule() {
    let (mut a, rx) = setup();
    a.key(Char('p'));
    assert!(matches!(rx.try_recv(), Ok(Job::Get(Fields))));
    a.receive((
        Kind::Fetch(Fields),
        Ok(json!({
            "active": "Default",
            "lanes": {"github": "Saved", "work": "Work"},
            "direct": ["10.0.0.0/8"],
            "route_rules": [
                "domain,api.github.com,work",
                "suffix,github.com,github"
            ]
        })),
    ));
    a.receive((
        Kind::Fetch(Status),
        Ok(json!({"active":"Default","lanes":[{"name":"github","exit":"Live"}]})),
    ));
    a.paste("GitHub.COM.");
    a.key(Enter);
    let rendered = screen(&mut a, 80, 24);
    for text in [
        "suffix,github.com,github",
        "已保存节点Saved",
        "运行中节点Live",
        "过滤上游→隧道解析",
    ] {
        assert!(rendered.contains(text), "missing {text} in {rendered}");
    }
    assert!(screen(&mut a, 32, 8).contains("Enter定位e改↑↓Esc返回"));
    a.key(Enter);
    assert_eq!((a.tab, a.sel[3]), (3, 4));
    assert!(screen(&mut a, 80, 24).contains("›路由规则suffix,github.com,github"));

    a.key(Char('p'));
    assert!(matches!(rx.try_recv(), Ok(Job::Get(Fields))));
    a.receive((Kind::Fetch(Fields), Ok(a.get(Fields).clone())));
    a.paste("api.github.com");
    a.key(Enter);
    assert!(screen(&mut a, 80, 24).contains("domain,api.github.com,work"));
    a.key(Enter);
    assert_eq!((a.tab, a.sel[3]), (3, 3));
    assert!(rx.try_recv().is_err());
}

#[test]
fn preview_separates_domestic_dns_from_connections_and_catches_unmatched_sites() {
    let saved = json!({
        "active": "Default",
        "china_direct": true,
        "lanes": {"work": "Work", "media": "Media"},
        "direct": ["10.0.0.0/8"],
        "route_rules": [
            "cidr,192.0.2.0/25,work",
            "cidr,192.0.2.0/24,media",
            "suffix,example.com,media",
            "suffix,sub.example.com,work"
        ]
    });
    let preview = |address| {
        preview::build(
            address,
            &saved,
            &json!(null),
            Some(|| std::sync::Arc::from(["suffix,baidu.com,direct".to_string()])),
        )
        .unwrap()
    };
    let domestic = preview("www.baidu.com");
    assert_eq!(domestic.row, Some(0));
    assert!(domestic.lines.contains(&"目标  由连接决定".into()));
    assert!(domestic.lines.contains(&"网关 DNS A  过滤上游".into()));
    let fallback = preview("www.nodeseek.com");
    assert_eq!(fallback.row, None);
    assert!(fallback.lines.contains(&"目标  漏网之鱼".into()));
    assert!(
        fallback
            .lines
            .contains(&"网关 DNS A  过滤上游 → 隧道解析".into())
    );
    assert_eq!(preview("api.sub.example.com").row, Some(6));
    assert_eq!(preview("192.0.2.10").row, Some(3));
    assert_eq!(preview("10.0.0.2").row, Some(2));
}

#[test]
fn custom_group_domain_and_removal() {
    use config::{Edit, Field::*, patch};
    let raw = "active='JP'";
    assert!(patch(raw, &Edit::Set(Group, "direct".into())).is_err());
    let group = patch(raw, &Edit::Set(Group, "work".into())).unwrap();
    let add = Edit::Set(Rule, "Example.ORG,work".into());
    assert!(patch(raw, &add).is_err());
    let out = patch(&group, &add).unwrap();
    assert!(out.contains("suffix,example.org,work"));
    assert!(patch(&out, &add).is_err());
    assert!(
        !patch(&out, &Edit::Remove(Rule, "suffix,example.org,work".into()))
            .unwrap()
            .contains("example.org")
    );
}
#[test]
fn home_is_route_first_and_targets_the_selected_lane() {
    let (mut a, rx) = setup();
    a.receive((
        Kind::Fetch(Status),
        Ok(json!({"active":"A","lanes":[{"name":"media","exit":"B"}]})),
    ));
    a.receive((Kind::Fetch(Fields),Ok(json!({"gateway_enabled":true,"china_direct":true,"route_rules":["suffix,example.org,media","cidr,192.0.2.0/24,media","domain,bad.example,block"]}))));
    let first = screen(&mut a, 90, 24);
    for label in [
        "开关",
        "路由",
        "节点",
        "我的规则",
        "说明",
        "国内直连",
        "漏网之鱼",
        "流媒体",
        "拦截",
    ] {
        assert!(first.contains(label), "{label}");
    }
    assert!(!first.contains("探测延迟"));
    assert_eq!(a.home()[3].cells[2], "2");
    a.key(Home);
    a.key(Down);
    a.key(Down);
    a.key(Down);
    a.key(Enter);
    assert!(matches!(rx.recv().unwrap(), Job::Get(Nodes)));
    a.receive((Kind::Fetch(Nodes), Ok(json!([{"name":"A"},{"name":"B"}]))));
    assert_eq!(a.pick, 1);
    a.key(Up);
    a.key(Enter);
    assert!(matches!(rx.recv().unwrap(),Job::SwitchLane(lane,node) if lane=="media" && node=="A"));
    assert_eq!(a.get(Status)["active"], "A");
}
#[test]
fn strategy_targets_only_selected_route() {
    let (mut a, rx) = setup();
    a.key(Char('s'));
    assert!(a.mode == Mode::Strategy);
    a.key(Down);
    a.key(Enter);
    assert!(matches!(rx.try_recv(),Ok(Job::Strategy(lane,1)) if lane.is_empty()));
    a.receive((Kind::Strategy, Ok(json!({}))));
    a.receive((
        Kind::Fetch(Status),
        Ok(json!({"active":"A","lanes":[{"name":"github","exit":"B"}]})),
    ));
    a.sel[0] = 3;
    a.key(Char('s'));
    a.key(End);
    assert!(screen(&mut a, 80, 24).contains("GitHub"));
    a.key(Enter);
    assert!(matches!(rx.try_recv(),Ok(Job::Strategy(lane,2)) if lane=="github"));
}
#[test]
fn home_switches_confirm_and_direct_links_to_rules() {
    let (mut a, rx) = setup();
    a.receive((
        Kind::Fetch(Fields),
        Ok(json!({"gateway_enabled":true,"china_direct":true,"direct":["192.0.2.0/24"]})),
    ));
    a.key(Home);
    a.key(Enter);
    assert!(a.mode == Mode::Apply);
    a.key(Esc);
    assert!(rx.try_recv().is_err());
    a.key(Home);
    a.key(Down);
    a.key(Down);
    a.key(Enter);
    assert_eq!(a.tab, 3);
    assert_eq!(a.sel[3], 2);
}
#[test]
fn default_routes_are_pinned_and_switch_independently() {
    use config::{Edit, Field};
    let (mut a, rx) = setup();
    let lanes: Vec<_> = (0..20)
        .map(|i| json!({"name":format!("group{i}"),"exit":"B"}))
        .collect();
    a.receive((Kind::Fetch(Status), Ok(json!({"active":"A","lanes":lanes}))));
    a.receive((Kind::Fetch(Fields), Ok(json!({"china_direct":false}))));
    let entries = a.home();
    let last = entries.len() - 1;
    assert_eq!(entries[last].cells[0], "漏网之鱼");
    assert_eq!(entries[last].cells[1], "A");
    assert_eq!(entries[last - 1].cells[0], "国内直连");
    assert_eq!(entries[last - 1].cells[1], "已关闭");
    a.sel[0] = 14;
    let display = screen(&mut a, 80, 20);
    for name in ["group11", "漏网之鱼", "已关闭"] {
        assert!(display.contains(name), "{name}");
    }
    a.key(End);
    a.key(Up);
    a.key(Enter);
    assert!(a.mode == Mode::Apply);
    a.key(Char('y'));
    assert!(matches!(rx.try_recv(),Ok(Job::Save(Edit::Set(Field::China,v))) if v=="true"));
}
#[test]
fn tabs_help_and_back() {
    let (mut a, _rx) = setup();
    a.key(BackTab);
    assert_eq!(a.tab, 5);
    a.key(Tab);
    a.key(Enter);
    assert!(a.mode == Mode::Picker);
    a.key(Char('?'));
    assert!(a.help);
    assert!(!a.key(Char('q')));
    assert!(!a.help);
    assert!(!a.key(Char('q')));
    assert!(a.mode == Mode::Main);
    assert!(a.key(Char('q')));
}
#[test]
fn select_by_name() {
    let (mut a, rx) = setup();
    a.key(Enter);
    assert!(matches!(rx.recv().unwrap(), Job::Get(Nodes)));
    a.receive((
        Kind::Fetch(Nodes),
        Ok(json!([{"name":"香港"},{"name":"日本"}])),
    ));
    a.key(Char('j'));
    a.key(Enter);
    assert!(matches!(rx.recv().unwrap(),Job::Switch(n) if n=="日本"));
}
#[test]
fn masked_subscription_and_cancel() {
    let (mut a, rx) = setup();
    a.key(Char('a'));
    a.paste("https://example.com/?token=SECRET\n");
    assert!(!screen(&mut a, 80, 24).contains("SECRET"));
    a.key(Enter);
    a.key(Esc);
    assert!(rx.try_recv().is_err());
    a.key(Char('a'));
    a.paste("https://example.com/路径");
    a.key(Enter);
    a.key(Char('y'));
    assert!(matches!(rx.recv().unwrap(),Job::Subscribe(u) if u=="https://example.com/路径"));
}
#[test]
fn independent_views() {
    let (mut a, _rx) = setup();
    a.key(Char('2'));
    a.receive((
        Kind::Fetch(Connections),
        Ok(json!([{"app":"ssh"},{"app":"other"}])),
    ));
    a.key(Char('/'));
    a.paste("ssh");
    a.key(Enter);
    assert_eq!(a.rows().len(), 1);
    a.key(Char('3'));
    a.receive((
        Kind::Fetch(Logs),
        Ok(json!({"lines":[{"text":"error token=SECRET"},{"text":"ok"}]})),
    ));
    a.key(Char('v'));
    assert_eq!(a.rows().len(), 1);
    assert!(!screen(&mut a, 80, 16).contains("SECRET"));
    a.key(Char('h'));
    assert_eq!(a.rows().len(), 1);
    a.key(Esc);
    assert_eq!(a.rows().len(), 2);
}
#[test]
fn layouts() {
    let (mut a, _rx) = setup();
    for w in [18, 32, 56, 80, 120] {
        for tab in 0..6 {
            a.tab = tab;
            let s = screen(&mut a, w, 12);
            assert!(s.contains(if w < 32 { "窗口太小" } else { "TSUBASA" }));
        }
    }
}
#[test]
fn subscription_post_keeps_url_out_of_request_line() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let th = std::thread::spawn(move || {
        let (mut sock, _) = server.accept().unwrap();
        let mut buf = [0; 2048];
        let mut request = String::new();
        while !request.ends_with("SECRET") {
            let n = sock.read(&mut buf).unwrap();
            assert_ne!(n, 0);
            request.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        assert!(request.starts_with("POST /subscription HTTP/1.1\r\n"));
        sock.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 6\r\n\r\nSECRET")
            .unwrap();
    });
    let err = api::request(
        &api::agent(),
        &base,
        Job::Subscribe("https://example.com/SECRET".into()),
    )
    .1
    .unwrap_err();
    th.join().unwrap();
    assert!(err.contains("502") && !err.contains("SECRET"));
}

#[test]
fn pending_switch_and_log_navigation() {
    let (mut a, _rx) = setup();
    a.receive((Kind::Switched, Ok(json!({"restart": true}))));
    assert!(a.notice.contains("重启"));
    a.key(Char('3'));
    a.receive((
        Kind::Fetch(Logs),
        Ok(json!({"lines":[{"text":"a"},{"text":"b"}]})),
    ));
    assert_eq!(a.selection(2), 1);
    a.key(Up);
    assert_eq!(a.selection(3), 0);
    a.key(Char('G'));
    assert_eq!(a.selection(3), 2);
}

#[test]
fn filter_dns_settings_and_probe() {
    use crate::dns::Task;
    let (mut a, rx) = setup();
    a.tab = 5;
    a.key(Char('D'));
    assert!(matches!(rx.try_recv(), Ok(Job::Dns(Task::Read))));
    a.receive((Kind::Dns,Ok(json!({"saved":"127.0.0.1:5353","active":"192.168.50.2:53","default":"192.168.50.2:53"}))));
    assert!(screen(&mut a, 80, 23).contains("待重启"));
    a.key(Char('d'));
    a.key(Esc);
    assert!(rx.try_recv().is_err());
    a.key(Char('e'));
    a.paste("127.0.0.1:1055");
    a.key(Enter);
    assert!(a.mode == Mode::Apply && rx.try_recv().is_err());
    a.key(Char('y'));
    assert!(matches!(rx.try_recv(),Ok(Job::Dns(Task::Save(v))) if v=="127.0.0.1:1055"));
    a.receive((Kind::Dns, Ok(json!({}))));
    a.key(Char('c'));
    a.paste("www.example.org");
    a.key(Enter);
    assert!(matches!(rx.try_recv(),Ok(Job::Dns(Task::Test(v))) if v=="www.example.org"));
    a.receive((
        Kind::Dns,
        Ok(json!({"domain":"www.example.org","udp":"2 ms","ad":"已拦截","relay":"192.0.2.9"})),
    ));
    let display = screen(&mut a, 48, 16);
    assert!(display.contains("192.0.2.9"));
    a.key(Esc);
    assert!(!a.dns_panel && a.tab == 5);
}
#[test]
fn subscription_feedback_and_gateway_fields() {
    let (mut a, rx) = setup();
    a.receive((Kind::Subscribed, Ok(json!({"nodes":2}))));
    assert!(a.notice.contains("2 个订阅节点"));
    assert!(matches!(rx.recv().unwrap(), Job::Get(Provider)));
    a.key(Char('6'));
    a.receive((
        Kind::Fetch(Fields),
        Ok(json!({"gateway_enabled":true,"gateway_lan":["172.29.239.0/30"]})),
    ));
    assert!(a.rows().iter().any(|s| s.contains("172.29.239.0/30")));
}

#[test]
fn rule_patch_preserves_unrelated_values() {
    use crate::config::{Edit, Field, patch};
    let raw = "nodes = ['tsubasa://example'] # keep\n[route]\nchina-direct = true\n[subscription]\nurl = 'https://example.org/'\n";
    let add = |s: &str| Edit::Set(Field::Direct, s.into());
    assert!(patch(raw, &add("192.0.2.1/24")).is_err());
    assert!(patch(raw, &add("::1")).is_err());
    let new = patch(raw, &add("192.0.2.0/24")).unwrap();
    assert!(new.contains("# keep"));
    assert!(new.contains("https://example.org/"));
    assert!(patch(&new, &add("192.0.2.0/24")).is_err());
    let clean = patch(&new, &Edit::Remove(Field::Direct, "192.0.2.0/24".into())).unwrap();
    assert!(!clean.contains("192.0.2"));
    let ip = patch(&clean, &add("192.0.2.5")).unwrap();
    assert!(ip.contains("192.0.2.5/32"));
}

#[test]
fn controls_save_only_after_confirm() {
    use crate::config::{Edit, Field};
    let (mut a, rx) = setup();
    a.tab = 3;
    a.key(Char('a'));
    a.paste("192.0.2.0/24");
    a.key(Enter);
    a.key(Esc);
    assert!(rx.try_recv().is_err());
    a.key(Char('a'));
    a.paste("192.0.2.0/24");
    a.key(Enter);
    a.key(Char('y'));
    assert!(matches!(rx.try_recv(),Ok(Job::Save(Edit::Set(Field::Direct,s))) if s=="192.0.2.0/24"));
}

#[test]
fn mode_and_dns_updates() {
    use crate::config::{Edit, Field, patch};
    let raw = "[gateway]\nenabled = true\nlan = ['172.29.239.0/30']\n";
    let direct = patch(raw, &Edit::Mode(0)).unwrap();
    assert!(direct.contains("enabled = false"));
    assert!(direct.contains("domestic = \"none\""));
    let global = patch(&direct, &Edit::Mode(2)).unwrap();
    assert!(global.contains("enabled = true") && global.contains("domestic = \"none\""));
    assert!(global.contains("172.29.239.0/30"));
    assert!(patch(raw, &Edit::Set(Field::Dns, "invalid".into())).is_err());
    let updated = patch(raw, &Edit::Set(Field::Dns, "1.1.1.1, 8.8.8.8".into())).unwrap();
    assert!(updated.starts_with("dns = ["));
}

#[test]
fn domestic_toggle_updates_effective_country() {
    use crate::config::{Edit, Field, patch};
    let toggle = |enabled: bool| Edit::Set(Field::China, enabled.to_string());
    let raw = "[route]\ndomestic = \"jp\"\nchina-direct = false\nipv6 = \"block\"\n";
    let enabled = patch(raw, &toggle(true)).unwrap();
    assert!(enabled.contains("domestic = \"jp\""));
    assert!(!enabled.contains("china-direct"));
    let disabled = patch(&enabled, &toggle(false)).unwrap();
    assert!(disabled.contains("domestic = \"none\""));
    assert!(disabled.contains("ipv6 = \"block\""));
    let default_country = patch(&disabled, &toggle(true)).unwrap();
    assert!(default_country.contains("domestic = \"cn\""));
    let rule = patch(raw, &Edit::Mode(1)).unwrap();
    assert!(rule.contains("enabled = true") && rule.contains("domestic = \"jp\""));
    let custom = patch(raw, &Edit::Set(Field::Domestic, "de".into())).unwrap();
    assert!(custom.contains("domestic = \"de\"") && !custom.contains("china-direct"));
}

#[test]
fn advanced_config_patch_matches_yamabiko_toml() {
    use crate::config::{Edit, Field, patch};
    let raw = "transport = \"udp\"\n[fec]\nenabled = false\ngen = 16\n[names]\nenabled = true\n";
    let p = |f: Field, v: &str| patch(raw, &Edit::Set(f, v.into()));
    let out = p(Field::Transport, "tcp").unwrap();
    assert!(out.contains("transport = \"tcp\""));
    let out = p(Field::FecGen, "24").unwrap();
    assert!(out.contains("gen = 24"));
    assert!(p(Field::FecGen, "1").is_err());
    let out = p(Field::FecTarget, "0.001").unwrap();
    assert!(out.contains("target = 0.001"));
    let out = p(Field::RouteIpv6, "direct").unwrap();
    assert!(out.contains("[route]") && out.contains("ipv6 = \"direct\""));
    assert!(p(Field::RouteIpv6, "on").is_err());
    let out = p(Field::NamesDomestic, "223.5.5.5, 119.29.29.29").unwrap();
    assert!(out.contains("domestic = [\"223.5.5.5\", \"119.29.29.29\"]"));
    let out = p(Field::ObfsPrefix, "tls").unwrap();
    assert!(out.contains("prefix = \"tls\""));
    let out = p(Field::Keepalive, "-").unwrap();
    assert!(!out.contains("keepalive"));
    assert!(p(Field::Paths, "99").is_err());
    assert!(
        p(Field::Window, "auto")
            .unwrap()
            .contains("window = \"auto\"")
    );
    assert!(
        p(Field::SocksListen, "127.0.0.1:1080")
            .unwrap()
            .contains("socks-listen = \"127.0.0.1:1080\"")
    );
    assert!(
        p(Field::Domestic, "jp")
            .unwrap()
            .contains("domestic = \"jp\"")
    );
}

#[test]
fn window_and_max_rate_match_kernel_parsers() {
    use crate::config::{Edit, Field, patch};
    let raw = "window = \"auto\"\nmax-rate = \"30M\"\n";
    let p = |f: Field, v: &str| patch(raw, &Edit::Set(f, v.into()));
    assert!(p(Field::Window, "1200-1300").is_ok());
    assert!(p(Field::Window, "auto").is_ok());
    assert!(p(Field::Window, "none").is_ok());
    assert!(p(Field::Window, "1200").is_err());
    assert!(p(Field::Window, "1K").is_err());
    assert!(p(Field::Window, "1300-1200").is_err());
    assert!(p(Field::MaxRate, "30M").is_ok());
    assert!(p(Field::MaxRate, "1.5G").is_ok());
    assert!(p(Field::MaxRate, "none").is_ok());
    assert!(p(Field::MaxRate, "30MB").is_err());
    assert!(p(Field::MaxRate, "30").is_err());
    assert!(p(Field::MaxRate, "30Kbps").is_err());
    assert!(p(Field::MaxRate, "-5M").is_err());
}

#[test]
fn rules_accept_builtin_targets_and_reject_unknown_lanes() {
    use crate::config::{Edit, Field, patch};
    let raw = "[lanes]\nwork = \"JP\"\n";
    for target in ["direct", "proxy", "block", "reject", "work"] {
        let out = patch(
            raw,
            &Edit::Set(Field::Rule, format!("example.org,{target}")),
        )
        .unwrap();
        assert!(out.contains(&format!("suffix,example.org,{target}")));
    }
    assert!(patch(raw, &Edit::Set(Field::Rule, "example.org,smart".into())).is_err());
    assert!(patch(raw, &Edit::Set(Field::Rule, "example.org,missing".into())).is_err());
}

#[test]
fn enable_tun_config_keeps_or_adds_tun_addr_and_removes_socks() {
    let raw = "active = \"local\"\ntun-addr = \"10.9.0.5/24\"\nsocks-listen = \"127.0.0.1:1080\"\n";
    let out = crate::config::enable_tun_config(raw).unwrap();
    assert!(out.contains("tun-addr = \"10.9.0.5/24\""));
    assert!(!out.contains("socks-listen"));

    let raw = "active = \"local\"\nsocks-listen = \"127.0.0.1:1080\"\n";
    let out = crate::config::enable_tun_config(raw).unwrap();
    assert_windows_tunnel_address(&out.parse::<toml_edit::DocumentMut>().unwrap());
    assert!(!out.contains("socks-listen"));

    let raw = "active = \"local\"\ntun-addr = \"10.9.0.2/24\"\n";
    let out = crate::config::enable_tun_config(raw).unwrap();
    assert_eq!(out, raw);
    #[cfg(windows)]
    {
        let raw = "active = \"local\"\ntun-addr = \"10.9.0.2/24\"\n\n[gateway]\nenabled = true\nlan = [\"192.168.1.0/24\"]\n";
        let out = crate::config::enable_tun_config(raw).unwrap();
        assert!(!out.contains("[gateway]"), "{out}");
        assert!(!out.contains("gateway"), "{out}");
    }
    assert!(crate::config::enable_tun_config("not = [").is_err());

    assert!(!crate::config::is_proxy_config(raw));
    assert!(crate::config::is_proxy_config(
        "tun-addr = \"10.9.0.2/24\"\nsocks-listen = \"127.0.0.1:1080\"\n"
    ));
    assert!(!crate::config::is_proxy_config(
        "tun-addr = \"10.9.0.2/24\"\nsocks-listen = \"\"\n"
    ));
}

#[test]
fn explicit_kernel_mode_takes_precedence_over_retained_listen_address() {
    let proxy = "mode = \"proxy\"\nsocks-listen = \"127.0.0.1:1080\"\n";
    assert!(crate::config::is_proxy_config(proxy));
    let adapter = crate::config::enable_tun_config(proxy).unwrap();
    let doc = adapter.parse::<toml_edit::DocumentMut>().unwrap();
    assert_eq!(doc["mode"].as_str(), Some("adapter"));
    assert_eq!(doc["socks-listen"].as_str(), Some("127.0.0.1:1080"));
    assert_windows_tunnel_address(&doc);
    assert!(!crate::config::is_proxy_config(&adapter));
}

fn assert_windows_tunnel_address(doc: &toml_edit::DocumentMut) {
    let (ip, bits) = doc["tun-addr"].as_str().unwrap().split_once('/').unwrap();
    let [a, b, c, host] = ip.parse::<std::net::Ipv4Addr>().unwrap().octets();
    assert_eq!(([a, b, c], bits), ([10, 9, 0], "24"));
    assert!((10..=99).contains(&host));
}

#[test]
fn windows_default_config_is_valid_toml() {
    let doc = crate::config::WINDOWS_DEFAULT_CONFIG
        .parse::<toml_edit::DocumentMut>()
        .expect("default Windows config must be valid TOML");
    assert_eq!(doc["control"].as_str(), Some("127.0.0.1:9301"));
    assert_eq!(doc["route"]["domestic"].as_str(), Some("cn"));
    assert!(!crate::config::is_proxy_config(
        crate::config::WINDOWS_DEFAULT_CONFIG
    ));
    assert_eq!(
        crate::config::has_endpoints(crate::config::WINDOWS_DEFAULT_CONFIG),
        Ok(false)
    );
    assert_eq!(
        crate::config::has_endpoints("nodes = [\"tsubasa://p@host:443#A\"]\n"),
        Ok(true)
    );
    assert_eq!(crate::config::has_endpoints("exits = []\n"), Ok(false));
    assert!(crate::config::has_endpoints("not = [").is_err());
}

#[cfg(windows)]
#[test]
fn windows_config_is_created_and_gets_control() {
    let dir = std::env::temp_dir().join(format!("tsui-config-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("yamabiko.toml");
    let control = "127.0.0.1:19301";
    for existing in [None, Some("\n")] {
        if let Some(raw) = existing {
            std::fs::write(&path, raw).unwrap();
        }
        crate::config::ensure_windows_config(&path, control).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        let doc = raw.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(doc["control"].as_str(), Some(control));
        assert_eq!(doc["route"]["domestic"].as_str(), Some("cn"));
        assert_windows_tunnel_address(&doc);
        crate::config::ensure_windows_config(&path, control).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
    }

    for old_control in ["", "control = \"  \"\n"] {
        std::fs::write(
            &path,
            format!("{old_control}[route]\nchina-direct = true\n"),
        )
        .unwrap();
        crate::config::ensure_windows_config(&path, control).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        let doc = raw.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(doc["control"].as_str(), Some(control));
        assert_eq!(doc["route"]["china-direct"].as_bool(), Some(true));
    }

    std::fs::write(&path, "control = \"127.0.0.1:9999\"\n[route]\n").unwrap();
    crate::config::ensure_windows_config(&path, control).unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert_eq!(raw, "control = \"127.0.0.1:9999\"\n[route]\n");

    std::fs::write(
        &path,
        "control = \"127.0.0.1:9999\"\n[route]\n[gateway]\nenabled = true\n",
    )
    .unwrap();
    crate::config::ensure_windows_config(&path, control).unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("[gateway]"), "{raw}");
    assert!(raw.contains("control = \"127.0.0.1:9999\""));

    std::fs::write(
        &path,
        "password = \"tsui-local-placeholder\"\nexits = [\"main=127.0.0.1:15300\"]\nactive = \"main\"\n\ncontrol = \"127.0.0.1:9301\"\n",
    )
    .unwrap();
    crate::config::ensure_windows_config(&path, "127.0.0.1:9301").unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    let doc = raw.parse::<toml_edit::DocumentMut>().unwrap();
    assert_windows_tunnel_address(&doc);
    assert_eq!(doc["control"].as_str(), Some("127.0.0.1:9301"));
    assert_eq!(crate::config::has_endpoints(&raw), Ok(false));
    assert!(!raw.contains("tsui-local-placeholder"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saved_refresh_is_queued_while_fields_read_is_pending() {
    let (mut a, rx) = setup();
    a.poll(false);
    assert!(matches!(rx.try_recv(), Ok(Job::Get(Fields))));
    assert!(matches!(rx.try_recv(), Ok(Job::Get(Status))));
    a.receive((Kind::Saved, Ok(json!("配置"))));
    assert!(rx.try_recv().is_err());
    a.receive((Kind::Fetch(Fields), Ok(json!({"active":"stale"}))));
    assert!(matches!(rx.try_recv(), Ok(Job::Get(Fields))));
    assert!(a.pending.contains(&Fields));
    a.receive((Kind::Fetch(Fields), Ok(json!({"active":"fresh"}))));
    assert_eq!(a.get(Fields)["active"], "fresh");
    assert!(!a.pending.contains(&Fields));
    assert!(rx.try_recv().is_err());
}
