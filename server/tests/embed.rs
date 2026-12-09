//! Integration test for embedding the streaming server.

#[test]
fn starts_and_stops_embedded_server() {
    let config_dir = tempfile::tempdir().expect("create config tempdir");
    let cache_dir = tempfile::tempdir().expect("create cache tempdir");

    let handle = stream_server::start(stream_server::ServerConfig {
        // Tests must not compete with a running desktop instance (or another
        // test process) for the production port.
        http_addr: std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
        config_dir: Some(config_dir.path().join("config")),
        cache_dir: Some(cache_dir.path().join("cache")),
        ..stream_server::ServerConfig::default()
    })
    .expect("start embedded server");

    let response = reqwest::blocking::get(format!("http://{}/heartbeat", handle.http_addr()))
        .expect("request heartbeat")
        .error_for_status()
        .expect("heartbeat status ok");
    let body: serde_json::Value = response.json().expect("parse heartbeat json");
    assert_eq!(body["success"], true);

    handle.shutdown().expect("shutdown embedded server");
    assert_eq!(
        handle.join().expect("join embedded server"),
        Some(stream_server::ShutdownSource::External)
    );
}
