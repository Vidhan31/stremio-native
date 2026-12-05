//! Slint Skia-OpenGL video surface embedding, OS pointer hiding, and winit Picture-in-Picture.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use anyhow::anyhow;
use client_core::{mpv_integration::NativePlaybackBridge, shaders::ShaderContextCapability};
use playback_mpv::{RenderContext, RenderOutcome, RenderSource, VideoShaderSupport};
use slint::{
    BorrowedOpenGLTextureBuilder, BorrowedOpenGLTextureOrigin, ComponentHandle,
    winit_030::{
        WinitWindowAccessor,
        winit::{
            dpi::{PhysicalPosition, PhysicalSize},
            window::{Fullscreen, Window, WindowLevel},
        },
    },
};

use crate::MainWindow;

const PIP_WIDTH: u32 = 480;
const PIP_HEIGHT: u32 = 320;
const PIP_INSET: i32 = 16;

#[derive(Clone, Debug)]
pub struct PipSnapshot {
    pub position: Option<PhysicalPosition<i32>>,
    pub size: PhysicalSize<u32>,
    pub maximized: bool,
    pub fullscreen: Option<Fullscreen>,
    pub decorated: bool,
    pub resizable: bool,
}

#[derive(Debug, Default)]
pub struct PipController {
    snapshot: Option<PipSnapshot>,
}

impl PipController {
    pub fn is_active(&self) -> bool {
        self.snapshot.is_some()
    }

    pub fn toggle(&mut self, window: &Window) -> bool {
        if self.is_active() {
            self.exit(window);
        } else {
            self.enter(window);
        }

        self.is_active()
    }

    pub fn exit(&mut self, window: &Window) {
        let Some(snapshot) = self.snapshot.take() else {
            return;
        };

        window.set_window_level(WindowLevel::Normal);
        window.set_decorations(snapshot.decorated);
        window.set_resizable(snapshot.resizable);
        window.set_fullscreen(snapshot.fullscreen);
        window.set_maximized(snapshot.maximized);
        let _ = window.request_inner_size(snapshot.size);
        if let Some(position) = snapshot.position {
            window.set_outer_position(position);
        }
    }

    fn enter(&mut self, window: &Window) {
        self.snapshot = Some(PipSnapshot {
            position: window.outer_position().ok(),
            size: window.inner_size(),
            maximized: window.is_maximized(),
            fullscreen: window.fullscreen(),
            decorated: window.is_decorated(),
            resizable: window.is_resizable(),
        });

        window.set_fullscreen(None);
        window.set_maximized(false);
        window.set_decorations(false);
        window.set_resizable(false);
        window.set_window_level(WindowLevel::AlwaysOnTop);

        let size = PhysicalSize::new(PIP_WIDTH, PIP_HEIGHT);
        let _ = window.request_inner_size(size);
        if let Some(monitor) = window.current_monitor() {
            window.set_outer_position(pip_position(
                monitor.position(),
                monitor.size(),
                size,
                PIP_INSET,
            ));
        }
    }
}

fn pip_position(
    monitor_position: PhysicalPosition<i32>,
    monitor_size: PhysicalSize<u32>,
    window_size: PhysicalSize<u32>,
    inset: i32,
) -> PhysicalPosition<i32> {
    let x = i64::from(monitor_position.x) + i64::from(monitor_size.width)
        - i64::from(window_size.width)
        - i64::from(inset);
    let y = i64::from(monitor_position.y) + i64::from(monitor_size.height)
        - i64::from(window_size.height)
        - i64::from(inset);
    PhysicalPosition::new(clamp_i64_to_i32(x), clamp_i64_to_i32(y))
}

fn clamp_i64_to_i32(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

static PLAYER_CURSOR_HIDDEN: AtomicBool = AtomicBool::new(false);

pub fn set_player_cursor_hidden(ui: &MainWindow, hidden: bool) {
    if PLAYER_CURSOR_HIDDEN.load(Ordering::Relaxed) == hidden {
        return;
    }
    let applied = ui
        .window()
        .with_winit_window(|window| window.set_cursor_visible(!hidden))
        .is_some();
    if applied {
        PLAYER_CURSOR_HIDDEN.store(hidden, Ordering::Relaxed);
    }
}

pub fn install_renderer(
    ui: &MainWindow,
    source: RenderSource,
    bridge: NativePlaybackBridge,
) -> anyhow::Result<()> {
    tracing::info!(
        backend = "winit",
        renderer = "skia-opengl",
        "installing MPV renderer"
    );
    let window_weak = ui.as_weak();
    let mut context: Option<RenderContext> = None;
    let mut prewarm_spawned = false;
    let mut render_target_ready = false;
    let mut initial_surface_logged = false;
    let mut last_reported_load = None;
    let mut last_player_visible = None;
    let mut context_initialization_attempted = false;
    let mut missing_context_logged = false;
    let mut allocated_size: Option<(i32, i32)> = None;
    let mut pending_size: Option<(i32, i32)> = None;
    let mut pending_size_since = Instant::now();

    ui.window()
        .set_rendering_notifier(move |state, graphics_api| {
            let is_rendering_setup = matches!(&state, slint::RenderingState::RenderingSetup);
            let is_after_rendering = matches!(&state, slint::RenderingState::AfterRendering);

            if is_rendering_setup {
                tracing::info!(?graphics_api, "Slint rendering setup started");
                context_initialization_attempted = false;
            }

            if !prewarm_spawned {
                prewarm_spawned = true;
                let redraw_weak = window_weak.clone();
                client_core::gpu_prewarm::spawn(move || {
                    let redraw_weak = redraw_weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = redraw_weak.upgrade() {
                            ui.window().request_redraw();
                        }
                    });
                });
            }

            if context.is_none()
                && !context_initialization_attempted
                && (is_rendering_setup || is_after_rendering)
                && client_core::gpu_prewarm::is_ready()
            {
                context_initialization_attempted = true;
                if !is_rendering_setup {
                    tracing::info!(
                        ?graphics_api,
                        "initializing deferred MPV render context after Slint rendering"
                    );
                }
                if let Some(ui) = window_weak.upgrade() {
                    match create_render_context(&source, &window_weak, graphics_api) {
                        Ok(mut render_context) => {
                            let diagnostics = render_context.open_gl_diagnostics();
                            let capability = match diagnostics.video_shader_support() {
                                VideoShaderSupport::Supported => ShaderContextCapability::Supported,
                                VideoShaderSupport::Unsupported(reason) => {
                                    ShaderContextCapability::Unsupported(reason)
                                }
                            };
                            let shader_update = bridge.on_gl_context_ready(capability);
                            tracing::info!(
                                backend = "winit",
                                renderer = "skia-opengl",
                                profile = ?diagnostics.profile,
                                context_profile = ?diagnostics.context_profile,
                                gl_major = diagnostics.major,
                                gl_minor = diagnostics.minor,
                                shader_support = ?diagnostics.video_shader_support(),
                                desired_preset = ?bridge.shader_desired_preset(),
                                effective_preset = ?shader_update.projection.active_preset,
                                "validated shared OpenGL shader capability"
                            );
                            match ensure_render_target(&ui, &mut render_context) {
                                Ok(ready) => render_target_ready = ready,
                                Err(error) => tracing::error!(
                                    %error,
                                    "MPV video render target creation failed"
                                ),
                            }
                            let size = ui.window().size();
                            allocated_size = Some((
                                i32::try_from(size.width).unwrap_or(i32::MAX),
                                i32::try_from(size.height).unwrap_or(i32::MAX),
                            ));
                            pending_size = allocated_size;
                            pending_size_since = Instant::now();
                            context = Some(render_context);
                            missing_context_logged = false;
                            tracing::info!("MPV OpenGL render context created");
                            if !is_rendering_setup {
                                ui.window().request_redraw();
                            }
                        }
                        Err(error) => {
                            tracing::error!(%error, "could not create MPV render context")
                        }
                    }
                } else {
                    context_initialization_attempted = false;
                }
            }

            match state {
                slint::RenderingState::RenderingSetup => {}
                slint::RenderingState::BeforeRendering => {
                    let Some(ui) = window_weak.upgrade() else {
                        return;
                    };
                    let player_visible = ui.get_show_player();
                    if last_player_visible != Some(player_visible) {
                        last_player_visible = Some(player_visible);
                        tracing::info!(player_visible, "player render visibility changed");
                    }
                    if context.is_none() && player_visible && !missing_context_logged {
                        missing_context_logged = true;
                        tracing::warn!(
                            "player is visible but the MPV render context is unavailable"
                        );
                    }
                    if !player_visible {
                        if let Some(context) = context.as_mut()
                            && let Err(error) = context.process_updates(false)
                        {
                            tracing::error!(%error, "MPV hidden-frame update processing failed");
                        }
                        return;
                    }

                    if let Some(context) = context.as_mut() {
                        let size = ui.window().size();
                        let requested_size = (
                            i32::try_from(size.width).unwrap_or(i32::MAX),
                            i32::try_from(size.height).unwrap_or(i32::MAX),
                        );
                        if pending_size != Some(requested_size) {
                            pending_size = Some(requested_size);
                            pending_size_since = Instant::now();
                        }
                        let resize_settled =
                            pending_size_since.elapsed() >= Duration::from_millis(100);
                        if !context.has_video_textures()
                            || (allocated_size != Some(requested_size) && resize_settled)
                        {
                            match ensure_render_target_size(&ui, context, requested_size) {
                                Ok(ready) => {
                                    render_target_ready = ready;
                                    allocated_size = Some(requested_size);
                                }
                                Err(error) => tracing::error!(
                                    %error,
                                    "MPV video render target creation failed"
                                ),
                            }
                        }
                    } else {
                        render_target_ready = false;
                    }
                    if !render_target_ready {
                        return;
                    }
                    let size = ui.window().size();
                    if let Some(context) = context.as_mut() {
                        let render_result = context.render();
                        if let Some(code) = context.take_gl_error() {
                            tracing::error!(
                                code = format_args!("{code:#x}"),
                                "OpenGL error after MPV render"
                            );
                        }
                        match render_result {
                            Ok(RenderOutcome::Rendered {
                                texture,
                                frame_ready,
                            }) => {
                                let image = unsafe {
                                    BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(
                                        texture.texture_id(),
                                        (texture.width(), texture.height()).into(),
                                    )
                                }
                                .origin(BorrowedOpenGLTextureOrigin::TopLeft)
                                .build();
                                ui.set_player_video_frame(image);
                                client_core::performance::counters().record_mpv_frame_published();

                                if frame_ready {
                                    ui.set_player_has_video_frame(true);
                                }

                                let playable_frame = frame_ready && bridge.is_loaded();

                                if !initial_surface_logged {
                                    initial_surface_logged = true;
                                    tracing::info!(
                                        width = size.width,
                                        height = size.height,
                                        texture_id = texture.texture_id().get(),
                                        "initial MPV video surface submitted to Slint"
                                    );
                                }
                                let load_started_at =
                                    playable_frame.then(|| bridge.load_requested_at()).flatten();
                                if load_started_at.is_some()
                                    && load_started_at != last_reported_load
                                {
                                    last_reported_load = load_started_at;
                                    tracing::info!(
                                        width = size.width,
                                        height = size.height,
                                        texture_id = texture.texture_id().get(),
                                        load_to_first_frame_ms = load_started_at
                                            .map(|started_at| started_at.elapsed().as_millis()),
                                        "first post-load MPV video frame submitted to Slint"
                                    );
                                }
                            }
                            Ok(RenderOutcome::NoFrame) => {
                                tracing::trace!("MPV has no new frame to render");
                            }
                            Err(error) => {
                                tracing::error!(
                                    %error,
                                    width = size.width,
                                    height = size.height,
                                    "MPV frame rendering failed"
                                );
                            }
                        }
                    }
                }
                slint::RenderingState::AfterRendering => {}
                slint::RenderingState::RenderingTeardown => {
                    tracing::info!("Slint rendering teardown started");
                    let teardown_window = window_weak.clone();
                    if let Err(error) = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = teardown_window.upgrade() {
                            ui.set_player_video_frame(slint::Image::default());
                            ui.set_player_has_video_frame(false);
                        }
                    }) {
                        tracing::debug!(%error, "could not queue MPV surface teardown update");
                    }
                    context = None;
                    bridge.on_gl_context_teardown();
                    render_target_ready = false;
                    initial_surface_logged = false;
                    last_reported_load = None;
                    last_player_visible = None;
                    context_initialization_attempted = false;
                    missing_context_logged = false;
                    allocated_size = None;
                    pending_size = None;
                }
                _ => {}
            }
        })
        .map_err(|error| anyhow!("Slint renderer cannot host MPV: {error}"))?;
    ui.window().request_redraw();
    Ok(())
}

fn create_render_context(
    source: &RenderSource,
    window_weak: &slint::Weak<MainWindow>,
    graphics_api: &slint::GraphicsAPI<'_>,
) -> anyhow::Result<RenderContext> {
    let slint::GraphicsAPI::NativeOpenGL { get_proc_address } = graphics_api else {
        return Err(anyhow!(
            "MPV requires Slint's NativeOpenGL renderer, got {graphics_api:?}"
        ));
    };
    let redraw_weak = window_weak.clone();
    let render_context = source.create_context(get_proc_address, move || {
        client_core::performance::counters().record_mpv_redraw_post();
        let redraw_weak = redraw_weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = redraw_weak.upgrade()
                && ui.get_show_player()
            {
                ui.window().request_redraw();
            }
        });
    })?;
    let diagnostics = render_context.open_gl_diagnostics();
    tracing::info!(
        vendor = %diagnostics.vendor,
        renderer = %diagnostics.renderer,
        version = %diagnostics.version,
        gl_major = diagnostics.major,
        gl_minor = diagnostics.minor,
        profile = ?diagnostics.profile,
        context_profile = ?diagnostics.context_profile,
        glsl_version = %diagnostics.shading_language_version,
        shader_support = ?diagnostics.video_shader_support(),
        "MPV is sharing Slint's OpenGL context"
    );
    Ok(render_context)
}

fn ensure_render_target(ui: &MainWindow, context: &mut RenderContext) -> anyhow::Result<bool> {
    let size = ui.window().size();
    let width = i32::try_from(size.width)?;
    let height = i32::try_from(size.height)?;
    ensure_render_target_size(ui, context, (width, height))
}

fn ensure_render_target_size(
    ui: &MainWindow,
    context: &mut RenderContext,
    (width, height): (i32, i32),
) -> anyhow::Result<bool> {
    let start = std::time::Instant::now();
    if context.ensure_video_textures(width, height)? {
        ui.set_player_video_frame(slint::Image::default());
        tracing::info!(
            width,
            height,
            elapsed_ms = start.elapsed().as_millis(),
            "double-buffered MPV video targets created"
        );
    }
    Ok(context.has_video_textures())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pip_position_uses_monitor_origin_and_inset() {
        assert_eq!(
            pip_position(
                PhysicalPosition::new(1920, 0),
                PhysicalSize::new(1920, 1080),
                PhysicalSize::new(480, 320),
                16,
            ),
            PhysicalPosition::new(3344, 744)
        );
    }
}
