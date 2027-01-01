//! Control-contract fixtures shared by native Lab and its Linux gateway bridge.
//! These tests open only an ephemeral loopback HTTP listener; no kernel, node,
//! subscription fetch, network namespace or systemd service is started.
use super::*;

fn exchange(
    job: Job,
    code: u16,
    response: String,
    inspect: impl FnOnce(&tiny_http::Request, &str) + Send + 'static,
) -> Result<Value, String> {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr());
    let peer = thread::spawn(move || {
        let mut request = server
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .expect("control request");
        let mut body = String::new();
        request.as_reader().read_to_string(&mut body).unwrap();
        inspect(&request, &body);
        request
            .respond(tiny_http::Response::from_string(response).with_status_code(code))
            .unwrap();
    });
    let result = request(&agent(), &base, job).1;
    peer.join().unwrap();
    result
}

fn read(readout: Readout, response: Value) -> Value {
    exchange(
        Job::Get(readout),
        200,
        response.to_string(),
        move |request, body| {
            assert_eq!(request.method(), &tiny_http::Method::Get);
            assert_eq!(request.url(), readout.path());
            assert!(body.is_empty());
        },
    )
    .expect("valid control fixture")
}

fn status() -> Value {
    json!({
        "version":"tsu-lab-0.1.5", "active":"direct", "active_valid":true,
        "exits":["fixture-node"], "lanes":[{"name":"media","exit":"fixture-node",
            "on":"fixture-node","rtt_ms":null,"connections":0,"closed":false}],
        "servers":[], "paths":[], "tun":false, "protocol":"direct",
        "udp_targets":true, "udp_negotiated":null,
        "stats":{"bytes_up":128,"bytes_down":256,"active_connections":0,
            "total_connections":2,"rtt_ms":null}
    })
}

#[test]
fn native_lab_status_preserves_identity_without_enabling_windows_pilot() {
    let expected = status();
    let actual = read(Readout::Status, expected.clone());
    assert_eq!(actual, expected);
    // kernel=tsu-lab is a Windows pilot capability marker, not just a label.
    // A native/bridge node list does not implement that managed probe contract.
    assert!(actual.get("kernel").is_none());
    // The virtual direct exit need not appear in the real node catalog.
    assert!(
        !actual["exits"]
            .as_array()
            .unwrap()
            .contains(&json!("direct"))
    );
}

#[test]
fn external_gateway_status_keeps_core_and_adapter_modes_distinct() {
    let mut expected = status();
    expected["tun"] = json!(true);
    expected["core_tun"] = json!(false);
    expected["core_mode"] = json!("proxy");
    expected["adapter"] = json!("external-tun2proxy");
    expected["external_adapter"] = json!("external-tun2proxy");
    let actual = read(Readout::Status, expected.clone());
    assert_eq!(actual, expected);
    assert!(actual.get("kernel").is_none());
}

#[test]
fn status_does_not_reclassify_yamabiko_or_explicit_kernel_identity() {
    for value in [
        json!({"version":"314.67", "active":"fixture-node"}),
        json!({"version":"313.05-perf.4"}),
        json!({"version":"tsu-lab-"}),
        json!({"version":"tsu-lab-0.1.5", "kernel":"tsu-lab"}),
        json!({"version":"tsu-lab-0.1.5", "kernel":"explicit-fixture"}),
        json!({"version":"tsu-lab-0.1.5", "kernel":null}),
    ] {
        assert_eq!(read(Readout::Status, value.clone()), value);
    }
}

#[test]
fn external_gateway_fields_keep_lanes_without_exposing_node_specs() {
    let fields = read(
        Readout::Fields,
        json!({
            "mode":"adapter", "tun":"fixture-tun", "tun_addr":"10.9.0.2/24",
            "socks_listen":"127.0.0.1:19360", "domestic":"cn", "active":"direct",
            "lanes":{"media":"fixture-node"}, "gateway_enabled":true,
            "gateway_lan":["192.0.2.0/24"], "route_ipv6":"block",
            "route_rules":["suffix,example.invalid,media"],
            "node_specs":["socks5://fixture.invalid:1080"],
            "subscription":{"url":"https://subscription.invalid/private"},
            "core_mode":"proxy", "core_tun":false, "config_writable":false
        }),
    );
    assert_eq!(fields["supports_lanes"], true);
    assert_eq!(fields["mode"], "adapter");
    assert_eq!(fields["lanes"]["media"], "fixture-node");
    assert_eq!(fields["active"], "direct");
    assert_eq!(fields["china_direct"], true);
    assert_eq!(fields["route_rules"][0], "suffix,example.invalid,media");
    assert!(fields.get("node_specs").is_none());
    assert!(fields.get("subscription").is_none());
    // Only the status response carries unrestricted adapter metadata; config
    // stays on the existing field whitelist and does not imply write support.
    assert!(fields.get("core_mode").is_none());
}

#[test]
fn proxy_fields_do_not_advertise_native_tun_lanes() {
    let fields = read(
        Readout::Fields,
        json!({
            "mode":"proxy", "socks_listen":"127.0.0.1:19360", "tun_addr":"10.9.0.2/24",
            "nodes":["fixture-node"], "domestic":"none", "lanes":{}
        }),
    );
    assert_eq!(fields["supports_lanes"], false);
    assert_eq!(fields["china_direct"], false);
}

#[test]
fn provider_read_exposes_only_subscription_summary() {
    let provider = read(
        Readout::Provider,
        json!({
            "url":"https://subscription.invalid/private", "nodes":3,
            "effective_nodes":4, "updated":"fixture-time", "refreshing":false,
            "last_result":"success", "active_valid":true
        }),
    );
    assert_eq!(
        provider,
        json!({"configured":true,"nodes":3,"updated":"fixture-time"})
    );
}

#[test]
fn default_direct_switch_is_hot_and_does_not_select_a_lane() {
    let value = exchange(
        Job::Switch("direct".into()),
        200,
        String::new(),
        |request, body| {
            assert_eq!(request.method(), &tiny_http::Method::Post);
            assert_eq!(request.url(), "/switch?exit=direct");
            assert!(body.is_empty());
        },
    )
    .unwrap();
    assert_eq!(value, json!({"restart":false}));
}

#[test]
fn lane_switch_encodes_identity_and_retains_pending_restart_semantics() {
    let value = exchange(
        Job::SwitchLane("media & work".into(), "香港 #1+备用".into()),
        202,
        String::new(),
        |request, body| {
            let url = url::Url::parse(&format!("http://fixture.invalid{}", request.url())).unwrap();
            assert_eq!(url.path(), "/switch");
            assert_eq!(
                url.query_pairs().collect::<Vec<_>>(),
                vec![
                    ("exit".into(), "香港 #1+备用".into()),
                    ("lane".into(), "media & work".into()),
                ]
            );
            assert!(body.is_empty());
        },
    )
    .unwrap();
    assert_eq!(value, json!({"restart":true}));
}

#[test]
fn lab_and_bridge_subscription_ack_keeps_count_and_url_in_body() {
    let value = exchange(
        Job::Subscribe("https://subscription.invalid/private".into()),
        200,
        "3 nodes from the subscription".into(),
        |request, body| {
            assert_eq!(request.url(), "/subscription");
            assert_eq!(body, "https://subscription.invalid/private");
        },
    )
    .unwrap();
    assert_eq!(value, json!({"nodes":3}));
}

#[test]
fn failed_bridge_refresh_does_not_echo_private_response_or_claim_success() {
    let error = exchange(
        Job::Subscribe("https://subscription.invalid/private".into()),
        502,
        "subscription download failed https://subscription.invalid/private".into(),
        |_, _| {},
    )
    .unwrap_err();
    assert!(error.contains("502"));
    assert!(!error.contains("subscription.invalid"));
    assert!(!error.contains("private"));
}
