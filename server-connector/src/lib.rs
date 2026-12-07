//! Client connector for communicating with the Stremio streaming server.

#[cfg(not(feature = "in-process"))]
use anyhow::Context;
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Streaming server configuration payload exchanged with `/settings`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "JSON settings payload mirrors upstream Stremio server.js schema"
)]
pub struct SettingsPayload {
    /// Root directory for torrent and archive cache storage.
    #[serde(rename = "cacheRoot", default)]
    pub cache_root: String,
    /// Maximum cache size in bytes.
    #[serde(rename = "cacheSize", default)]
    pub cache_size: f64,
    /// Whether HTTP stream proxying is enabled.
    #[serde(rename = "proxyStreamsEnabled", default)]
    pub proxy_streams_enabled: bool,
    /// Maximum number of concurrent `BitTorrent` peer connections.
    #[serde(rename = "btMaxConnections", default)]
    pub bt_max_connections: u64,
    /// `BitTorrent` handshake timeout in milliseconds.
    #[serde(rename = "btHandshakeTimeout", default)]
    pub bt_handshake_timeout: u64,
    /// `BitTorrent` piece request timeout in milliseconds.
    #[serde(rename = "btRequestTimeout", default)]
    pub bt_request_timeout: u64,
    /// Soft download speed limit in bytes per second.
    #[serde(rename = "btDownloadSpeedSoftLimit", default)]
    pub bt_download_speed_soft_limit: f64,
    /// Hard download speed limit in bytes per second.
    #[serde(rename = "btDownloadSpeedHardLimit", default)]
    pub bt_download_speed_hard_limit: f64,
    /// Minimum number of peers considered stable.
    #[serde(rename = "btMinPeersForStable", default)]
    pub bt_min_peers_for_stable: u64,
    /// Whether `BitTorrent` DHT is enabled.
    #[serde(rename = "btEnableDht", default)]
    pub bt_enable_dht: bool,
    /// Whether `BitTorrent` peer exchange (PEX) is enabled.
    #[serde(rename = "btEnablePex", default)]
    pub bt_enable_pex: bool,
    /// Whether `BitTorrent` local service discovery (LSD) is enabled.
    #[serde(rename = "btEnableLsd", default)]
    pub bt_enable_lsd: bool,
    /// `BitTorrent` protocol encryption mode.
    #[serde(rename = "btEncryptionMode", default)]
    pub bt_encryption_mode: String,
    /// Whether `BitTorrent` anonymous mode is enabled.
    #[serde(rename = "btAnonymousMode", default)]
    pub bt_anonymous_mode: bool,
    /// Whether multiple `BitTorrent` connections per IP are permitted.
    #[serde(rename = "btAllowMultipleConnectionsPerIp", default)]
    pub bt_allow_multiple_connections_per_ip: bool,
    /// Comma-separated `BitTorrent` listen interfaces.
    #[serde(rename = "btListenInterfaces", default)]
    pub bt_listen_interfaces: String,
    /// Comma-separated `BitTorrent` outgoing interfaces.
    #[serde(rename = "btOutgoingInterfaces", default)]
    pub bt_outgoing_interfaces: String,
    /// Starting port for outgoing `BitTorrent` connections.
    #[serde(rename = "btOutgoingPort", default)]
    pub bt_outgoing_port: u16,
    /// Number of outgoing `BitTorrent` ports to bind.
    #[serde(rename = "btNumOutgoingPorts", default)]
    pub bt_num_outgoing_ports: u16,
    /// Proxy type for `BitTorrent` traffic.
    #[serde(rename = "btProxyType", default)]
    pub bt_proxy_type: String,
    /// Proxy hostname for `BitTorrent` traffic.
    #[serde(rename = "btProxyHost", default)]
    pub bt_proxy_host: String,
    /// Proxy port for `BitTorrent` traffic.
    #[serde(rename = "btProxyPort", default)]
    pub bt_proxy_port: u16,
    /// Proxy username for `BitTorrent` traffic.
    #[serde(rename = "btProxyUsername", default)]
    pub bt_proxy_username: String,
    /// Proxy password for `BitTorrent` traffic.
    #[serde(rename = "btProxyPassword", default)]
    pub bt_proxy_password: String,
    /// Whether to resolve hostnames through the proxy.
    #[serde(rename = "btProxyHostnames", default)]
    pub bt_proxy_hostnames: bool,
    /// Whether to proxy `BitTorrent` peer connections.
    #[serde(rename = "btProxyPeerConnections", default)]
    pub bt_proxy_peer_connections: bool,
    /// Whether to proxy `BitTorrent` tracker connections.
    #[serde(rename = "btProxyTrackerConnections", default)]
    pub bt_proxy_tracker_connections: bool,
    /// Whether to send the target host in CONNECT requests.
    #[serde(rename = "btProxySendHostInConnect", default)]
    pub bt_proxy_send_host_in_connect: bool,
    /// Whether to validate TLS certificates for HTTPS trackers.
    #[serde(rename = "btValidateHttpsTrackers", default)]
    pub bt_validate_https_trackers: bool,
    /// Whether SSRF mitigation is enabled for `BitTorrent` trackers/peers.
    #[serde(rename = "btSsrfMitigation", default)]
    pub bt_ssrf_mitigation: bool,
    /// Whether automatic updates are enabled.
    #[serde(rename = "autoUpdateEnabled", default)]
    pub auto_update_enabled: bool,
    /// Selected update channel (e.g. `stable`, `prerelease`).
    #[serde(rename = "updateChannel", default)]
    pub update_channel: String,
    /// Interval between update checks in hours.
    #[serde(rename = "updateCheckIntervalHours", default)]
    pub update_check_interval_hours: u64,
    /// Whether torrent seeding after download completion is enabled.
    #[serde(rename = "seedingEnabled", default)]
    pub seeding_enabled: bool,
}

/// Snapshot of active server log file paths.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogsSnapshot {
    /// Directory containing log files.
    #[serde(default, alias = "logDir")]
    pub log_dir: String,
    /// Path to the current human-readable log file, if any.
    #[serde(default, alias = "currentHumanLog")]
    pub current_human_log: Option<String>,
    /// Path to the current JSON-structured log file, if any.
    #[serde(default, alias = "currentJsonLog")]
    pub current_json_log: Option<String>,
}

/// Tail contents of the current server log file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CurrentLogTail {
    /// Path to the log file that was read, if any.
    #[serde(default)]
    pub path: Option<String>,
    /// Recent log text content.
    pub content: String,
}

/// Changelog and update status payload returned by `/update/changelog`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogPayload {
    /// Currently running application version.
    pub current_version: String,
    /// Latest available version, if known.
    pub latest_version: Option<String>,
    /// Release tag associated with the latest version.
    pub tag: Option<String>,
    /// URL to the release page.
    pub release_url: Option<String>,
    /// Publication timestamp string.
    pub published_at: Option<String>,
    /// Active update channel.
    pub channel: String,
    /// Current update state.
    pub state: String,
    /// Parsed changelog sections.
    pub sections: Vec<ChangelogSectionPayload>,
    /// Error message if fetching the changelog failed.
    pub error: Option<String>,
}

/// A categorized section of changelog entries.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogSectionPayload {
    /// Section heading (e.g. `Bug Fixes`).
    pub title: String,
    /// Bullet items in this section.
    pub items: Vec<String>,
}

/// Abstraction for querying and configuring the streaming server.
#[async_trait::async_trait]
pub trait ServerConnector: Send + Sync + 'static {
    /// Fetches the current server settings.
    async fn get_settings(&self) -> Result<SettingsPayload>;
    /// Applies updated server settings.
    async fn apply_settings(&self, settings: SettingsPayload) -> Result<()>;
    /// Fetches the active log directory and file paths.
    async fn get_logs(&self) -> Result<LogsSnapshot>;
    /// Fetches the tail of the current server log.
    async fn get_current_log(&self) -> Result<CurrentLogTail>;
    /// Fetches release changelog details, optionally bypassing cache when `force` is true.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "Trait method mirrors /update/changelog?force= query parameter"
    )]
    async fn get_changelog(&self, force: bool) -> Result<ChangelogPayload>;
    /// Exports a zipped diagnostics bundle from the server.
    async fn export_diagnostics(&self) -> Result<Vec<u8>>;
}

#[cfg(feature = "in-process")]
static IN_PROCESS_ROUTER: std::sync::OnceLock<axum::Router> = std::sync::OnceLock::new();

#[cfg(feature = "in-process")]
fn in_process_router() -> Result<axum::Router> {
    if let Some(router) = IN_PROCESS_ROUTER.get() {
        return Ok(router.clone());
    }

    let app_state = {
        let guard = stream_server::GLOBAL_STATE
            .read()
            .map_err(|e| anyhow::anyhow!("Failed to read GLOBAL_STATE lock: {e}"))?;
        guard
            .clone()
            .ok_or_else(|| anyhow::anyhow!("stream-server AppState is not initialized"))?
    };
    let router = stream_server::build_router(app_state);
    let _ = IN_PROCESS_ROUTER.set(router);
    Ok(IN_PROCESS_ROUTER
        .get()
        .expect("in-process router was just initialized")
        .clone())
}

/// Default [`ServerConnector`] implementation supporting both in-process Axum dispatch and HTTP.
#[derive(Debug)]
pub struct AppServerConnector {
    #[cfg(not(feature = "in-process"))]
    server_url: String,
    #[cfg(not(feature = "in-process"))]
    http_client: reqwest::Client,
}

/// Combined settings and server version snapshot returned by `/settings`.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSnapshot {
    /// Server settings payload.
    #[serde(flatten)]
    pub settings: SettingsPayload,
    /// Server version string.
    #[serde(default)]
    pub server_version: String,
}

impl AppServerConnector {
    /// Creates a new connector targeting `server_url`.
    pub fn new(server_url: impl AsRef<str>) -> Self {
        #[cfg(not(feature = "in-process"))]
        {
            Self {
                server_url: server_url.as_ref().trim_end_matches('/').to_string(),
                http_client: reqwest::Client::new(),
            }
        }
        #[cfg(feature = "in-process")]
        {
            let _ = server_url;
            Self {}
        }
    }

    /// Fetches both server settings and the reported server version.
    ///
    /// # Errors
    ///
    /// Returns an error if the request or response deserialization fails.
    pub async fn get_settings_snapshot(&self) -> Result<SettingsSnapshot> {
        #[cfg(feature = "in-process")]
        {
            self.dispatch_in_process(http::Method::GET, "/settings", None::<()>)
                .await
        }
        #[cfg(not(feature = "in-process"))]
        {
            self.dispatch_http(reqwest::Method::GET, "/settings", None::<()>)
                .await
        }
    }

    #[cfg(feature = "in-process")]
    async fn dispatch_in_process<IN, OUT>(
        &self,
        method: http::Method,
        path: &str,
        body: Option<IN>,
    ) -> Result<OUT>
    where
        IN: serde::Serialize + Send + 'static,
        for<'de> OUT: serde::Deserialize<'de> + Send + 'static,
    {
        use http::Request;
        use tower::ServiceExt;

        let router = in_process_router()?;

        let body_bytes = if let Some(b) = body {
            serde_json::to_vec(&b)?
        } else {
            Vec::new()
        };

        let req = Request::builder()
            .method(method)
            .uri(path)
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body_bytes))?;

        let response = router
            .oneshot(req)
            .await
            .map_err(|e| anyhow::anyhow!("Router dispatch failed: {e}"))?;

        let body_data = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to read response body: {e}"))?;

        let result: OUT = serde_json::from_slice(&body_data)?;
        Ok(result)
    }

    #[cfg(not(feature = "in-process"))]
    async fn dispatch_http<IN, OUT>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<IN>,
    ) -> Result<OUT>
    where
        IN: serde::Serialize + Send + 'static,
        for<'de> OUT: serde::Deserialize<'de> + Send + 'static,
    {
        let url = format!("{}{}", self.server_url, path);
        let mut builder = self.http_client.request(method, &url);

        if let Some(b) = body {
            builder = builder.json(&b);
        }

        let resp = builder
            .send()
            .await
            .context("Failed to send HTTP request")?
            .error_for_status()
            .context("HTTP request failed with error status")?;

        let val: OUT = resp.json().await.context("Failed to parse JSON response")?;
        Ok(val)
    }
}

#[async_trait::async_trait]
impl ServerConnector for AppServerConnector {
    async fn get_settings(&self) -> Result<SettingsPayload> {
        self.get_settings_snapshot()
            .await
            .map(|snapshot| snapshot.settings)
    }

    async fn apply_settings(&self, settings: SettingsPayload) -> Result<()> {
        #[cfg(feature = "in-process")]
        {
            let _: serde_json::Value = self
                .dispatch_in_process(http::Method::POST, "/settings", Some(settings))
                .await?;
            Ok(())
        }
        #[cfg(not(feature = "in-process"))]
        {
            let _: serde_json::Value = self
                .dispatch_http(reqwest::Method::POST, "/settings", Some(settings))
                .await?;
            Ok(())
        }
    }

    async fn get_logs(&self) -> Result<LogsSnapshot> {
        #[cfg(feature = "in-process")]
        {
            self.dispatch_in_process(http::Method::GET, "/diagnostics/logs", None::<()>)
                .await
        }
        #[cfg(not(feature = "in-process"))]
        {
            self.dispatch_http(reqwest::Method::GET, "/diagnostics/logs", None::<()>)
                .await
        }
    }

    async fn get_current_log(&self) -> Result<CurrentLogTail> {
        #[cfg(feature = "in-process")]
        {
            self.dispatch_in_process(
                http::Method::GET,
                "/diagnostics/logs/current?format=json&lines=500",
                None::<()>,
            )
            .await
        }
        #[cfg(not(feature = "in-process"))]
        {
            self.dispatch_http(
                reqwest::Method::GET,
                "/diagnostics/logs/current?format=json&lines=500",
                None::<()>,
            )
            .await
        }
    }

    async fn get_changelog(&self, force: bool) -> Result<ChangelogPayload> {
        let path = format!("/update/changelog?force={force}");
        #[cfg(feature = "in-process")]
        {
            self.dispatch_in_process(http::Method::GET, &path, None::<()>)
                .await
        }
        #[cfg(not(feature = "in-process"))]
        {
            self.dispatch_http(reqwest::Method::GET, &path, None::<()>)
                .await
        }
    }

    async fn export_diagnostics(&self) -> Result<Vec<u8>> {
        #[cfg(feature = "in-process")]
        {
            use http::Request;
            use tower::ServiceExt;

            let router = in_process_router()?;

            let req = Request::builder()
                .method(http::Method::GET)
                .uri("/diagnostics/export")
                .body(axum::body::Body::empty())?;

            let response = router
                .oneshot(req)
                .await
                .map_err(|e| anyhow::anyhow!("Router dispatch failed: {e}"))?;

            let body_data = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to read response body: {e}"))?;

            Ok(body_data.to_vec())
        }
        #[cfg(not(feature = "in-process"))]
        {
            let url = format!("{}/diagnostics/export", self.server_url);
            let resp = self
                .http_client
                .get(&url)
                .send()
                .await?
                .error_for_status()?;
            let bytes = resp.bytes().await?;
            Ok(bytes.to_vec())
        }
    }
}
