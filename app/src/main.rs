#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use client_core::{
    app_session::{AppSession, SessionStartOptions},
    config, crash_handler, db, logger,
    navigation::NavigationController,
    paths, performance, single_instance,
    ui::UiHandle,
    ui_state::AppUiState,
    updater,
};
use slint::ComponentHandle as _;

mod callbacks;
mod color_picker;
mod crash_dialog;
mod media_session;
mod player_renderer;
mod shortcuts;
mod slint_ui;
mod taskbar_media;
mod theme_studio;
mod tray;
mod window_events;
mod window_hooks;
mod window_style;

struct ShellSession {
    session: AppSession,
    tray: Option<tray::Tray>,
}

impl ShellSession {
    fn shutdown(mut self) -> anyhow::Result<()> {
        // The event loop has ended, so changing tray properties would re-enter
        // a finalized Slint tree; dropping the tray removes the icon cleanly.
        drop(self.tray.take());
        self.session.shutdown()
    }
}

fn main() -> anyhow::Result<()> {
    if crash_handler::run_helper_from_args(Some(crash_dialog::present))? {
        return Ok(());
    }

    run_application()
}

#[tokio::main]
#[cfg_attr(feature = "profiling", hotpath::main)]
async fn run_application() -> anyhow::Result<()> {
    let startup_started = Instant::now();
    // Core callbacks may originate on native threads (notably libmpv's actor),
    // so register the process runtime before any model or playback work starts.
    core_env::install_runtime_handle(tokio::runtime::Handle::current());

    let profile = performance::ProfileConfig::from_args(std::env::args());

    let primary_instance = match single_instance::acquire(std::env::args_os()).await? {
        single_instance::InstanceStartup::Primary(instance) => instance,
        single_instance::InstanceStartup::Forwarded => return Ok(()),
    };

    let app_paths = paths::initialize()?;
    let _guards = logger::init_logger(&profile, app_paths)?;
    tracing::info!(
        data_root = %app_paths.root().display(),
        "Starting Stremio-Rust GUI client..."
    );

    let res = run_app(&profile, primary_instance, startup_started).await;
    if let Err(ref e) = res {
        tracing::error!(error = ?e, "Stremio-Rust execution failed with error");
        let _ = db::insert_log("ERROR", &format!("Application crash: {:?}", e)).await;
    }
    res
}

async fn run_app(
    profile_config: &performance::ProfileConfig,
    primary_instance: single_instance::PrimaryInstance,
    startup_started: Instant,
) -> anyhow::Result<()> {
    let _run_span = tracing::info_span!("run_app").entered();
    let single_instance::PrimaryInstance {
        initial_command,
        commands,
        start_hidden,
    } = primary_instance;

    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("skia-opengl".into())
        .require_opengl()
        .select()
        .context("could not select Slint's Skia OpenGL renderer")?;
    tracing::info!(
        backend = "winit",
        renderer = "skia-opengl",
        opengl_version_policy = "highest-available-desktop",
        "Slint backend selected"
    );

    let initial_config = config::AppConfig::default();
    window_style::set_app_user_model_id();

    let ui = MainWindow::new()?;
    tracing::info!("MainWindow created");

    slint_ui::apply_theme(&ui, &initial_config);
    color_picker::install(&ui);
    theme_studio::install(&ui);

    let navigation = NavigationController::new(initial_config.active_tab);
    slint_ui::project_navigation(&ui, &navigation.snapshot());

    let ui_state = Arc::new(AppUiState::default());
    let window = ui.window();
    let logical_width = window.size().width as f32 / window.scale_factor().max(1.0);
    ui_state.set_logical_width(logical_width);

    ui.set_settings_application_version(env!("CARGO_PKG_VERSION").into());
    ui.set_settings_build_version(env!("STREMIO_BUILD_VERSION").into());
    ui.set_settings_shell_version(env!("CARGO_PKG_VERSION").into());
    ui.set_settings_hardware_acceleration(initial_config.hardware_acceleration);
    ui.set_settings_thumbnail_previews(initial_config.thumbnail_previews_enabled);
    ui.set_settings_tidb_show_intro(initial_config.tidb_show_intro);
    ui.set_settings_tidb_show_recap(initial_config.tidb_show_recap);
    ui.set_settings_tidb_show_credits(initial_config.tidb_show_credits);
    ui.set_settings_tidb_show_preview(initial_config.tidb_show_preview);
    ui.set_loading(true);

    let os_media_session = Arc::new(media_session::for_window(&ui));
    shortcuts::install_platform_shortcuts(&ui, Arc::clone(&os_media_session));

    tracing::info!(
        start_hidden,
        shell_ready_ms = startup_started.elapsed().as_millis(),
        "Stremio client shell is ready"
    );
    if !start_hidden {
        ui.show()?;
    }

    let (installer_request, installer_launcher) = updater::installer_handoff();
    let ui_sink =
        slint_ui::SlintUiSink::new(ui.as_weak(), navigation.clone(), Arc::clone(&ui_state));
    let ui_handle = UiHandle::new(ui_sink.clone());

    let startup_ui = ui.clone_strong();
    let startup_navigation = navigation.clone();
    let startup_handle = slint::spawn_local(async move {
        // Yield briefly so the native event loop paints the loading shell before
        // tray or runtime initialization begins.
        tokio::time::sleep(Duration::from_millis(1)).await;

        let tray = match tray::setup(&startup_ui, &startup_navigation) {
            Ok(tray) => {
                ui_sink.set_tray_view(tray.view());
                Some(tray)
            }
            Err(error) => {
                tracing::warn!(%error, "system tray is unavailable; continuing with the GUI");
                None
            }
        };

        let (profile_tx, profile_rx) = tokio::sync::mpsc::unbounded_channel::<(String, String)>();
        startup_ui.on_profile_picker_selected(move |profile_id, pin| {
            let _ = profile_tx.send((profile_id.to_string(), pin.to_string()));
        });

        let failure_ui = startup_ui.as_weak();
        let result = finish_startup(
            startup_ui,
            ui_sink,
            ui_handle,
            startup_navigation,
            ui_state,
            initial_command,
            commands,
            profile_rx,
            tray,
            os_media_session,
            installer_request,
        )
        .await;

        if let Err(error) = &result {
            tracing::error!(%error, "application startup failed after opening the window");
            if let Some(ui) = failure_ui.upgrade() {
                ui.set_loading(false);
                ui.set_error_message(error.to_string().into());
            }
        }
        result
    })?;

    let performance_reporter = profile_config
        .mode
        .enabled()
        .then(performance::spawn_reporter)
        .flatten();

    tracing::info!("Stremio-Rust GUI loop starting...");
    let ui_result = tokio::task::block_in_place(slint::run_event_loop);
    if let Some(reporter) = performance_reporter {
        reporter.abort();
    }

    let startup_result = if startup_handle.is_finished() {
        Some(startup_handle.await)
    } else {
        startup_handle.abort();
        None
    };
    let hide_result = ui.hide();
    drop(ui);

    let session_result = match startup_result {
        Some(result) => result.and_then(ShellSession::shutdown),
        None => Ok(()),
    };
    let installer_result = installer_launcher.launch_pending();

    ui_result?;
    hide_result?;
    session_result?;
    installer_result
}

#[allow(clippy::too_many_arguments)]
async fn finish_startup(
    ui: MainWindow,
    ui_sink: slint_ui::SlintUiSink,
    ui_handle: UiHandle,
    navigation: NavigationController,
    ui_state: Arc<AppUiState>,
    initial_command: Option<single_instance::AppCommand>,
    commands: tokio::sync::mpsc::UnboundedReceiver<single_instance::AppCommand>,
    profile_selection_rx: tokio::sync::mpsc::UnboundedReceiver<(String, String)>,
    tray: Option<tray::Tray>,
    media_session: Arc<client_core::media_session::MediaSession>,
    updater_installer_request: updater::InstallerRequest,
) -> anyhow::Result<ShellSession> {
    let session = AppSession::start(SessionStartOptions {
        ui: ui_handle,
        navigation,
        ui_state: Arc::clone(&ui_state),
        initial_command,
        commands,
        profile_selection_rx,
        media_session,
        updater_installer_request,
    })
    .await?;

    ui_sink.attach_playback_bridge(session.playback_bridge());
    callbacks::install(&ui, &session);
    window_events::install(&ui, session.window.clone(), ui_state);

    if let (Some(source), Some(bridge)) = (session.render_source(), session.playback_bridge()) {
        player_renderer::install_renderer(&ui, source, bridge)?;
    }

    tracing::info!("startup sequence completed");
    Ok(ShellSession { session, tray })
}
