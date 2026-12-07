//! OS-level playback presence: system media controls (SMTC on Windows, MPRIS on
//! Linux, `MediaRemote` on macOS via `souvlaki`) plus a sleep inhibitor
//! (`keepawake`) that holds the machine and display awake while a video plays.
//!
//! Both concerns are driven by the same playback transitions and share one
//! dedicated worker thread. That single thread is deliberate:
//!
//! * `souvlaki::MediaControls` is created and owned in one place for its whole
//!   life, so it never has to cross a thread boundary. SMTC button events are
//!   delivered by `WinRT` on its own thread pool, so no message pump is required
//!   here.
//! * `keepawake` on Windows is `SetThreadExecutionState`, which is *thread
//!   affine*: the wake lock lives on the thread that set it and must be released
//!   on that same thread. A work-stealing async task could drop it on the wrong
//!   thread and leak the lock; a dedicated OS thread makes acquire/release
//!   always land on the same thread.

use std::{
    sync::mpsc::{self, Sender},
    time::Duration,
};

pub use souvlaki::{MediaControlEvent, MediaPosition, SeekDirection};
use souvlaki::{MediaControls, MediaMetadata, MediaPlayback, PlatformConfig};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WakeLockState {
    Held,
    Released,
}

const DISPLAY_NAME: &str = "Stremio Native";
const DBUS_NAME: &str = "stremio_native";
const WAKE_REVERSE_DOMAIN: &str = "com.stremio.native";

/// Handler invoked for every media-key / OS-control event. Runs on the media
/// backend's own thread, so it must be `Send`.
type EventHandler = Box<dyn Fn(MediaControlEvent) + Send + 'static>;

enum Command {
    /// Create the OS controls. `hwnd` is required on Windows and ignored
    /// elsewhere; the window is not known until it has been realized, so this
    /// arrives after construction.
    Attach {
        hwnd: Option<usize>,
    },
    Metadata {
        title: String,
        cover_url: Option<String>,
        /// Next-best cover tried when `cover_url` cannot be fetched or decoded.
        fallback_cover_url: Option<String>,
        duration: Duration,
    },
    CoverDownloaded {
        request_id: u64,
        file_url: String,
    },
    Playback {
        status: PlaybackStatus,
        position: Duration,
    },
    Clear,
    Shutdown,
}

/// Cheap, cloneable handle to the media-session worker. Every method is a
/// non-blocking channel send; if the worker or the OS backend is unavailable the
/// calls are silently dropped.
pub struct MediaSession {
    commands: Sender<Command>,
}

impl_opaque_debug!(MediaSession);

impl MediaSession {
    /// Spawn the worker. `on_event` is called for each OS control event; it is
    /// consumed when the controls are first attached.
    pub fn new(on_event: EventHandler) -> Self {
        let (commands, receiver) = mpsc::channel::<Command>();
        let commands_clone = commands.clone();
        // Capture the Tokio runtime here, on the caller's runtime thread; the
        // worker below runs on a plain OS thread where `tokio::spawn` would panic,
        // so cover preparation is dispatched through this handle instead.
        let runtime = tokio::runtime::Handle::try_current().ok();

        std::thread::Builder::new()
            .name("media-session".to_owned())
            .spawn(move || {
                let mut worker = Worker::new(on_event, commands_clone, runtime);
                while let Ok(command) = receiver.recv() {
                    if matches!(command, Command::Shutdown) {
                        worker.clear();
                        break;
                    }
                    worker.handle(command);
                }
                // Channel closed: drop controls and wake lock on this thread,
                // which detaches SMTC and restores the execution state where it
                // was set.
            })
            .expect("spawn media-session thread");

        Self { commands }
    }

    /// Create the OS controls once the native window exists. Safe to call more
    /// than once; only the first successful attach takes effect.
    pub fn attach(&self, hwnd: Option<usize>) {
        self.send(Command::Attach { hwnd });
    }

    pub fn set_metadata(
        &self,
        title: &str,
        cover_url: Option<&str>,
        fallback_cover_url: Option<&str>,
        duration_secs: i64,
    ) {
        self.send(Command::Metadata {
            title: title.to_owned(),
            cover_url: cover_url.map(str::to_owned),
            fallback_cover_url: fallback_cover_url.map(str::to_owned),
            duration: secs_to_duration(duration_secs),
        });
    }

    pub fn set_playback(&self, status: PlaybackStatus, position_secs: i64) {
        self.send(Command::Playback {
            status,
            position: secs_to_duration(position_secs),
        });
    }

    /// Report that nothing is playing: clears the OS controls and releases the
    /// wake lock.
    pub fn clear(&self) {
        self.send(Command::Clear);
    }

    fn send(&self, command: Command) {
        // A disconnected worker only happens during shutdown; nothing to do.
        let _ = self.commands.send(command);
    }
}

impl Drop for MediaSession {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
    }
}

struct PendingMetadata {
    title: String,
    cover_url: Option<String>,
    fallback_cover_url: Option<String>,
    duration: Duration,
    resolved_cover_url: Option<String>,
}

struct Worker {
    controls: Option<MediaControls>,
    commands: Sender<Command>,
    /// Taken and installed the first time the controls are created.
    pending_handler: Option<EventHandler>,
    /// Runtime used to prepare cover art off this OS thread; `None` if the session
    /// was created outside a Tokio runtime, in which case remote covers are skipped.
    runtime: Option<tokio::runtime::Handle>,
    wake: Option<keepawake::KeepAwake>,
    pending_metadata: Option<PendingMetadata>,
    pending_playback: Option<(PlaybackStatus, Duration)>,
    next_cover_request_id: u64,
    current_cover_request_id: u64,
}

impl Worker {
    fn new(
        on_event: EventHandler,
        commands: Sender<Command>,
        runtime: Option<tokio::runtime::Handle>,
    ) -> Self {
        Self {
            controls: None,
            commands,
            pending_handler: Some(on_event),
            runtime,
            wake: None,
            pending_metadata: None,
            pending_playback: None,
            next_cover_request_id: 0,
            current_cover_request_id: 0,
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Attach { hwnd } => self.attach(hwnd),
            Command::Metadata {
                title,
                cover_url,
                fallback_cover_url,
                duration,
            } => self.set_metadata(title, cover_url, fallback_cover_url, duration),
            Command::CoverDownloaded {
                request_id,
                file_url,
            } => {
                self.handle_cover_downloaded(request_id, &file_url);
            }
            Command::Playback { status, position } => self.set_playback(status, position),
            Command::Clear | Command::Shutdown => self.clear(),
        }
    }

    fn attach(&mut self, hwnd: Option<usize>) {
        if self.controls.is_some() {
            return;
        }
        // Windows SMTC needs the window handle; without it there is nothing to
        // create yet, so wait for a later attach that carries one.
        if cfg!(target_os = "windows") && hwnd.is_none() {
            return;
        }
        let Some(handler) = self.pending_handler.take() else {
            return;
        };

        let config = PlatformConfig {
            display_name: DISPLAY_NAME,
            dbus_name: DBUS_NAME,
            hwnd: hwnd.map(std::ptr::with_exposed_provenance_mut),
        };

        match MediaControls::new(config) {
            Ok(mut controls) => {
                if let Err(error) = controls.attach(handler) {
                    tracing::warn!(%error, "OS media controls could not attach an event handler");
                    // Attach failed: keep the controls anyway (metadata/playback
                    // still display) but the handler is gone; a retry is pointless.
                }
                self.controls = Some(controls);
                tracing::info!("OS media controls attached");
                if let Some(meta) = self.pending_metadata.as_ref() {
                    let title = meta.title.clone();
                    let resolved = meta.resolved_cover_url.clone();
                    let duration = meta.duration;
                    self.apply_metadata(&title, resolved.as_deref(), duration);
                }
                if let Some((status, position)) = self.pending_playback {
                    self.apply_playback(status, position);
                }
            }
            Err(error) => {
                tracing::warn!(%error, "OS media controls are unavailable");
                // Restore the handler so a later attach can retry.
                self.pending_handler = Some(handler);
            }
        }
    }

    fn set_metadata(
        &mut self,
        title: String,
        cover_url: Option<String>,
        fallback_cover_url: Option<String>,
        duration: Duration,
    ) {
        if let Some(pending) = self.pending_metadata.as_ref()
            && pending.title == title
            && pending.cover_url == cover_url
            && pending.fallback_cover_url == fallback_cover_url
            && pending.duration == duration
        {
            return;
        }

        let cover_changed = self.pending_metadata.as_ref().is_none_or(|pending| {
            pending.cover_url != cover_url || pending.fallback_cover_url != fallback_cover_url
        });

        let resolved_cover_url = if cover_changed {
            self.resolve_cover(cover_url.as_deref(), fallback_cover_url.clone())
        } else {
            self.pending_metadata
                .as_ref()
                .and_then(|pending| pending.resolved_cover_url.clone())
        };

        self.apply_metadata(&title, resolved_cover_url.as_deref(), duration);
        self.pending_metadata = Some(PendingMetadata {
            title,
            cover_url,
            fallback_cover_url,
            duration,
            resolved_cover_url,
        });
    }

    /// Turns the requested cover into a local `file://` path the OS controls can
    /// display, or `None` if it is not ready yet.
    ///
    /// The OS controls load a local file far more reliably than a remote URL, and
    /// Windows SMTC additionally cannot decode the WebP/AVIF posters often arrive
    /// as — so `cover_art_*` re-encodes to a PNG the shell can always show. When
    /// nothing is prepared yet, each candidate (primary then fallback) is tried in
    /// order in the background, and the first that succeeds is applied via
    /// `CoverDownloaded`, keyed on the request identity so it matches the current item.
    fn resolve_cover(
        &mut self,
        cover_url: Option<&str>,
        fallback_cover_url: Option<String>,
    ) -> Option<String> {
        self.next_cover_request_id += 1;
        let request_id = self.next_cover_request_id;
        self.current_cover_request_id = request_id;

        let url = cover_url?;
        if let Some(local) = url.strip_prefix("file://") {
            let clean = local.strip_prefix('/').unwrap_or(local);
            return Some(path_to_file_url(std::path::Path::new(clean)));
        }

        let candidates: Vec<String> = std::iter::once(url.to_owned())
            .chain(fallback_cover_url)
            .collect();
        if let Some(path) = candidates
            .iter()
            .find_map(|candidate| crate::image_cache::cover_art_cached(candidate))
        {
            return Some(path_to_file_url(&path));
        }

        // Not prepared yet: build it on the Tokio runtime (this worker thread has
        // none of its own) and apply it once ready via `CoverDownloaded`.
        let runtime = self.runtime.as_ref()?;
        let sender = self.commands.clone();
        let primary = url.to_owned();
        runtime.spawn(async move {
            for candidate in candidates {
                if let Some(path) = crate::image_cache::cover_art_file(candidate).await {
                    let _ = sender.send(Command::CoverDownloaded {
                        request_id,
                        file_url: path_to_file_url(&path),
                    });
                    return;
                }
            }
            tracing::warn!(%primary, "media cover art could not be prepared from any source");
        });
        None
    }

    fn handle_cover_downloaded(&mut self, request_id: u64, file_url: &str) {
        // Apply the freshly cached cover only if the current item still wants it.
        if request_id != self.current_cover_request_id {
            return;
        }
        let Some(pending) = self.pending_metadata.as_mut() else {
            return;
        };
        pending.resolved_cover_url = Some(file_url.to_owned());
        let title = pending.title.clone();
        let duration = pending.duration;
        self.apply_metadata(&title, Some(file_url), duration);
    }

    fn apply_metadata(&mut self, title: &str, cover_url: Option<&str>, duration: Duration) {
        if let Some(controls) = self.controls.as_mut() {
            let duration_opt = if duration.is_zero() {
                None
            } else {
                Some(duration)
            };
            let result = controls.set_metadata(MediaMetadata {
                title: Some(title),
                artist: Some("Stremio"),
                cover_url,
                duration: duration_opt,
                ..MediaMetadata::default()
            });
            if let Err(error) = result {
                tracing::warn!(%error, "OS media metadata update failed with cover art; retrying without cover art");
                if cover_url.is_some() {
                    let fallback_result = controls.set_metadata(MediaMetadata {
                        title: Some(title),
                        artist: Some("Stremio"),
                        cover_url: None,
                        duration: duration_opt,
                        ..MediaMetadata::default()
                    });
                    if let Err(err2) = fallback_result {
                        tracing::warn!(error = %err2, "OS media metadata update failed even without cover art");
                    }
                }
            }
        }
    }

    fn set_playback(&mut self, status: PlaybackStatus, position: Duration) {
        let wake_lock_state = match status {
            PlaybackStatus::Playing => WakeLockState::Held,
            PlaybackStatus::Paused => WakeLockState::Released,
        };
        self.set_wake(wake_lock_state);

        if self.pending_playback == Some((status, position)) {
            return;
        }
        self.apply_playback(status, position);
        self.pending_playback = Some((status, position));
    }

    fn apply_playback(&mut self, status: PlaybackStatus, position: Duration) {
        if let Some(controls) = self.controls.as_mut() {
            let progress = Some(MediaPosition(position));
            let playback = match status {
                PlaybackStatus::Playing => MediaPlayback::Playing { progress },
                PlaybackStatus::Paused => MediaPlayback::Paused { progress },
            };
            if let Err(error) = controls.set_playback(playback) {
                tracing::warn!(%error, "OS media playback update failed");
            }
        }
    }

    fn clear(&mut self) {
        self.set_wake(WakeLockState::Released);
        self.pending_metadata = None;
        self.pending_playback = None;
        self.next_cover_request_id += 1;
        self.current_cover_request_id = self.next_cover_request_id;
        if let Some(controls) = self.controls.as_mut()
            && let Err(error) = controls.set_playback(MediaPlayback::Stopped)
        {
            tracing::warn!(%error, "OS media playback stop failed");
        }
    }

    /// Hold or release the sleep inhibitor. Acquiring and releasing both happen
    /// on this worker thread, satisfying the platform's thread affinity.
    fn set_wake(&mut self, state: WakeLockState) {
        if (state == WakeLockState::Held) == self.wake.is_some() {
            return;
        }
        if state == WakeLockState::Held {
            match keepawake::Builder::default()
                .display(true)
                .idle(true)
                .reason("Playing video")
                .app_name(DISPLAY_NAME)
                .app_reverse_domain(WAKE_REVERSE_DOMAIN)
                .create()
            {
                Ok(handle) => self.wake = Some(handle),
                Err(error) => tracing::warn!(%error, "could not inhibit system sleep"),
            }
        } else {
            self.wake = None;
        }
    }
}

fn secs_to_duration(secs: i64) -> Duration {
    Duration::from_secs(u64::try_from(secs.max(0)).expect("non-negative i64 values fit in u64"))
}

fn encode_windows_path_to_file_url(path_str: &str) -> String {
    let clean_path = path_str.strip_prefix(r"\\?\").unwrap_or(path_str);
    let forward = clean_path.replace('\\', "/");
    let mut url = url::Url::parse("file:///").expect("file:/// is a valid base URL");
    let segments = forward
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty());
    if let Ok(mut path_segments) = url.path_segments_mut() {
        path_segments.extend(segments);
    }
    url.into()
}

fn path_to_file_url(path: &std::path::Path) -> String {
    let abs_path = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(current_dir) = std::env::current_dir() {
        current_dir.join(path)
    } else {
        path.to_path_buf()
    };

    if let Ok(url) = url::Url::from_file_path(&abs_path) {
        return url.into();
    }

    let path_str = abs_path.to_string_lossy();
    if cfg!(target_os = "windows") {
        encode_windows_path_to_file_url(&path_str)
    } else {
        let mut url = url::Url::parse("file:///").expect("file:/// is a valid base URL");
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.extend(
                path_str
                    .trim_start_matches('/')
                    .split('/')
                    .filter(|s| !s.is_empty()),
            );
        }
        url.into()
    }
}

pub fn signed_seek(magnitude_secs: f32, direction: SeekDirection) -> f32 {
    match direction {
        SeekDirection::Forward => magnitude_secs,
        SeekDirection::Backward => -magnitude_secs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_direction_sets_the_sign() {
        assert_eq!(signed_seek(10.0, SeekDirection::Forward), 10.0);
        assert_eq!(signed_seek(10.0, SeekDirection::Backward), -10.0);
    }

    #[test]
    fn negative_durations_clamp_to_zero() {
        assert_eq!(secs_to_duration(-5), Duration::ZERO);
        assert_eq!(secs_to_duration(42), Duration::from_secs(42));
    }

    #[test]
    fn path_to_file_url_produces_absolute_uri() {
        let relative = std::path::Path::new("storage/image-cache-v1/ab/test.jpg");
        let url = path_to_file_url(relative);
        assert!(url.starts_with("file://"));
        assert!(!url.contains("file://storage"));
    }

    #[test]
    fn path_to_file_url_round_trips_hash_directory() {
        let dir_with_hash = std::env::temp_dir().join("stremio#cover");
        let file_path = dir_with_hash.join("poster.png");
        let uri = path_to_file_url(&file_path);
        assert!(uri.contains("%23"));
        let parsed = url::Url::parse(&uri).expect("valid file URI");
        let recovered = parsed.to_file_path().expect("round-trip file path");
        assert_eq!(recovered, file_path);
    }

    #[test]
    fn windows_drive_path_encodes_as_file_uri() {
        let uri = encode_windows_path_to_file_url(r"C:\Users\dev#1\cover.png");
        assert_eq!(uri, "file:///C:/Users/dev%231/cover.png");
        let parsed = url::Url::parse(&uri).expect("valid Windows file URI");
        assert_eq!(parsed.path(), "/C:/Users/dev%231/cover.png");
    }
}
