use super::{OzConfig, WarpServerConfig, derive_http_origin_from_ws_url};

#[test]
fn wss_becomes_https_and_strips_path() {
    let got = derive_http_origin_from_ws_url("wss://rtc.app.warp.dev/graphql/v2");
    assert_eq!(got.as_deref(), Some("https://rtc.app.warp.dev"));
}

#[test]
fn ws_becomes_http_and_preserves_port() {
    let got = derive_http_origin_from_ws_url("ws://localhost:8080/graphql/v2");
    assert_eq!(got.as_deref(), Some("http://localhost:8080"));
}

#[test]
fn unparseable_input_returns_none() {
    assert!(derive_http_origin_from_ws_url("not a url").is_none());
    assert!(derive_http_origin_from_ws_url("https://app.warp.dev").is_none());
}

#[test]
fn offline_configs_blackhole_official_endpoints() {
    let server = WarpServerConfig::offline();
    assert_eq!(server.server_root_url, "http://192.0.2.0:9");
    assert_eq!(server.rtc_server_url, "ws://192.0.2.0:9/graphql/v2");
    assert!(server.session_sharing_server_url.is_none());
    assert!(server.firebase_auth_api_key.is_empty());
    assert!(server.iap_config.is_none());

    let oz = OzConfig::offline();
    assert_eq!(oz.oz_root_url, "http://192.0.2.0:9");
    assert!(oz.workload_audience_url.is_none());
}
