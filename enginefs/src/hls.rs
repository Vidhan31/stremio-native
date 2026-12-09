use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::LazyLock;
use std::task::Poll;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;

static RE_DURATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Duration: (\d{2}):(\d{2}):(\d{2}(\.\d+)?)").expect("valid regex")
});
static RE_INPUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Input #0, ([^,]+),").expect("valid regex"));
static RE_STREAM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Stream #\d+:(\d+)(?:\(([^)]+)\))?: (Video|Audio): ([^,]+)").expect("valid regex")
});
static RE_DIM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{3,4})x(\d{3,4})").expect("valid regex"));
static RE_FPS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+(\.\d+)?) fps").expect("valid regex"));
static RE_BITRATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+) kb/s").expect("valid regex"));
static RE_CHANNELS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+)\s+channels?").expect("valid regex"));

use crate::backend::SubtitleTrack;
use crate::hwaccel::HwAccelConfig;

// HLS config optimized for browser playback
// Native clients use direct streaming, so HLS is browser-only
/// HLS transcoding and playlist generation configuration.
#[derive(Debug, Clone)]
pub struct TranscodeConfig {
    /// Target segment duration in seconds (typically `4.0`).
    pub segment_duration: f64,
    /// Target video bitrate string (e.g., `"15M"`).
    pub video_bitrate: String,
    /// Target audio bitrate string (e.g., `"256k"`).
    pub audio_bitrate: String,
    /// Keyframe interval in frames.
    pub gop_frames: u32,
    /// Selected hardware acceleration configuration, if any.
    pub hwaccel: Option<HwAccelConfig>,
    /// Whether the input video uses 10-bit/12-bit color depth.
    pub is_high_bit_depth: bool,
}

impl Default for TranscodeConfig {
    fn default() -> Self {
        Self {
            segment_duration: 4.0,
            video_bitrate: "15M".to_string(),
            audio_bitrate: "256k".to_string(),
            gop_frames: 96,
            hwaccel: None, // Will be set based on transcode_profile
            is_high_bit_depth: false,
        }
    }
}

impl TranscodeConfig {
    /// Browser-optimized HLS config for maximum compatibility and quality
    pub fn browser() -> Self {
        Self::default()
    }

    /// Create config with hardware acceleration based on available encoders and `transcode_profile`
    pub fn with_hwaccel(available_hwaccels: &[String], transcode_profile: Option<&str>) -> Self {
        let hwaccel = HwAccelConfig::from_transcode_profile(available_hwaccels, transcode_profile);
        tracing::info!(
            "Using video encoder: {} (hardware: {})",
            hwaccel.name(),
            hwaccel.is_hardware()
        );
        Self {
            hwaccel: Some(hwaccel),
            ..Self::default()
        }
    }

    /// Returns `true` if a hardware video encoder is configured.
    pub fn uses_hardware_encoder(&self) -> bool {
        self.hwaccel
            .as_ref()
            .is_some_and(super::hwaccel::HwAccelConfig::is_hardware)
    }

    /// Switches this configuration to the software `libx264` fallback encoder.
    pub fn force_software_encoder(&mut self, reason: &str) {
        if let Some(hw) = self.hwaccel.as_ref()
            && hw.is_hardware()
        {
            tracing::warn!(
                encoder = %hw.encoder,
                reason = %reason,
                "Falling back to software HLS encoder"
            );
        }
        self.hwaccel = Some(HwAccelConfig::software());
        self.video_bitrate = "8M".to_string();
    }
}

/// Elementary stream metadata parsed from `ffmpeg` probe output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoStream {
    /// Zero-based stream index within the container.
    pub index: usize,
    /// Stream type (`"video"` or `"audio"`).
    pub codec_type: String,
    /// Codec name (e.g., `"h264"`, `"aac"`).
    pub codec_name: String,
    /// Video width in pixels.
    pub width: Option<u32>,
    /// Video height in pixels.
    pub height: Option<u32>,
    /// Audio channel count.
    pub channels: Option<u8>,
    /// Stream bitrate in bits per second.
    pub bitrate: Option<u64>,
    /// Frame rate in frames per second.
    pub fps: Option<f64>,
    /// ISO language tag, if present.
    pub lang: Option<String>,
    /// Whether this stream is marked as default.
    pub is_default: bool,
    /// Codec profile name, if detected.
    pub profile: Option<String>,
    /// Pixel format name, if detected.
    #[serde(default)]
    pub pix_fmt: Option<String>,
}

/// Media container and stream summary produced by [`HlsEngine::probe_video`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    /// Total media duration in seconds.
    pub duration: f64,
    /// Detected container format name.
    pub container: String,
    /// Discovered video and audio streams.
    pub streams: Vec<VideoStream>,
}

impl VideoStream {
    /// Returns `true` if this video stream uses a 10-bit or 12-bit format/profile.
    pub fn is_high_bit_depth_video(&self) -> bool {
        if self.codec_type != "video" {
            return false;
        }

        self.profile
            .as_deref()
            .is_some_and(text_mentions_high_bit_depth)
            || self
                .pix_fmt
                .as_deref()
                .is_some_and(text_mentions_high_bit_depth)
    }
}

impl ProbeResult {
    /// Returns `true` if any discovered video stream is high bit depth.
    pub fn has_high_bit_depth_video(&self) -> bool {
        self.streams
            .iter()
            .any(VideoStream::is_high_bit_depth_video)
    }

    /// Returns `true` if the probe found valid duration and at least one media stream.
    pub fn is_hls_ready(&self) -> bool {
        self.duration.is_finite()
            && self.duration > 0.0
            && self
                .streams
                .iter()
                .any(|stream| stream.codec_type == "video" || stream.codec_type == "audio")
    }
}

/// HLS media prober, playlist generator, and `ffmpeg` segment transcoder.
#[derive(Debug, Clone)]
pub struct HlsEngine;

/// Guarded `ffmpeg` child process that kills the process on drop.
#[derive(Debug)]
pub struct TranscodeProcess {
    /// Underlying `tokio::process::Child` handle.
    pub inner: tokio::process::Child,
}

impl Drop for TranscodeProcess {
    fn drop(&mut self) {
        // Kill the ffmpeg process when the handle is dropped
        let _ = self.inner.start_kill();
        tracing::debug!("TranscodeProcess dropped, killed ffmpeg process");
    }
}

impl TranscodeProcess {
    /// Waits for the underlying `ffmpeg` process to exit.
    ///
    /// # Errors
    ///
    /// Returns an `std::io::Error` if waiting on the child process fails.
    pub async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.inner.wait().await
    }
}

/// Async byte stream reading stdout from a [`TranscodeProcess`].
#[derive(Debug)]
pub struct TranscodeStream {
    _process: TranscodeProcess,
    stdout: tokio::process::ChildStdout,
}

impl TranscodeStream {
    /// Wraps `process` and takes ownership of its piped stdout.
    pub fn new(mut process: TranscodeProcess) -> Option<Self> {
        let stdout = process.inner.stdout.take()?;
        Some(Self {
            _process: process,
            stdout,
        })
    }
}

impl AsyncRead for TranscodeStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl HlsEngine {
    /// Probes `file_path` with `ffmpeg` using progressive startup budgets.
    ///
    /// # Errors
    ///
    /// Returns an error if spawning `ffmpeg` or reading its output fails.
    pub async fn probe_video(file_path: &str) -> Result<ProbeResult> {
        // Start with a tiny probe budget so startup can happen quickly, then retry only
        // when the first pass does not reveal enough metadata.
        let attempts = [
            (750_000u64, 512_000u64),
            (2_000_000u64, 2_000_000u64),
            (5_000_000u64, 5_000_000u64),
        ];

        for (attempt_idx, (analyzeduration, probesize)) in attempts.iter().copied().enumerate() {
            let probe =
                Self::probe_video_with_limits(file_path, analyzeduration, probesize).await?;
            let has_streams = !probe.streams.is_empty();
            let knows_container = probe.container != "unknown";
            if has_streams && knows_container {
                tracing::info!(
                    "probe_video: resolved media info on attempt {} (analyzeduration={}, probesize={})",
                    attempt_idx + 1,
                    analyzeduration,
                    probesize
                );
                return Ok(probe);
            }
            tracing::debug!(
                "probe_video: escalating probe budget after attempt {} (streams={}, container={})",
                attempt_idx + 1,
                probe.streams.len(),
                probe.container
            );
        }

        Self::probe_video_with_limits(file_path, 5_000_000, 5_000_000).await
    }

    async fn probe_video_with_limits(
        file_path: &str,
        analyzeduration: u64,
        probesize: u64,
    ) -> Result<ProbeResult> {
        let mut cmd = Command::new("ffmpeg");
        cmd.kill_on_drop(true);
        cmd.arg("-analyzeduration").arg(analyzeduration.to_string());
        cmd.arg("-probesize").arg(probesize.to_string());
        cmd.arg("-i").arg(file_path);
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::piped());

        tracing::debug!(
            "Spawning ffmpeg probe command with analyzeduration={} probesize={} path={}",
            analyzeduration,
            probesize,
            file_path
        );
        let mut child = cmd.spawn().context("Failed to spawn ffmpeg")?;
        let stderr = child.stderr.take().context("Failed to capture stderr")?;
        let mut reader = BufReader::new(stderr).lines();

        let mut duration = 0.0;
        let mut container = "unknown".to_string();
        let mut streams = Vec::new();

        while let Ok(Some(line)) = reader.next_line().await {
            let line = line.trim();

            if let Some(caps) = RE_INPUT.captures(line)
                && let Some(formats) = caps.get(1)
            {
                let fmts = formats.as_str().to_lowercase();
                if fmts.contains("mp4") {
                    container = "mp4".to_string();
                } else if fmts.contains("matroska") {
                    container = "matroska".to_string();
                } else {
                    container = fmts.split(',').next().unwrap_or("unknown").to_string();
                }
            }

            if let Some(caps) = RE_DURATION.captures(line) {
                let h: f64 = caps[1].parse().unwrap_or(0.0);
                let m: f64 = caps[2].parse().unwrap_or(0.0);
                let s: f64 = caps[3].parse().unwrap_or(0.0);
                duration = h * 3600.0 + m * 60.0 + s;
            }

            if let Some(caps) = RE_STREAM.captures(line) {
                let index: usize = caps[1].parse().unwrap_or(0);
                let lang = caps.get(2).map(|m| m.as_str().to_string());
                let type_str = caps[3].to_lowercase();
                let raw_codec_desc = caps[4].to_string();
                let codec_name = raw_codec_desc
                    .split_whitespace()
                    .next()
                    .unwrap_or("unknown")
                    .to_lowercase();

                let profile = if let Some(start) = raw_codec_desc.find('(') {
                    if let Some(end) = raw_codec_desc.find(')') {
                        if start < end {
                            Some(raw_codec_desc[start + 1..end].to_string())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };

                let width = RE_DIM.captures(line).and_then(|c| c[1].parse().ok());
                let height = RE_DIM.captures(line).and_then(|c| c[2].parse().ok());
                let fps = RE_FPS.captures(line).and_then(|c| c[1].parse().ok());
                let channels = parse_audio_channels(line, &RE_CHANNELS);
                let pix_fmt = if type_str == "video" {
                    parse_video_pixel_format(line)
                } else {
                    None
                };
                let bitrate = RE_BITRATE
                    .captures(line)
                    .and_then(|c| c[1].parse().ok().map(|kb: u64| kb * 1000));

                streams.push(VideoStream {
                    index,
                    codec_type: type_str,
                    codec_name,
                    width,
                    height,
                    channels,
                    bitrate,
                    fps,
                    lang,
                    is_default: line.contains("(default)"),
                    profile,
                    pix_fmt,
                });
            }
        }

        let status = child.wait().await;
        tracing::debug!("ffmpeg probe finished with status: {:?}", status);

        Ok(ProbeResult {
            duration,
            container,
            streams,
        })
    }

    /// Splits `duration` (in seconds) into `(start, segment_duration)` pairs.
    pub fn get_segments(duration: f64) -> Vec<(f64, f64)> {
        // Longer segments (4.0s) reduce overhead and improve stability
        // Matched HLS V2 implementation
        let segment_duration = 4.0;
        let count = if duration.is_finite() && duration > 0.0 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::as_conversions,
                reason = "Media duration segment count fits in u32"
            )]
            let n = (duration / segment_duration).ceil() as u32;
            n
        } else {
            0
        };
        let mut segments = Vec::new();
        for i in 0..count {
            let start = f64::from(i) * segment_duration;
            let dur = if start + segment_duration > duration {
                duration - start
            } else {
                segment_duration
            };
            segments.push((start, dur));
        }
        segments
    }

    /// Generates the HLS master playlist for the probed streams and subtitles.
    pub fn get_master_playlist(
        probe: &ProbeResult,
        info_hash: &str,
        file_idx: usize,
        base_url: &str,
        query_str: &str,
        subtitle_tracks: &[SubtitleTrack],
    ) -> String {
        let config = TranscodeConfig::browser();
        let subs_group_id = "subs";
        let audio_group_id = "audio";

        let mut alternatives = Vec::new();

        for (i, sub) in subtitle_tracks.iter().enumerate() {
            alternatives.push(m3u8_rs::AlternativeMedia {
                media_type: m3u8_rs::AlternativeMediaType::Subtitles,
                // Uses the existing VTT endpoint: /{infoHash}/{fileIdx}/subtitles.vtt
                // using sub.id as the subtitle file_idx.
                uri: Some(format!(
                    "{base_url}/{info_hash}/{sub_id}/subtitles.vtt?{query_str}",
                    sub_id = sub.id
                )),
                group_id: subs_group_id.to_string(),
                language: Some("und".to_string()), // SubtitleTrack does not carry lang yet
                name: sub.name.clone(),
                default: i == 0,
                autoselect: true, // Always autoselect to ensure players expose subtitle tracks
                ..Default::default()
            });
        }

        let audio_streams: Vec<&VideoStream> = probe
            .streams
            .iter()
            .filter(|s| s.codec_type == "audio")
            .collect();

        for (i, audio) in audio_streams.iter().enumerate() {
            let lang = audio.lang.as_deref().unwrap_or("und");
            let name = audio
                .lang
                .clone()
                .unwrap_or_else(|| format!("Audio {}", i + 1));
            let is_default = i == 0 || audio.is_default;

            // Use global stream index (audio.index) in URL for robustness
            alternatives.push(m3u8_rs::AlternativeMedia {
                media_type: m3u8_rs::AlternativeMediaType::Audio,
                uri: Some(format!(
                    "{base_url}/hlsv2/{info_hash}/{file_idx}/audio-{audio_idx}.m3u8?{query_str}",
                    audio_idx = audio.index
                )),
                group_id: audio_group_id.to_string(),
                language: Some(lang.to_string()),
                name,
                default: is_default,
                autoselect: is_default,
                ..Default::default()
            });
        }

        let bandwidth = if config.video_bitrate.ends_with('M') {
            config
                .video_bitrate
                .trim_end_matches('M')
                .parse::<u64>()
                .unwrap_or(12)
                * 1_000_000
        } else {
            12_000_000
        };

        let variants = vec![m3u8_rs::VariantStream {
            uri: format!("{base_url}/hlsv2/{info_hash}/{file_idx}/stream-0.m3u8?{query_str}"),
            bandwidth,
            codecs: Some("avc1.640028,mp4a.40.2".to_string()), // High Profile Level 4.0
            audio: (!audio_streams.is_empty()).then(|| audio_group_id.to_string()),
            subtitles: (!subtitle_tracks.is_empty()).then(|| subs_group_id.to_string()),
            ..Default::default()
        }];

        let playlist = m3u8_rs::Playlist::MasterPlaylist(m3u8_rs::MasterPlaylist {
            version: Some(4),
            alternatives,
            variants,
            ..Default::default()
        });

        render_playlist(&playlist)
    }

    /// Generates a VOD HLS media playlist for a video or audio track.
    pub fn get_stream_playlist(
        probe: &ProbeResult,
        _stream_idx: usize,
        segment_base_url: &str,
        audio_track_idx: Option<usize>,
        query_str: &str,
    ) -> String {
        let segments = Self::get_segments(probe.duration);

        let media_playlist = if segments.is_empty() {
            // Keep the media playlist reloadable while torrent metadata is still
            // arriving. An empty VOD playlist with ENDLIST makes clients stop.
            m3u8_rs::MediaPlaylist {
                version: Some(3),
                target_duration: 2,
                ..Default::default()
            }
        } else {
            let max_duration = segments
                .iter()
                .map(|(_, dur)| {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        clippy::as_conversions,
                        reason = "Segment duration is a small non-negative number of seconds"
                    )]
                    let secs = dur.max(0.0).ceil() as u64;
                    secs
                })
                .max()
                .unwrap_or(4);

            let media_segments = segments
                .into_iter()
                .enumerate()
                .map(|(i, (_start, dur))| {
                    let uri = if let Some(audio_idx) = audio_track_idx {
                        format!("{segment_base_url}audio-{audio_idx}-{i}.ts?{query_str}")
                    } else {
                        format!("{segment_base_url}{i}.ts?{query_str}")
                    };
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::as_conversions,
                        reason = "m3u8_rs MediaSegment::duration requires f32"
                    )]
                    let duration = dur as f32;
                    m3u8_rs::MediaSegment {
                        uri,
                        duration,
                        ..Default::default()
                    }
                })
                .collect();

            m3u8_rs::MediaPlaylist {
                version: Some(3),
                target_duration: max_duration,
                playlist_type: Some(m3u8_rs::MediaPlaylistType::Vod),
                segments: media_segments,
                end_list: true,
                ..Default::default()
            }
        };

        render_playlist(&m3u8_rs::Playlist::MediaPlaylist(media_playlist))
    }

    /// Transcodes a video-only HLS V2 segment.
    ///
    /// # Errors
    ///
    /// Returns an error if spawning the `ffmpeg` process fails.
    pub fn transcode_video_segment(
        input_path: &str,
        start: f64,
        duration: f64,
        config: &TranscodeConfig,
    ) -> anyhow::Result<TranscodeProcess> {
        let mut cmd = tokio::process::Command::new("ffmpeg");
        configure_low_impact_ffmpeg(&mut cmd);

        // Reduce FFmpeg verbosity
        cmd.args(["-loglevel", "warning"]);

        // Input flags (Global)
        // +discardcorrupt allows skipping corrupt frames
        // +genpts regenerates presentation timestamps
        cmd.args(["-fflags", "+genpts+discardcorrupt"]);

        // Keep the first segment responsive; the probe path already identifies the streams.
        cmd.args(["-analyzeduration", "2000000", "-probesize", "2000000"]);

        // Hardware acceleration INPUT flags (MUST be before -i)
        // Disable hardware decoding only for native QSV decoding on high-bit-depth streams,
        // as it is prone to driver and format compatibility crashes on Windows.
        // Other methods like d3d11va, cuda, and vaapi are fully compatible and performant.
        let use_hw_decoding = if let Some(ref hw) = config.hwaccel {
            if hw.is_hardware() && config.is_high_bit_depth {
                hw.hwaccel.as_deref() != Some("qsv")
            } else {
                hw.is_hardware()
            }
        } else {
            false
        };

        if use_hw_decoding && let Some(ref hw) = config.hwaccel {
            if let Some(ref accel) = hw.hwaccel {
                cmd.args(["-hwaccel", accel]);
            }
            if let Some(ref device) = hw.device {
                cmd.args(["-hwaccel_device", device]);
            }
        }

        // HYBRID SEEKING APPROACH:
        // 1. Fast input seek to get close (keyframe before target)
        // 2. Output seek to precise position (ensures proper frame decoding)
        // This is much faster than pure output seeking for later segments
        let input_seek_offset = 10.0; // Seek to 10s before target for safety margin
        let input_seek = (start - input_seek_offset).max(0.0);
        let output_seek = start - input_seek;

        // Input seeking (fast, coarse) - BEFORE -i
        if input_seek > 0.0 {
            cmd.arg("-ss").arg(format!("{input_seek:.3}"));
        }

        cmd.arg("-i").arg(input_path);

        // Output seeking (accurate, slower) - AFTER -i
        // This decodes from the input seek point and discards until exact target
        if output_seek > 0.0 {
            cmd.arg("-ss").arg(format!("{output_seek:.3}"));
        }

        // Output timestamp offset - sets segment timestamps correctly
        cmd.arg("-output_ts_offset").arg(format!("{start:.3}"));

        // Duration limit (CRITICAL: prevent transcoding entire file)
        cmd.arg("-t").arg(format!("{duration:.3}"));

        let threads = video_thread_count(config);
        cmd.args(["-threads", &threads]);

        // Metadata cleanup
        cmd.args(["-max_muxing_queue_size", "2048"]);
        cmd.args(["-ignore_unknown"]);
        cmd.args(["-map_metadata", "-1", "-map_chapters", "-1"]);
        cmd.args(["-map", "-0:d?", "-map", "-0:t?"]);

        // Output mapping: video only
        cmd.args(["-map", "0:v:0", "-an", "-sn"]);

        // Video encoding: use hardware acceleration if configured, else software fallback
        configure_video_encoder_args(&mut cmd, config, &threads);

        // Bitrate control (can be scaled here if needed, sticking to config for now)
        let video_bitrate_num = config
            .video_bitrate
            .trim_end_matches('M')
            .parse::<u32>()
            .unwrap_or(15);
        let bufsize = video_bitrate_num * 2;
        cmd.args(["-b:v", &format!("{}", video_bitrate_num * 1_000_000)]);
        cmd.args(["-maxrate", &format!("{}", video_bitrate_num * 1_000_000)]);
        cmd.args(["-bufsize", &format!("{}", bufsize * 1_000_000)]);

        // Output format: MPEG-TS for HLS with copyts to preserve timestamps
        cmd.args(["-mpegts_copyts", "1", "-f", "mpegts", "pipe:1"]);

        tracing::debug!("FFmpeg video command (HLS V2): {:?}", cmd);

        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Failed to spawn ffmpeg for video segment: {cmd:?}"))?;

        // Spawn a task to log stderr in background (for debugging)
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                use tokio::io::AsyncBufReadExt;
                let mut reader = tokio::io::BufReader::new(stderr);
                let mut line = String::new();
                while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
                    if !line.trim().is_empty() {
                        tracing::warn!("FFmpeg video stderr: {}", line.trim());
                    }
                    line.clear();
                }
            });
        }

        Ok(TranscodeProcess { inner: child })
    }

    /// Transcodes an audio-only HLS V2 segment.
    ///
    /// # Errors
    ///
    /// Returns an error if spawning the `ffmpeg` process fails.
    pub fn transcode_audio_segment(
        input_path: &str,
        start: f64,
        duration: f64,
        audio_stream_index: usize,
        config: &TranscodeConfig,
    ) -> anyhow::Result<TranscodeProcess> {
        let mut cmd = tokio::process::Command::new("ffmpeg");
        configure_low_impact_ffmpeg(&mut cmd);

        cmd.args(["-loglevel", "warning"]);

        // Input flags (Global) - match video transcoding approach
        cmd.args(["-fflags", "+genpts+discardcorrupt"]);

        // Audio segments need only a small startup budget once the stream is identified.
        cmd.args(["-analyzeduration", "1000000", "-probesize", "1000000"]);

        // HYBRID SEEKING APPROACH (same as video):
        // 1. Fast input seek to get close
        // 2. Output seek to precise position
        let input_seek_offset = 10.0;
        let input_seek = (start - input_seek_offset).max(0.0);
        let output_seek = start - input_seek;

        // Input seeking (fast, coarse) - BEFORE -i
        if input_seek > 0.0 {
            cmd.arg("-ss").arg(format!("{input_seek:.3}"));
        }

        cmd.arg("-i").arg(input_path);

        // Output seeking (accurate) - AFTER -i
        if output_seek > 0.0 {
            cmd.arg("-ss").arg(format!("{output_seek:.3}"));
        }

        // Output timestamp offset - REQUIRED to match video timestamps
        cmd.arg("-output_ts_offset").arg(format!("{start:.3}"));

        cmd.args(["-threads", "1"]);

        // Duration limit (CRITICAL)
        cmd.arg("-t").arg(format!("{duration:.3}"));

        // Metadata cleanup
        cmd.args(["-max_muxing_queue_size", "2048"]);
        cmd.args(["-ignore_unknown"]);
        cmd.args(["-map_metadata", "-1", "-map_chapters", "-1"]);
        cmd.args(["-map", "-0:d?", "-map", "-0:t?"]);

        // Output mapping: specific audio track by GLOBAL index
        // Use 0:{index} to be precise, instead of a:{index} which is relative to audio streams
        cmd.arg("-map").arg(format!("0:{audio_stream_index}"));
        cmd.args(["-vn", "-sn"]);

        // Audio encoding HLS V2: resample to keep segment timestamps monotonic,
        // then pad short segments to avoid client-side under-runs.
        cmd.args([
            "-c:a",
            "aac",
            "-af",
            "aresample=async=1:first_pts=0,apad",
            "-ac",
            "2",
            "-b:a",
            &config.audio_bitrate,
        ]);

        // Output format: MPEG-TS for HLS
        cmd.args(["-mpegts_copyts", "1", "-f", "mpegts", "pipe:1"]);

        tracing::debug!("FFmpeg audio command (HLS V2): {:?}", cmd);

        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Failed to spawn ffmpeg for audio segment: {cmd:?}"))?;

        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                use tokio::io::AsyncBufReadExt;
                let mut reader = tokio::io::BufReader::new(stderr);
                let mut line = String::new();
                while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
                    if !line.trim().is_empty() {
                        tracing::warn!("FFmpeg audio stderr: {}", line.trim());
                    }
                    line.clear();
                }
            });
        }

        Ok(TranscodeProcess { inner: child })
    }
}

fn configure_low_impact_ffmpeg(cmd: &mut Command) {
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW);
    }
}

fn video_thread_count(config: &TranscodeConfig) -> String {
    if config.uses_hardware_encoder() {
        return "0".to_string();
    }

    let threads = std::thread::available_parallelism()
        .map_or(2, std::num::NonZero::get)
        .saturating_sub(2)
        .clamp(1, 4);
    threads.to_string()
}

fn software_video_filter(pix_fmt: &str) -> String {
    format!("scale=w='min(1920,iw)':h=-2:flags=fast_bilinear,format={pix_fmt}")
}

fn parse_audio_channels(line: &str, re_channels: &Regex) -> Option<u8> {
    let line = line.to_lowercase();
    if line.contains("mono") {
        return Some(1);
    }
    if line.contains("stereo") {
        return Some(2);
    }
    if line.contains("5.1") {
        return Some(6);
    }
    if line.contains("7.1") {
        return Some(8);
    }
    re_channels
        .captures(&line)
        .and_then(|caps| caps.get(1))
        .and_then(|m| m.as_str().parse::<u8>().ok())
}

fn parse_video_pixel_format(line: &str) -> Option<String> {
    let (_, video_desc) = line.split_once("Video:")?;
    let pix_fmt = video_desc.split(',').nth(1)?.trim();
    let pix_fmt = pix_fmt
        .split(['(', ' '])
        .next()
        .unwrap_or(pix_fmt)
        .trim()
        .to_ascii_lowercase();
    (!pix_fmt.is_empty()).then_some(pix_fmt)
}

fn text_mentions_high_bit_depth(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    value.contains("main 10")
        || value.contains("main10")
        || value.contains("high 10")
        || value.contains("high10")
        || value.contains("10 bit")
        || value.contains("10-bit")
        || value.contains("12 bit")
        || value.contains("12-bit")
        || value.contains("p010")
        || value.contains("p016")
        || value.contains("yuv420p10")
        || value.contains("yuv422p10")
        || value.contains("yuv444p10")
        || value.contains("yuv420p12")
        || value.contains("yuv422p12")
        || value.contains("yuv444p12")
}

fn render_playlist(playlist: &m3u8_rs::Playlist) -> String {
    let mut out = Vec::new();
    playlist
        .write_to(&mut out)
        .expect("writing playlist to Vec<u8> is infallible");
    String::from_utf8(out).expect("m3u8-rs writes valid UTF-8")
}

fn configure_video_encoder_args(
    cmd: &mut tokio::process::Command,
    config: &TranscodeConfig,
    threads: &str,
) {
    let is_hw_encoder = config
        .hwaccel
        .as_ref()
        .is_some_and(super::hwaccel::HwAccelConfig::is_hardware);

    if let Some(ref hw) = config.hwaccel {
        cmd.args(["-c:v", &hw.encoder]);
        for arg in &hw.extra_args {
            cmd.arg(arg);
        }

        if hw.is_hardware() {
            if config.is_high_bit_depth {
                let pix_fmt = hw.pix_fmt.as_deref().unwrap_or("nv12");
                cmd.arg("-pix_fmt").arg(pix_fmt);
            } else if let Some(ref pix_fmt) = hw.pix_fmt {
                cmd.arg("-pix_fmt").arg(pix_fmt);
            }
        } else {
            let pix_fmt = hw.pix_fmt.as_deref().unwrap_or("yuv420p");
            let filter = software_video_filter(pix_fmt);
            cmd.arg("-vf").arg(&filter);
            cmd.args(["-profile:v", "high", "-level", "51"]);
            tracing::info!(
                threads = %threads,
                filter = %filter,
                "Configured low-impact software HLS video transcode"
            );
        }
    } else {
        let filter = software_video_filter("yuv420p");
        cmd.arg("-vf").arg(&filter);
        cmd.args([
            "-c:v",
            "libx264",
            "-preset:v",
            "veryfast",
            "-profile:v",
            "high",
            "-tune:v",
            "zerolatency",
            "-level",
            "51",
        ]);
        tracing::info!(
            threads = %threads,
            filter = %filter,
            "Configured low-impact software HLS video transcode"
        );
    }

    let gop = config.gop_frames.to_string();
    if !is_hw_encoder {
        cmd.args(["-sc_threshold", "0"]);
    }
    cmd.args(["-g", &gop, "-keyint_min", &gop]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_stream(profile: Option<&str>, pix_fmt: Option<&str>) -> VideoStream {
        VideoStream {
            index: 0,
            codec_type: "video".to_string(),
            codec_name: "hevc".to_string(),
            width: Some(3840),
            height: Some(2160),
            channels: None,
            bitrate: None,
            fps: Some(23.976),
            lang: None,
            is_default: true,
            profile: profile.map(str::to_string),
            pix_fmt: pix_fmt.map(str::to_string),
        }
    }

    #[test]
    fn parses_ffmpeg_video_pixel_format() {
        let line = "Stream #0:0: Video: hevc (Main 10), yuv420p10le(tv), 3840x2160, 23.98 fps";
        assert_eq!(
            parse_video_pixel_format(line).as_deref(),
            Some("yuv420p10le")
        );
    }

    #[test]
    fn detects_high_bit_depth_from_profile_or_pixel_format() {
        assert!(video_stream(Some("Main 10"), None).is_high_bit_depth_video());
        assert!(video_stream(None, Some("p010le")).is_high_bit_depth_video());
        assert!(!video_stream(Some("High"), Some("yuv420p")).is_high_bit_depth_video());
    }

    #[test]
    fn generates_valid_master_playlist() {
        let probe = ProbeResult {
            duration: 120.0,
            container: "matroska".to_string(),
            streams: vec![
                video_stream(Some("High"), Some("yuv420p")),
                VideoStream {
                    index: 1,
                    codec_type: "audio".to_string(),
                    codec_name: "aac".to_string(),
                    width: None,
                    height: None,
                    channels: Some(2),
                    bitrate: Some(128_000),
                    fps: None,
                    lang: Some("eng".to_string()),
                    is_default: true,
                    profile: None,
                    pix_fmt: None,
                },
            ],
        };
        let subs = vec![SubtitleTrack {
            id: 2,
            name: "English".to_string(),
            size: 1024,
        }];

        let m3u8 = HlsEngine::get_master_playlist(
            &probe,
            "abc123",
            0,
            "http://127.0.0.1:11470",
            "mediaURL=test",
            &subs,
        );

        let parsed = m3u8_rs::parse_master_playlist_res(m3u8.as_bytes())
            .expect("generated master playlist must parse");
        assert_eq!(parsed.version, Some(4));
        assert_eq!(parsed.alternatives.len(), 2);
        assert_eq!(parsed.variants.len(), 1);
        assert_eq!(
            parsed.variants[0].uri,
            "http://127.0.0.1:11470/hlsv2/abc123/0/stream-0.m3u8?mediaURL=test"
        );
    }

    #[test]
    fn generates_valid_stream_playlist() {
        let probe = ProbeResult {
            duration: 10.0,
            container: "matroska".to_string(),
            streams: vec![video_stream(Some("High"), Some("yuv420p"))],
        };

        let m3u8 = HlsEngine::get_stream_playlist(&probe, 0, "/hlsv2/abc/0/", None, "q=1");
        let parsed = m3u8_rs::parse_media_playlist_res(m3u8.as_bytes())
            .expect("generated media playlist must parse");
        assert_eq!(parsed.version, Some(3));
        assert!(parsed.end_list);
        assert_eq!(parsed.playlist_type, Some(m3u8_rs::MediaPlaylistType::Vod));
        assert_ne!(parsed.segments, Vec::<m3u8_rs::MediaSegment>::new());

        let empty_probe = ProbeResult {
            duration: 0.0,
            container: "matroska".to_string(),
            streams: vec![],
        };
        let empty_m3u8 =
            HlsEngine::get_stream_playlist(&empty_probe, 0, "/hlsv2/abc/0/", None, "q=1");
        let parsed_empty = m3u8_rs::parse_media_playlist_res(empty_m3u8.as_bytes())
            .expect("empty reloadable media playlist must parse");
        assert!(!parsed_empty.end_list);
        assert_eq!(parsed_empty.target_duration, 2);
    }
}
