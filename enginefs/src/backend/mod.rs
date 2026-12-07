//! Torrent backend trait definitions, configuration, and statistics models.

use anyhow::Result;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncSeek};

use priorities::PlaybackIntent;

#[cfg(feature = "libtorrent")]
#[allow(
    missing_docs,
    missing_debug_implementations,
    clippy::pedantic,
    clippy::as_conversions,
    clippy::rc_buffer,
    clippy::clone_on_ref_ptr,
    clippy::unused_async_trait_impl,
    clippy::allow_attributes,
    reason = "Native libtorrent backend wrapper"
)]
pub mod libtorrent;

/// Container metadata inspection (`MKV` Cues, `MP4` moov) for seek prioritization.
pub mod metadata;
/// Piece prioritization policies and cache configuration.
pub mod priorities;

/// Marker trait for async readable and seekable torrent file streams.
pub trait FileStreamTrait: AsyncRead + AsyncSeek + Unpin + Send + Sync {}
impl<T: AsyncRead + AsyncSeek + Unpin + Send + Sync> FileStreamTrait for T {}

/// Input source used to add a torrent to a [`TorrentBackend`].
#[derive(Debug, Clone)]
pub enum TorrentSource {
    /// Magnet URI or HTTP(S) `.torrent` URL.
    Url(String),
    /// Raw `.torrent` file bytes.
    Bytes(Vec<u8>),
}

/// Whether seeding is permitted after pieces finish downloading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedingPolicy {
    /// Seeding is enabled.
    Enabled,
    /// Seeding is disabled.
    Disabled,
}

impl SeedingPolicy {
    /// Returns `true` when seeding is enabled.
    #[must_use]
    pub fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }
}

impl From<bool> for SeedingPolicy {
    fn from(enabled: bool) -> Self {
        if enabled {
            Self::Enabled
        } else {
            Self::Disabled
        }
    }
}

/// Upload-rate clamping policy for idle torrents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadThrottle {
    /// Upload rate is clamped to a minimal trickle.
    Throttled,
    /// Upload rate is unrestricted.
    Unthrottled,
}

impl UploadThrottle {
    /// Returns `true` when upload is throttled.
    #[must_use]
    pub fn is_throttled(self) -> bool {
        matches!(self, Self::Throttled)
    }
}

impl From<bool> for UploadThrottle {
    fn from(throttled: bool) -> Self {
        if throttled {
            Self::Throttled
        } else {
            Self::Unthrottled
        }
    }
}

/// Session-level torrent backend abstraction.
#[async_trait::async_trait]
pub trait TorrentBackend: Send + Sync {
    /// Concrete torrent handle type managed by this backend.
    type Handle: TorrentHandle;

    /// Adds a torrent from `source` with initial `trackers`.
    async fn add_torrent(
        &self,
        source: TorrentSource,
        trackers: Vec<String>,
    ) -> Result<Self::Handle>;

    /// Looks up an active torrent handle by `info_hash`.
    async fn get_torrent(&self, info_hash: &str) -> Option<Self::Handle>;
    /// Removes a torrent from the session.
    async fn remove_torrent(&self, info_hash: &str) -> Result<()>;
    /// Lists info hashes of all active torrents.
    async fn list_torrents(&self) -> Vec<String>;
    /// Returns current memory and piece-cache diagnostics.
    async fn memory_diagnostics(&self) -> BackendMemoryDiagnostics;
    /// Updates the global seeding policy.
    fn set_seeding_enabled(&self, _policy: SeedingPolicy) {}
}

/// Per-torrent handle abstraction used by [`crate::engine::Engine`].
#[async_trait::async_trait]
pub trait TorrentHandle: Send + Sync + Clone {
    /// Returns the lowercase hex info hash of this torrent.
    fn info_hash(&self) -> String;
    /// Returns the torrent display name, if metadata has resolved.
    fn name(&self) -> Option<String>;

    /// Builds a snapshot of torrent and file statistics.
    async fn stats(&self) -> EngineStats;
    /// Appends `trackers` to the torrent.
    async fn add_trackers(&self, trackers: Vec<String>) -> Result<()>;
    /// Cheap check for whether the torrent has finished downloading its wanted
    /// data. Unlike `stats()`, this must not rebuild the full statistics or walk
    /// every piece -- it is called on the hot stream-start path. Defaults to
    /// `false` (treat as still needing the swarm) for backends that cannot tell.
    async fn is_finished(&self) -> bool {
        false
    }
    /// Whether this handle owns file selection, resume, and idle-pause
    /// lifecycle internally.
    fn manages_playback_lifecycle(&self) -> bool {
        false
    }
    /// Record HLS activity without forcing shared backends to implement a
    /// libtorrent-specific lease controller.
    async fn refresh_hls_activity(&self, _file_idx: usize, _source: &'static str) -> Result<()> {
        Ok(())
    }
    /// End HLS activity immediately. Libtorrent overrides this to cancel the
    /// selected generation and confirm a normal torrent pause.
    async fn end_hls_activity(&self, _file_idx: usize, _reason: &'static str) -> Result<()> {
        Ok(())
    }
    /// Cheap per-file completion check used to avoid probing sparse local files.
    async fn is_file_complete(&self, _file_idx: usize) -> bool {
        false
    }
    /// Resume torrent activity after an idle pause.
    async fn resume_torrent(&self) -> Result<()> {
        Ok(())
    }
    /// Pause torrent activity when no stream is currently using it.
    async fn pause_torrent(&self) -> Result<()> {
        Ok(())
    }
    /// Throttle (or restore) the torrent's upload rate to control seeding
    /// WITHOUT disconnecting peers. Pausing a torrent disconnects every peer,
    /// and after a long idle the swarm cannot be reliably re-acquired (tracker
    /// min-announce-intervals reject the reannounce and the DHT routing table
    /// decays), which stalls the next episode's download indefinitely. Clamping
    /// upload instead stops seeding while keeping the torrent connected, so a
    /// newly-requested file downloads immediately from the existing peers.
    /// `true` = clamp upload to a trickle; `false` = restore unlimited upload.
    async fn set_upload_throttled(&self, _throttle: UploadThrottle) -> Result<()> {
        Ok(())
    }
    /// Keep a file minimally wanted so it continues downloading in the
    /// background while higher-priority playback windows serve the current read.
    async fn keep_file_downloading(&self, _file_idx: usize) -> Result<()> {
        Ok(())
    }
    /// Reconcile wanted files for multi-file torrents. Backends that cannot
    /// apply per-file priorities may leave this as a no-op.
    async fn reconcile_file_priorities(&self, _plan: TorrentFilePriorityPlan) -> Result<()> {
        Ok(())
    }
    /// Opens an async stream reader for `file_idx` starting at `start_offset`.
    async fn get_file_reader(
        &self,
        file_idx: usize,
        start_offset: u64,
        priority: u8,
        bitrate: Option<u64>,
        intent: priorities::PlaybackIntent,
    ) -> Result<Box<dyn FileStreamTrait>>;
    /// Returns metadata for all files in the torrent.
    async fn get_files(&self) -> Vec<BackendFileInfo>;
    /// Returns the number of files in the torrent.
    async fn file_count(&self) -> usize {
        self.get_files().await.len()
    }
    /// Get the local filesystem path for a file (for probing without HTTP loopback)
    async fn get_file_path(&self, file_idx: usize) -> Option<String>;
    /// Prepare a file for streaming by setting its priority and waiting for initial pieces.
    /// This should be called BEFORE probing the file with `ffprobe`.
    /// Returns `Ok(())` when initial pieces are available, or `Err` on timeout.
    async fn prepare_file_for_streaming(&self, file_idx: usize) -> Result<()>;
    /// Clear streaming state for a file (set priority to 0, clear piece deadlines).
    /// Called when switching to a different file to ensure exclusive downloading.
    async fn clear_file_streaming(&self, file_idx: usize) -> Result<()>;
    /// Wait until the first piece needed for the requested offset is readable.
    async fn wait_for_piece_ready(
        &self,
        file_idx: usize,
        offset: u64,
        timeout: Duration,
        intent: priorities::PlaybackIntent,
    ) -> Result<PieceReadiness>;
}

/// Desired file-priority state across a multi-file torrent.
#[derive(Debug, Clone)]
pub struct TorrentFilePriorityPlan {
    /// Currently active file index, if any.
    pub active_file: Option<usize>,
    /// Optional hot-file read-ahead plan.
    pub hot_file: Option<HotFilePriorityPlan>,
    /// Monotonic generation counter to discard stale plans.
    pub generation: u64,
    /// Diagnostic reason for the priority update.
    pub reason: &'static str,
}

/// Read-ahead priority plan for the currently streaming file.
#[derive(Debug, Clone)]
pub struct HotFilePriorityPlan {
    /// Target file index.
    pub file_idx: usize,
    /// Byte offset where playback or seeking is occurring.
    pub start_offset: u64,
    /// Requested priority level.
    pub priority: u8,
    /// Playback intent driving window sizing.
    pub intent: PlaybackIntent,
    /// Estimated media bitrate in bytes per second, if known.
    pub bitrate_bytes_per_sec: Option<u64>,
}

/// Diagnostic result from waiting for a piece to become readable.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PieceReadiness {
    /// Whether the target piece is ready to read.
    pub ready: bool,
    /// Piece index checked.
    pub piece: i32,
    /// Number of ready pieces in the checked window.
    pub ready_pieces: u32,
    /// Target number of pieces in the checked window.
    pub target_pieces: u32,
    /// Time spent waiting in milliseconds.
    pub elapsed_ms: u64,
    /// Connected peer count when checked.
    pub peers: u64,
    /// Current download rate in bytes per second.
    pub download_rate: u64,
    /// Human-readable status or failure reason.
    pub reason: String,
}

/// Memory and cache usage snapshot for the torrent backend.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct BackendMemoryDiagnostics {
    /// Total bytes held in native storage buffers.
    pub native_storage_bytes: u64,
    /// Total pieces held in native storage buffers.
    pub native_storage_pieces: u64,
    /// Cumulative bytes read from native storage.
    pub native_total_read_bytes: u64,
    /// Cumulative bytes written to native storage.
    pub native_total_write_bytes: u64,
    /// Number of entries in the Rust piece cache.
    pub rust_piece_cache_entries: u64,
    /// Total bytes in the Rust piece cache.
    pub rust_piece_cache_bytes: u64,
    /// Number of piece keys with active waiters.
    pub waiter_keys: u64,
    /// Total active stream wakers.
    pub waiter_wakers: u64,
    /// Per-torrent memory breakdown.
    pub torrents: Vec<TorrentMemoryDiagnostics>,
}

/// Per-torrent native storage memory usage.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct TorrentMemoryDiagnostics {
    /// Torrent info hash.
    pub info_hash: String,
    /// Bytes held in native storage for this torrent.
    pub native_storage_bytes: u64,
    /// Pieces held in native storage for this torrent.
    pub native_storage_pieces: u64,
}

/// Basic file entry returned by [`TorrentHandle::get_files`].
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BackendFileInfo {
    /// Relative path or filename inside the torrent.
    pub name: String,
    /// File length in bytes.
    pub length: u64,
}

/// Per-peer transfer statistics.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PeerStat {
    /// Peer IP address.
    pub ip: String,
    /// Download rate from this peer in bytes per second.
    pub down_speed: f64,
    /// Upload rate to this peer in bytes per second.
    pub up_speed: f64,
    /// Computed peer quality rank score.
    pub rank_score: f64,
}

/// Subtitle file or embedded track discovered for a torrent.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SubtitleTrack {
    /// Track identifier (`1000 + stream_idx` for embedded tracks).
    pub id: usize,
    /// Display name or filename.
    pub name: String,
    /// File size in bytes (`0` for embedded tracks).
    pub size: u64,
}

/// Stremio-compatible per-file statistics entry.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsFile {
    /// File display name.
    pub name: String,
    /// Relative path inside the torrent.
    pub path: String,
    /// File length in bytes.
    pub length: u64,
    /// Byte offset of this file within the torrent.
    pub offset: u64,
    /// Verified downloaded bytes for this file.
    pub downloaded: u64,
    /// Progress 0.0 to 1.0 (from C++ `file_progress`)
    pub progress: f64,
}

/// Legacy growler throttling options.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub struct Growler {
    /// Flood interval.
    pub flood: u64,
    /// Optional pulse interval.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pulse: Option<u64>,
}

/// Peer discovery limits and sources.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerSearch {
    /// Maximum peers to track.
    pub max: u64,
    /// Minimum target peer count.
    pub min: u64,
    /// Tracker/DHT source URLs.
    pub sources: Vec<String>,
}

impl Default for PeerSearch {
    fn default() -> Self {
        Self {
            max: 200,
            min: 40,
            sources: Vec::new(),
        }
    }
}

/// Swarm connection capping options.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub struct SwarmCap {
    /// Optional maximum download speed cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_speed: Option<f64>,
    /// Optional minimum peer threshold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_peers: Option<u64>,
}

/// Torrent speed profile settings from frontend (stremio-web)
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentSpeedProfile {
    /// Hard limit on download speed (bytes/sec)
    pub bt_download_speed_hard_limit: f64,
    /// Soft limit on download speed (bytes/sec)
    pub bt_download_speed_soft_limit: f64,
    /// Handshake timeout (ms)
    pub bt_handshake_timeout: u64,
    /// Maximum connections
    pub bt_max_connections: u64,
    /// Minimum peers for stable
    pub bt_min_peers_for_stable: u64,
    /// Request timeout (ms)
    pub bt_request_timeout: u64,
}

/// Default maximum total connections across the session.
pub const DEFAULT_BT_MAX_CONNECTIONS: u64 = 800;
/// Legacy sentinel value representing unlimited connections.
pub const LEGACY_UNLIMITED_BT_MAX_CONNECTIONS: u64 = 65535;
/// Upper bound applied to normalized total connections.
pub const MAX_EFFECTIVE_BT_CONNECTIONS: u64 = 1200;
/// Lower bound applied to normalized total connections.
pub const MIN_EFFECTIVE_BT_CONNECTIONS: u64 = 80;

impl TorrentSpeedProfile {
    /// Computes `(total_limit, per_torrent_limit, was_clamped)` from configured connection limits.
    pub fn effective_connection_limits(&self) -> (i32, i32, bool) {
        let requested = self.bt_max_connections;
        let normalized = if requested == 0 || requested >= LEGACY_UNLIMITED_BT_MAX_CONNECTIONS {
            DEFAULT_BT_MAX_CONNECTIONS
        } else {
            requested.clamp(MIN_EFFECTIVE_BT_CONNECTIONS, MAX_EFFECTIVE_BT_CONNECTIONS)
        };

        let per_torrent = (normalized / 4).clamp(40, 200).min(normalized).max(1);

        (
            i32::try_from(normalized).unwrap_or(i32::MAX),
            i32::try_from(per_torrent).unwrap_or(i32::MAX),
            normalized != requested,
        )
    }
}

impl Default for TorrentSpeedProfile {
    fn default() -> Self {
        Self {
            bt_download_speed_hard_limit: 0.0, // 0 = unlimited
            bt_download_speed_soft_limit: 0.0, // 0 = unlimited
            bt_handshake_timeout: 20000,       // 20s - faster failure for dead peers
            bt_max_connections: DEFAULT_BT_MAX_CONNECTIONS,
            bt_min_peers_for_stable: 5, // Lower barrier to entry
            bt_request_timeout: 10000,  // 10s
        }
    }
}

/// Protocol encryption mode for `libtorrent` peer connections.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub enum TorrentEncryptionMode {
    /// Allow encrypted or plaintext connections.
    #[default]
    Allow,
    /// Require encrypted peer connections.
    Require,
    /// Disable protocol encryption.
    Disable,
}

impl TorrentEncryptionMode {
    /// Maps this mode to the native `libtorrent` integer enum code.
    pub fn as_libtorrent_code(self) -> i32 {
        match self {
            Self::Allow => 0,
            Self::Require => 1,
            Self::Disable => 2,
        }
    }
}

/// Proxy protocol type for `libtorrent` outbound traffic.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub enum TorrentProxyType {
    /// No proxy.
    #[default]
    None,
    /// `SOCKS4` proxy.
    Socks4,
    /// `SOCKS5` proxy without authentication.
    Socks5,
    /// `SOCKS5` proxy with username/password authentication.
    Socks5Password,
    /// `HTTP` proxy without authentication.
    Http,
    /// `HTTP` proxy with username/password authentication.
    HttpPassword,
}

impl TorrentProxyType {
    /// Maps this proxy type to the native `libtorrent` integer enum code.
    pub fn as_libtorrent_code(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Socks4 => 1,
            Self::Socks5 => 2,
            Self::Socks5Password => 3,
            Self::Http => 4,
            Self::HttpPassword => 5,
        }
    }
}

/// Privacy, discovery, proxy, and SSRF protection settings for the torrent session.
#[expect(
    clippy::struct_excessive_bools,
    reason = "Matches upstream Stremio torrent privacy settings schema"
)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentPrivacyConfig {
    /// Enable Distributed Hash Table (`DHT`) peer discovery.
    pub bt_enable_dht: bool,
    /// Enable Peer Exchange (`PEX`).
    pub bt_enable_pex: bool,
    /// Enable Local Service Discovery (`LSD`).
    pub bt_enable_lsd: bool,
    /// Peer protocol encryption policy.
    pub bt_encryption_mode: TorrentEncryptionMode,
    /// Enable `libtorrent` anonymous mode.
    pub bt_anonymous_mode: bool,
    /// Allow multiple peer connections from the same IP.
    pub bt_allow_multiple_connections_per_ip: bool,
    /// Comma-separated listen interface bindings.
    pub bt_listen_interfaces: String,
    /// Comma-separated outgoing interface bindings.
    pub bt_outgoing_interfaces: String,
    /// Starting outgoing port (`0` for OS-assigned).
    pub bt_outgoing_port: u16,
    /// Number of sequential outgoing ports to try.
    pub bt_num_outgoing_ports: u16,
    /// Outbound proxy type.
    pub bt_proxy_type: TorrentProxyType,
    /// Proxy hostname or IP.
    pub bt_proxy_host: String,
    /// Proxy port.
    pub bt_proxy_port: u16,
    /// Proxy authentication username.
    pub bt_proxy_username: String,
    /// Proxy authentication password.
    pub bt_proxy_password: String,
    /// Resolve hostnames through the proxy.
    pub bt_proxy_hostnames: bool,
    /// Route peer connections through the proxy.
    pub bt_proxy_peer_connections: bool,
    /// Route tracker connections through the proxy.
    pub bt_proxy_tracker_connections: bool,
    /// Send `Host` header in HTTP proxy `CONNECT` requests.
    pub bt_proxy_send_host_in_connect: bool,
    /// Validate HTTPS tracker TLS certificates.
    pub bt_validate_https_trackers: bool,
    /// Enable SSRF mitigation for tracker URLs.
    pub bt_ssrf_mitigation: bool,
}

impl Default for TorrentPrivacyConfig {
    fn default() -> Self {
        Self {
            bt_enable_dht: true,
            bt_enable_pex: true,
            bt_enable_lsd: true,
            bt_encryption_mode: TorrentEncryptionMode::default(),
            bt_anonymous_mode: false,
            bt_allow_multiple_connections_per_ip: false,
            bt_listen_interfaces: "0.0.0.0:42000-42010,[::]:42000-42010".to_string(),
            bt_outgoing_interfaces: String::new(),
            bt_outgoing_port: 0,
            bt_num_outgoing_ports: 0,
            bt_proxy_type: TorrentProxyType::default(),
            bt_proxy_host: String::new(),
            bt_proxy_port: 0,
            bt_proxy_username: String::new(),
            bt_proxy_password: String::new(),
            bt_proxy_hostnames: true,
            bt_proxy_peer_connections: false,
            bt_proxy_tracker_connections: true,
            bt_proxy_send_host_in_connect: false,
            bt_validate_https_trackers: true,
            bt_ssrf_mitigation: true,
        }
    }
}

/// Top-level configuration passed to the torrent backend.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct BackendConfig {
    /// Piece and disk cache settings.
    pub cache: priorities::EngineCacheConfig,
    /// Legacy growler throttling options.
    pub growler: Growler,
    /// Peer discovery limits.
    pub peer_search: PeerSearch,
    /// Swarm cap options.
    pub swarm_cap: SwarmCap,
    /// Speed and connection limits.
    pub speed_profile: TorrentSpeedProfile,
    /// Privacy and proxy configuration.
    pub privacy: TorrentPrivacyConfig,
}

/// Legacy options block included in [`EngineStats`].
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsOptions {
    /// Optional connection limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connections: Option<u64>,
    /// Whether DHT is enabled.
    pub dht: bool,
    /// Growler settings.
    pub growler: Growler,
    /// Optional handshake timeout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handshake_timeout: Option<u64>,
    /// Backing download directory path.
    pub path: String,
    /// Peer search configuration.
    pub peer_search: PeerSearch,
    /// Swarm cap configuration.
    pub swarm_cap: SwarmCap,
    /// Optional request timeout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    /// Whether trackers are enabled.
    pub tracker: bool,
    /// Whether storage is virtual/in-memory.
    pub r#virtual: bool,
}

/// Tracker/peer source statistics entry.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// ISO timestamp of the last announce.
    pub last_started: String,
    /// Total peers returned by this source.
    pub num_found: u64,
    /// Unique peers contributed by this source.
    pub num_found_uniq: u64,
    /// Number of announce requests sent.
    pub num_requests: u64,
    /// Tracker or source URL.
    pub url: String,
}

/// Stremio-compatible torrent engine statistics snapshot.
#[expect(
    clippy::struct_excessive_bools,
    reason = "Matches upstream Stremio engine stats JSON schema"
)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStats {
    /// Torrent display name.
    pub name: String,
    /// Lowercase hex info hash.
    pub info_hash: String,
    /// Per-file progress entries.
    pub files: Vec<StatsFile>,
    /// Peer discovery source stats.
    pub sources: Vec<Source>,
    /// Effective engine options.
    pub opts: StatsOptions,
    /// Current download rate in bytes per second.
    pub download_speed: f64,
    /// Current upload rate in bytes per second.
    pub upload_speed: f64,
    /// Total verified downloaded bytes.
    pub downloaded: u64,
    /// Total uploaded bytes.
    pub uploaded: u64,
    /// Number of unchoked peers.
    pub unchoked: u64,
    /// Number of connected peers.
    pub peers: u64,
    /// Number of queued peer requests.
    pub queued: u64,
    /// Number of unique peers seen.
    pub unique: u64,
    /// Total connection attempts.
    pub connection_tries: u64,
    /// Whether peer discovery is actively running.
    pub peer_search_running: bool,
    /// Byte length of the currently streaming file.
    pub stream_len: u64,
    /// Name of the currently streaming file.
    pub stream_name: String,
    /// Download progress (`0.0..=1.0`) of the currently streaming file.
    pub stream_progress: f64,
    /// Active swarm connections.
    pub swarm_connections: u64,
    /// Whether the torrent is currently paused.
    pub swarm_paused: bool,
    /// Total known swarm size.
    pub swarm_size: u64,
    /// All wanted pieces are downloaded (libtorrent `is_finished`). A finished
    /// torrent is only seeding and can be paused; an unfinished one still needs
    /// the swarm to download data or fetch metadata.
    pub is_finished: bool,
    /// Torrent metadata is available (false for a freshly added magnet that is
    /// still resolving its info dictionary).
    pub has_metadata: bool,
}
