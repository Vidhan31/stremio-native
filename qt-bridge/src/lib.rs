//! CXX FFI bridge between `client-core` and the Qt 6.12 QML frontend.

#[expect(
    clippy::multiple_unsafe_ops_per_block,
    reason = "cxx::bridge macro generates FFI shims containing multiple unsafe calls"
)]
#[expect(
    unreachable_pub,
    reason = "cxx::bridge generates pub FFI shims inside crate-private ffi module"
)]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "CXX FFI callbacks mirror C++ bool parameters"
)]
#[cfg_attr(
    test,
    expect(
        dead_code,
        reason = "C++ FFI callbacks are linked only in CMake/Corrosion builds"
    )
)]
mod bridge_impl {
    use std::{sync::Arc, time::Duration};

    use client_core::{
        app_session::{AppSession, SessionStartOptions},
        media_session::MediaSession,
        navigation::NavigationController,
        paths,
        single_instance::{self, InstanceStartup, PrimaryInstance},
        ui::{UiEvent, UiHandle, UiSink},
        ui_state::AppUiState,
        updater,
    };
    use tokio::{
        runtime::Runtime,
        sync::mpsc::{self, UnboundedSender},
        task::JoinHandle,
    };

    #[cxx::bridge(namespace = "stremio::bridge")]
    pub(crate) mod ffi {
        /// Basic runtime metadata returned from Rust to verify the CXX bridge.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct BridgeInfo {
            /// Crate version of the bridge.
            version: String,
            /// Target OS and architecture reported by Rust.
            target: String,
            /// Human-readable status message.
            greeting: String,
        }

        /// Local profile summary forwarded to Qt during startup profile selection.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct ProfileItem {
            id: String,
            name: String,
            avatar: String,
            role: String,
            has_pin: bool,
        }

        unsafe extern "C++" {
            include!("BridgeCallbacks.h");

            fn on_ui_loading(receiver: usize, loading: bool);
            fn on_session_started(receiver: usize, ok: bool, error: &str);
            fn on_local_profiles_updated(
                receiver: usize,
                profiles: &[ProfileItem],
                selected_id: &str,
            );
            fn on_profile_picker_state(receiver: usize, open: bool, error: &str);
            fn on_ui_quit(receiver: usize);
        }

        extern "Rust" {
            type SessionHandle;

            /// Returns static metadata from Rust to verify the CXX connection.
            fn bridge_info() -> BridgeInfo;

            /// Echoes a message from C++/QML through Rust to confirm round-trip calls.
            fn ping(message: &str) -> String;

            /// Starts Tokio and boots `client_core::AppSession` in the background.
            fn start_session(receiver: usize) -> Result<Box<SessionHandle>>;

            /// Submits a profile selection and optional PIN for the startup profile gate.
            fn select_profile(&self, profile_id: &str, pin: &str) -> Result<()>;

            /// Shuts down `AppSession` and checkpoints the Turso database cleanly.
            fn shutdown_session(handle: Box<SessionHandle>) -> Result<()>;
        }
    }

    /// Owns the running `AppSession` lifecycle handle across the FFI boundary.
    pub(crate) struct SessionHandle {
        runtime: Option<Runtime>,
        startup_task: Option<JoinHandle<Result<AppSession, String>>>,
        profile_selection_tx: Option<UnboundedSender<(String, String)>>,
    }

    impl std::fmt::Debug for SessionHandle {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("SessionHandle")
                .field("has_runtime", &self.runtime.is_some())
                .field("has_startup_task", &self.startup_task.is_some())
                .finish_non_exhaustive()
        }
    }

    impl SessionHandle {
        fn shutdown_inner(&mut self) -> Result<(), String> {
            // Drop input channels before awaiting startup so an active startup
            // profile prompt exits cleanly instead of blocking shutdown.
            drop(self.profile_selection_tx.take());

            let Some(runtime) = self.runtime.take() else {
                return Ok(());
            };

            let shutdown_result = if let Some(startup_task) = self.startup_task.take() {
                runtime.block_on(async move {
                    match startup_task.await {
                        Ok(Ok(session)) => {
                            // Run AppSession::shutdown on a Tokio worker thread so
                            // `tokio::task::block_in_place` and `db::close_and_checkpoint_db`
                            // execute inside a multi-threaded runtime worker context.
                            tokio::spawn(async move { session.shutdown() })
                                .await
                                .map_err(|error| format!("session shutdown task failed: {error}"))?
                                .map_err(|error| format!("AppSession shutdown failed: {error}"))
                        }
                        Ok(Err(startup_error)) => {
                            if let Err(checkpoint_error) =
                                client_core::db::close_and_checkpoint_db().await
                            {
                                Err(format!(
                                    "{startup_error} (database WAL checkpoint failed: {checkpoint_error})"
                                ))
                            } else {
                                Err(startup_error)
                            }
                        }
                        Err(join_error) => {
                            if let Err(checkpoint_error) =
                                client_core::db::close_and_checkpoint_db().await
                            {
                                Err(format!(
                                    "AppSession startup task failed: {join_error} (database WAL checkpoint failed: {checkpoint_error})"
                                ))
                            } else {
                                Err(format!("AppSession startup task failed: {join_error}"))
                            }
                        }
                    }
                })
            } else {
                Ok(())
            };

            // Clear the global runtime handle before stopping worker threads so a
            // subsequent start_session never schedules work on a stopped runtime.
            client_core::app_session::clear_runtime_handle();

            // Stop all remaining Tokio worker threads before C++ teardown / exit().
            runtime.shutdown_timeout(Duration::from_secs(2));
            shutdown_result
        }

        fn select_profile(&self, profile_id: &str, pin: &str) -> Result<(), String> {
            let sender = self
                .profile_selection_tx
                .as_ref()
                .ok_or_else(|| "profile selection channel is unavailable".to_owned())?;
            sender
                .send((profile_id.to_owned(), pin.to_owned()))
                .map_err(|_| "profile selection channel is closed".to_owned())
        }
    }

    impl Drop for SessionHandle {
        fn drop(&mut self) {
            if self.startup_task.is_some() {
                let _ = self.shutdown_inner();
            }
        }
    }

    /// [`UiSink`] implementation forwarding `client-core` events up to Qt C++.
    #[derive(Clone)]
    pub(super) struct QtUiSink {
        on_event: Arc<dyn Fn(&UiEvent) + Send + Sync>,
        on_quit: Arc<dyn Fn() + Send + Sync>,
    }

    impl QtUiSink {
        pub(super) fn new(
            on_event: impl Fn(&UiEvent) + Send + Sync + 'static,
            on_quit: impl Fn() + Send + Sync + 'static,
        ) -> Self {
            Self {
                on_event: Arc::new(on_event),
                on_quit: Arc::new(on_quit),
            }
        }
    }

    impl UiSink for QtUiSink {
        fn send(&self, event: UiEvent) {
            (self.on_event)(&event);
        }

        fn quit(&self) {
            (self.on_quit)();
        }
    }

    fn build_tokio_runtime() -> Result<Runtime, String> {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("stremio-qt-tokio")
            .build()
            .map_err(|error| format!("failed to start Tokio runtime: {error}"))
    }

    fn dispatch_ui_event(receiver: usize, event: &UiEvent) {
        #[cfg(not(test))]
        match event {
            UiEvent::Loading(loading) => {
                ffi::on_ui_loading(receiver, *loading);
            }
            UiEvent::LocalProfilesUpdated {
                profiles,
                selected_id,
            } => {
                let items: Vec<ffi::ProfileItem> = profiles
                    .iter()
                    .map(|profile| ffi::ProfileItem {
                        id: profile.id.clone(),
                        name: profile.name.clone(),
                        avatar: profile.avatar.clone(),
                        role: profile.role.clone(),
                        has_pin: profile.has_pin,
                    })
                    .collect();
                ffi::on_local_profiles_updated(
                    receiver,
                    &items,
                    selected_id.as_deref().unwrap_or(""),
                );
            }
            UiEvent::ProfilePickerState { open, error } => {
                ffi::on_profile_picker_state(receiver, *open, error);
            }
            _ => {}
        }
        #[cfg(test)]
        let _ = (receiver, event);
    }

    fn dispatch_session_started(receiver: usize, result: Result<(), &str>) {
        #[cfg(not(test))]
        match result {
            Ok(()) => ffi::on_session_started(receiver, true, ""),
            Err(error) => ffi::on_session_started(receiver, false, error),
        }
        #[cfg(test)]
        let _ = (receiver, result);
    }

    fn dispatch_ui_quit(receiver: usize) {
        #[cfg(not(test))]
        ffi::on_ui_quit(receiver);
        #[cfg(test)]
        let _ = receiver;
    }

    pub(super) fn bridge_info() -> ffi::BridgeInfo {
        ffi::BridgeInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            target: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            greeting: "Connected to Rust via CXX".to_owned(),
        }
    }

    pub(super) fn ping(message: &str) -> String {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            "Rust pong (empty message)".to_owned()
        } else {
            format!("Rust pong: {trimmed}")
        }
    }

    pub(super) fn start_session(receiver: usize) -> Result<Box<SessionHandle>, String> {
        let runtime = build_tokio_runtime()?;
        let PrimaryInstance {
            initial_command,
            commands,
            ..
        } = match runtime.block_on(single_instance::acquire(std::env::args_os())) {
            Ok(InstanceStartup::Primary(instance)) => instance,
            Ok(InstanceStartup::Forwarded) => {
                runtime.shutdown_timeout(Duration::from_secs(2));
                dispatch_ui_quit(receiver);
                return Ok(Box::new(SessionHandle {
                    runtime: None,
                    startup_task: None,
                    profile_selection_tx: None,
                }));
            }
            Err(error) => {
                runtime.shutdown_timeout(Duration::from_secs(2));
                return Err(format!("failed to acquire single instance: {error}"));
            }
        };

        if let Err(error) = paths::initialize() {
            runtime.shutdown_timeout(Duration::from_secs(2));
            return Err(format!("failed to initialize paths: {error}"));
        }

        let ui = UiHandle::new(QtUiSink::new(
            move |event| dispatch_ui_event(receiver, event),
            move || dispatch_ui_quit(receiver),
        ));
        ui.emit(UiEvent::Loading(true));

        let (profile_selection_tx, profile_selection_rx) =
            mpsc::unbounded_channel::<(String, String)>();
        let (installer_request, _installer_launcher) = updater::installer_handoff();

        let startup_task = runtime.spawn(async move {
            let navigation = NavigationController::new(0);
            let ui_state = Arc::new(AppUiState::default());
            let media_session = Arc::new(MediaSession::new(Box::new(|_event| {})));

            match AppSession::start(SessionStartOptions {
                ui,
                navigation,
                ui_state,
                initial_command,
                commands,
                profile_selection_rx,
                media_session,
                updater_installer_request: installer_request,
            })
            .await
            {
                Ok(session) => {
                    dispatch_session_started(receiver, Ok(()));
                    Ok(session)
                }
                Err(error) => {
                    let mut message = error.to_string();
                    if let Err(checkpoint_error) = client_core::db::close_and_checkpoint_db().await
                    {
                        message = format!(
                            "{message} (database WAL checkpoint failed: {checkpoint_error})"
                        );
                    }
                    client_core::app_session::clear_runtime_handle();
                    dispatch_session_started(receiver, Err(&message));
                    Err(message)
                }
            }
        });

        Ok(Box::new(SessionHandle {
            runtime: Some(runtime),
            startup_task: Some(startup_task),
            profile_selection_tx: Some(profile_selection_tx),
        }))
    }

    #[expect(
        clippy::boxed_local,
        reason = "cxx::bridge requires Box<T> by value to transfer opaque Rust ownership"
    )]
    pub(super) fn shutdown_session(mut handle: Box<SessionHandle>) -> Result<(), String> {
        handle.shutdown_inner()
    }
}

pub use bridge_impl::ffi::BridgeInfo;

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use client_core::ui::{UiEvent, UiHandle};

    use super::bridge_impl::{QtUiSink, bridge_info, ping};

    #[test]
    fn bridge_info_reports_crate_version_and_target() {
        let info = bridge_info();
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert_ne!(info.target, "");
        assert!(info.greeting.contains("CXX"));
    }

    #[test]
    fn ping_echoes_trimmed_message_and_handles_blank_input() {
        assert_eq!(ping("  hello qt  "), "Rust pong: hello qt");
        assert_eq!(ping("   "), "Rust pong (empty message)");
    }

    #[test]
    fn qt_ui_sink_forwards_loading_and_quit_events() {
        let loading_seen = Arc::new(AtomicBool::new(true));
        let quit_seen = Arc::new(AtomicBool::new(false));

        let sink = QtUiSink::new(
            {
                let loading_seen = Arc::clone(&loading_seen);
                move |event| {
                    if let UiEvent::Loading(value) = event {
                        loading_seen.store(*value, Ordering::SeqCst);
                    }
                }
            },
            {
                let quit_seen = Arc::clone(&quit_seen);
                move || {
                    quit_seen.store(true, Ordering::SeqCst);
                }
            },
        );

        let handle = UiHandle::new(sink);
        handle.emit(UiEvent::Loading(false));
        handle.quit();

        assert!(!loading_seen.load(Ordering::SeqCst));
        assert!(quit_seen.load(Ordering::SeqCst));
    }
}
