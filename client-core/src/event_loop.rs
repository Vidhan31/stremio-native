use std::sync::{Arc, Mutex};

use core_env::DesktopEnv;
use futures::StreamExt;
use stremio_core::{
    models::{
        common::Loadable,
        ctx::{CtxError, OtherError},
    },
    runtime::{
        Runtime, RuntimeAction, RuntimeEvent,
        msg::{Action, ActionCtx, Event},
    },
};

use crate::{
    app_model::{AppModel, AppModelField, format_rate},
    discord::DiscordRpc,
    image_cache, models,
    navigation::{NavigationController, Tab},
    playback::{PlaybackSelections, StreamSelectionView, TrailerPreview},
    ui::{CastDeviceView, EventModalView, StreamLinkView, StreamingStatsView, UiEvent, UiHandle},
    ui_state::{AppUiState, AuthCompletion},
};

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the progress is clamped to the UI's 0-100 display range"
)]
fn progress_for_ui(progress: f64) -> f32 {
    progress.clamp(0.0, 100.0) as f32
}

/// Projects ranked stream selection views into UI-agnostic stream links + provider filters.
#[must_use]
pub fn build_stream_selections_event(stream_selection_views: Vec<StreamSelectionView>) -> UiEvent {
    let streams: Vec<StreamLinkView> = stream_selection_views
        .into_iter()
        .map(|link| {
            let score_summary = link.score_reasons.join(", ");
            let thumbnail_url = link.thumbnail.clone().unwrap_or_default();
            let thumbnail = link
                .thumbnail
                .as_deref()
                .and_then(|url_str| url::Url::parse(url_str).ok())
                .and_then(|url| image_cache::get_poster_image(Some(&url)));
            StreamLinkView {
                id: link.id,
                name: link.name,
                description: link.description,
                provider: link.provider,
                thumbnail_url,
                thumbnail,
                progress: link.progress,
                score: link.score,
                score_reasons: link.score_reasons,
                score_summary,
                filtered: link.filtered,
            }
        })
        .collect();
    let mut providers = vec!["All".to_owned()];
    for stream in &streams {
        if !providers
            .iter()
            .any(|provider| provider == &stream.provider)
        {
            providers.push(stream.provider.clone());
        }
    }
    UiEvent::StreamSelectionsSynced { streams, providers }
}

/// Projects stream selection views to the attached UI sink.
pub fn project_stream_selection_views(
    ui: &UiHandle,
    stream_selection_views: Vec<StreamSelectionView>,
) {
    ui.emit(build_stream_selections_event(stream_selection_views));
}

fn schedule_debrid_annotations(
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    playback_selections: Arc<PlaybackSelections>,
    ui: UiHandle,
) {
    let (generation, candidates) = playback_selections.debrid_candidates();
    if candidates.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let Ok(profile_id) = crate::profiles::active_profile_id().await else {
            return;
        };
        let Ok(providers) =
            crate::integrations::enabled_debrid_providers(profile_id.as_str()).await
        else {
            return;
        };
        if providers.is_empty() {
            return;
        }
        let checks = candidates.into_iter().map(|(selection_id, hash)| {
            let providers = providers.clone();
            async move {
                let results = futures::future::join_all(
                    providers
                        .iter()
                        .map(|provider| provider.availability(&hash)),
                )
                .await;
                let available = if results
                    .iter()
                    .any(|result| matches!(result, Ok(debrid::DebridAvailability::Cached)))
                {
                    Some(stream_ranking::DebridAvailability::Cached)
                } else if results
                    .iter()
                    .any(|result| matches!(result, Ok(debrid::DebridAvailability::Uncached)))
                {
                    Some(stream_ranking::DebridAvailability::Uncached)
                } else {
                    None
                };
                available.map(|available| (selection_id, available))
            }
        });
        let availability = futures::future::join_all(checks)
            .await
            .into_iter()
            .flatten()
            .collect();
        if !playback_selections.apply_debrid_availability(generation, availability) {
            return;
        }
        let Ok(model) = runtime.model() else {
            return;
        };
        let views = playback_selections.rebuild(&model.meta_details, &model.ctx.profile.addons);
        drop(model);
        project_stream_selection_views(&ui, views);
    });
}

/// Controller driving hover trailer preview interactions from catalog cards.
/// Controller for hover-triggered trailer preview state.
#[derive(Clone)]
pub struct HoverPreviewController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    playback_selections: Arc<PlaybackSelections>,
    navigation: NavigationController,
    ui: UiHandle,
    active_meta_id: Arc<Mutex<Option<String>>>,
}

impl_opaque_debug!(HoverPreviewController);

impl HoverPreviewController {
    #[must_use]
    pub fn new(
        runtime: Arc<Runtime<DesktopEnv, AppModel>>,
        playback_selections: Arc<PlaybackSelections>,
        navigation: NavigationController,
        ui: UiHandle,
    ) -> Self {
        Self {
            runtime,
            playback_selections,
            navigation,
            ui,
            active_meta_id: Arc::new(Mutex::new(None)),
        }
    }

    pub fn requested(&self, meta_id: &str, _media_type: &str) {
        if let Some(trailer) = resolve_trailer(&self.runtime, &self.playback_selections, meta_id) {
            *self
                .active_meta_id
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(trailer.meta_id);
        } else {
            tracing::debug!(%meta_id, "no catalog metadata for the hovered item");
            self.ui.emit(UiEvent::HoverPreviewClose);
        }
    }

    pub fn dismissed(&self) {
        *self
            .active_meta_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    pub fn toggle_muted(&self) {
        tracing::debug!("hover trailer preview mute toggled (no video backend)");
    }

    pub fn play(&self) {
        let meta_id = self
            .active_meta_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(meta_id) = meta_id else {
            return;
        };
        crate::models::details::open_details_route(
            &self.ui,
            &self.runtime,
            &self.navigation,
            &meta_id,
        );
    }

    pub fn toggle_library(&self) {
        let meta_id = self
            .active_meta_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(meta_id) = meta_id else {
            return;
        };
        let Some(trailer) = resolve_trailer(&self.runtime, &self.playback_selections, &meta_id)
        else {
            return;
        };
        let action = if trailer.in_library {
            Some(ActionCtx::RemoveFromLibrary(trailer.meta_id.clone()))
        } else {
            trailer.preview.clone().map(ActionCtx::AddToLibrary)
        };
        let Some(action) = action else {
            tracing::debug!(
                %meta_id,
                "hovered item cannot be added without catalog metadata"
            );
            return;
        };
        self.ui
            .emit(UiEvent::HoverPreviewInLibrary(!trailer.in_library));
        self.runtime.dispatch(RuntimeAction {
            field: None,
            action: Action::Ctx(action),
        });
    }
}

fn resolve_trailer(
    runtime: &Runtime<DesktopEnv, AppModel>,
    playback_selections: &PlaybackSelections,
    meta_id: &str,
) -> Option<TrailerPreview> {
    let model = runtime.model().ok()?;
    playback_selections.resolve_trailer_for_meta_id(&model, meta_id)
}

/// Spawns the `stremio-core` runtime event loop that diffs model changes and
/// emits typed [`UiEvent`] projections onto `ui` with zero UI-toolkit coupling.
#[expect(
    clippy::too_many_lines,
    reason = "the event loop is a single ordered dispatcher for exhaustive runtime event transitions"
)]
pub fn start_event_loop(
    mut rx: futures::channel::mpsc::Receiver<RuntimeEvent<DesktopEnv, AppModel>>,
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
    playback_selections: Arc<PlaybackSelections>,
    navigation: NavigationController,
    discord_rpc: Arc<DiscordRpc>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut first_render = true;
        let mut last_discord_enabled: Option<bool> = None;
        let mut last_profile_catalogs_fingerprint = None;
        let mut last_profile_addons_fingerprint = None;
        let mut last_auth_projection: Option<(u64, String, Option<String>)> = None;
        let mut last_calendar_fingerprint = None;
        let mut last_details_projection_fingerprint = None;
        let last_stream_fingerprint = Arc::new(Mutex::new(None));
        let last_details_id = Arc::new(Mutex::new(None));

        while let Some(event) = rx.next().await {
            match event {
                RuntimeEvent::NewState(mut fields, ..) => {
                    loop {
                        match rx.try_recv() {
                            Ok(RuntimeEvent::NewState(next_fields, ..)) => {
                                for field in next_fields {
                                    if !fields.contains(&field) {
                                        fields.push(field);
                                    }
                                }
                            }
                            Ok(RuntimeEvent::CoreEvent(event)) => {
                                handle_core_event(&event, &runtime, &ui, &ui_state);
                            }
                            Err(_) => break,
                        }
                    }

                    let _state_span = tracing::debug_span!("NewState", ?fields).entered();
                    #[cfg(debug_assertions)]
                    let state_started = std::time::Instant::now();
                    #[cfg(debug_assertions)]
                    let lock_start = std::time::Instant::now();

                    let Ok(model) = runtime.model() else {
                        continue;
                    };
                    let discord_enabled = model.ctx.profile.settings.discord_rpc_enabled;
                    if last_discord_enabled != Some(discord_enabled) {
                        last_discord_enabled = Some(discord_enabled);
                        if discord_enabled {
                            let _ = discord_rpc.connect();
                        } else {
                            let _ = discord_rpc.disconnect();
                        }
                    }
                    #[cfg(debug_assertions)]
                    {
                        let lock_elapsed = lock_start.elapsed().as_millis();
                        if lock_elapsed > 15 {
                            tracing::warn!(
                                elapsed_ms = lock_elapsed,
                                "Model read lock acquisition took too long in NewState"
                            );
                        }
                    }

                    let active_tab = navigation.active_tab_index();
                    let profile_sync_needed = first_render || fields.contains(&AppModelField::Ctx);
                    let profile_catalogs_changed = if profile_sync_needed {
                        let fingerprint =
                            models::profile_catalogs_fingerprint(&model.ctx.profile.addons);
                        let changed = last_profile_catalogs_fingerprint != Some(fingerprint);
                        last_profile_catalogs_fingerprint = Some(fingerprint);
                        changed
                    } else {
                        false
                    };
                    let profile_addons_changed = if profile_sync_needed {
                        let fingerprint =
                            models::profile_addons_fingerprint(&model.ctx.profile.addons);
                        let changed = last_profile_addons_fingerprint != Some(fingerprint);
                        last_profile_addons_fingerprint = Some(fingerprint);
                        changed
                    } else {
                        false
                    };
                    let auth_projection = profile_sync_needed.then(|| {
                        let email = model
                            .ctx
                            .profile
                            .auth
                            .as_ref()
                            .map(|auth| auth.user.email.clone())
                            .unwrap_or_default();
                        let avatar = model
                            .ctx
                            .profile
                            .auth
                            .as_ref()
                            .and_then(|auth| auth.user.avatar.clone());
                        (email, avatar)
                    });
                    let auth_update = auth_update_for_projection(
                        ui_state.profile_generation(),
                        auth_projection,
                        &ui_state,
                        &mut last_auth_projection,
                    );
                    let event_modal = profile_sync_needed.then(|| match &model.ctx.events.modal {
                        Loadable::Ready(Some(event)) => Some((
                            event.id.clone(),
                            event.title.clone(),
                            event.message.clone(),
                            event.image_url.clone(),
                            event
                                .addon
                                .as_ref()
                                .map(|addon| addon.name.clone())
                                .unwrap_or_default(),
                            event
                                .addon
                                .as_ref()
                                .map(|addon| addon.manifest_url.to_string())
                                .unwrap_or_default(),
                            event
                                .external_url
                                .as_ref()
                                .map(ToString::to_string)
                                .unwrap_or_default(),
                        )),
                        _ => None,
                    });

                    let board_sync_needed = (first_render
                        || fields.contains(&AppModelField::ContinueWatching)
                        || fields.contains(&AppModelField::ContinueWatchingPreview)
                        || fields.contains(&AppModelField::Board)
                        || profile_catalogs_changed)
                        && active_tab == 0;
                    let discover_tab = Tab::try_from(active_tab).is_ok_and(Tab::is_discovery);
                    let discover_sync_needed = (first_render
                        || fields.contains(&AppModelField::Discover)
                        || fields.contains(&AppModelField::Ctx))
                        && discover_tab;
                    let library_sync_needed = (first_render
                        || fields.contains(&AppModelField::Library)
                        || fields.contains(&AppModelField::ContinueWatching)
                        || fields.contains(&AppModelField::Ctx))
                        && active_tab == 2;
                    let addons_sync_needed = (first_render
                        || fields.contains(&AppModelField::RemoteAddons)
                        || fields.contains(&AppModelField::InstalledAddons)
                        || profile_addons_changed)
                        && active_tab == 3;
                    let addon_details_sync_needed = fields.contains(&AppModelField::AddonDetails);
                    let meta_details_changed = fields.contains(&AppModelField::MetaDetails);
                    let details_context_changed = fields.contains(&AppModelField::Ctx);
                    let details_route = (meta_details_changed || details_context_changed)
                        .then(|| {
                            model.meta_details.selected.as_ref().and_then(|selected| {
                                navigation.details_presentation(&selected.meta_path.id).map(
                                    |presentation| (selected.meta_path.id.clone(), presentation),
                                )
                            })
                        })
                        .flatten();
                    let details_route_id = details_route
                        .as_ref()
                        .map(|(media_id, _presentation)| media_id.clone());
                    let details_library_id = details_route_id.as_deref().map(|id| {
                        models::details::resolved_library_item_id(
                            &model.meta_details.meta_items,
                            id,
                        )
                    });
                    let details_membership = details_library_id
                        .as_deref()
                        .and_then(|id| model.ctx.library.items.get(id))
                        .map_or(models::details::LibraryMembership::NOT_IN_LIBRARY, |item| {
                            models::details::LibraryMembership::from_resolved_item(Some(item))
                        });
                    let (details_is_in_library, details_is_watched, details_notifications_enabled) = (
                        details_membership.is_member(),
                        details_membership.is_watched(),
                        details_membership.notifications_enabled(),
                    );
                    let details_projection_changed =
                        if meta_details_changed || details_context_changed {
                            details_route
                                .as_ref()
                                .is_some_and(|(_media_id, presentation)| {
                                    let fingerprint = models::details::projection_fingerprint(
                                        &model.meta_details,
                                        &details_membership,
                                        *presentation,
                                    );
                                    let changed =
                                        last_details_projection_fingerprint != Some(fingerprint);
                                    last_details_projection_fingerprint = Some(fingerprint);
                                    changed
                                })
                        } else {
                            false
                        };
                    // The fingerprint carries resolved library/resume fields
                    // from Ctx, so a Ctx-only change (e.g. resume progress)
                    // must reproject too; the fingerprint still dedupes
                    // unrelated context updates.
                    let details_sync_needed = (meta_details_changed || details_context_changed)
                        && details_projection_changed;
                    let details_stream_sync_needed =
                        meta_details_changed && details_route_id.is_some();
                    let details_library_sync_needed =
                        details_context_changed && details_route_id.is_some();
                    let settings_sync_needed = first_render
                        || ((fields.contains(&AppModelField::Ctx)
                            || fields.contains(&AppModelField::StreamingServer))
                            && active_tab == 4);
                    let data_export_sync_needed = fields.contains(&AppModelField::DataExport);
                    let calendar_fingerprint_changed = if active_tab == 5
                        && (first_render
                            || fields.contains(&AppModelField::Calendar)
                            || fields.contains(&AppModelField::Ctx))
                    {
                        let fingerprint = models::calendar::state_fingerprint(&model.calendar);
                        let changed = last_calendar_fingerprint != Some(fingerprint);
                        last_calendar_fingerprint = Some(fingerprint);
                        changed
                    } else {
                        false
                    };
                    let calendar_sync_needed = active_tab == 5
                        && (first_render
                            || fields.contains(&AppModelField::Calendar)
                            || calendar_fingerprint_changed);
                    let calendar_context_refresh_needed =
                        active_tab == 5 && fields.contains(&AppModelField::Ctx);
                    let search_sync_needed = (first_render
                        || fields.contains(&AppModelField::Search)
                        || profile_catalogs_changed)
                        && active_tab == 6;
                    let player_sync_needed = fields.contains(&AppModelField::Player);
                    let streaming_stats_sync_needed =
                        first_render || fields.contains(&AppModelField::StreamingServer);

                    first_render = false;

                    let clone_span = tracing::debug_span!("clone_model_state").entered();
                    let continue_watching_cloned =
                        board_sync_needed.then(|| model.continue_watching_preview.clone());
                    let board_cloned = board_sync_needed.then(|| model.board.clone());
                    let addons_cloned = (board_sync_needed || addons_sync_needed)
                        .then(|| model.ctx.profile.addons.clone());
                    let discover_cloned = discover_sync_needed.then(|| model.discover.clone());
                    let library_cloned = library_sync_needed.then(|| model.library.clone());
                    let continue_watching_library_cloned =
                        library_sync_needed.then(|| model.continue_watching.clone());
                    let remote_addons_cloned =
                        addons_sync_needed.then(|| model.remote_addons.clone());
                    let addon_details_cloned =
                        addon_details_sync_needed.then(|| model.addon_details.clone());
                    let details_revisions = details_sync_needed.then(|| {
                        (
                            models::details::current_filter_revision(),
                            navigation.snapshot().revision,
                        )
                    });
                    let meta_details_cloned =
                        details_sync_needed.then(|| model.meta_details.clone());
                    let settings_cloned = settings_sync_needed.then(|| {
                        (
                            model.ctx.profile.settings.clone(),
                            model
                                .ctx
                                .profile
                                .auth
                                .as_ref()
                                .map(|auth| auth.user.id.0.clone())
                                .unwrap_or_default(),
                            model.ctx.profile.has_trakt::<DesktopEnv>(),
                            model.ctx.streaming_server_urls.clone(),
                            match &model.streaming_server.settings {
                                Loadable::Ready(settings) => Some(settings.clone()),
                                _ => None,
                            },
                        )
                    });
                    let data_export_cloned =
                        data_export_sync_needed.then(|| model.data_export.clone());
                    let calendar_cloned = calendar_sync_needed.then(|| model.calendar.clone());
                    let search_cloned = search_sync_needed.then(|| model.search.clone());
                    let search_addons_cloned =
                        search_sync_needed.then(|| model.ctx.profile.addons.clone());

                    let streaming_stats = streaming_stats_sync_needed
                        .then(|| model.streaming_server.statistics.clone())
                        .flatten()
                        .and_then(|statistics| match statistics {
                            Loadable::Ready(statistics) => Some(StreamingStatsView {
                                download_speed: format_rate(statistics.download_speed),
                                upload_speed: format_rate(statistics.upload_speed),
                                peer_count: i32::try_from(statistics.peers).unwrap_or(i32::MAX),
                                stream_progress: progress_for_ui(
                                    statistics.stream_progress.unwrap_or_default() * 100.0,
                                ),
                            }),
                            _ => None,
                        });
                    let cast_devices = streaming_stats_sync_needed.then(|| {
                        match &model.streaming_server.playback_devices {
                            Loadable::Ready(devices) => (
                                devices
                                    .iter()
                                    .map(|device| CastDeviceView {
                                        id: device.id.clone(),
                                        name: device.name.clone(),
                                    })
                                    .collect::<Vec<_>>(),
                                false,
                            ),
                            Loadable::Loading => (Vec::new(), true),
                            Loadable::Err(_) => (Vec::new(), false),
                        }
                    });

                    let stream_selection_views = if details_stream_sync_needed {
                        playback_selections.rebuild(&model.meta_details, &model.ctx.profile.addons)
                    } else {
                        Vec::default()
                    };
                    let stream_selection_fingerprint = details_stream_sync_needed.then(|| {
                        let mut fingerprint = models::Fingerprint::new();
                        for stream in &stream_selection_views {
                            fingerprint.str(&stream.id);
                            fingerprint.str(&stream.name);
                            fingerprint.str(&stream.description);
                            fingerprint.str(&stream.provider);
                            fingerprint.optional_str(stream.thumbnail.as_deref());
                            fingerprint.u64(u64::from(stream.progress.to_bits()));
                        }
                        fingerprint.finish()
                    });
                    let trailer_selection_id = details_stream_sync_needed
                        .then(|| playback_selections.trailer_id())
                        .flatten();
                    let detail_stream_loading_count = details_stream_sync_needed.then(|| {
                        i32::try_from(
                            model
                                .meta_details
                                .streams
                                .iter()
                                .filter(|resource| {
                                    matches!(resource.content, Some(Loadable::Loading))
                                })
                                .count(),
                        )
                        .unwrap_or(i32::MAX)
                    });
                    let player_cloned = player_sync_needed.then(|| {
                        (
                            model.player.clone(),
                            model.ctx.streams.clone(),
                            model
                                .ctx
                                .profile
                                .addons
                                .iter()
                                .map(|addon| {
                                    (addon.transport_url.to_string(), addon.manifest.name.clone())
                                })
                                .collect::<Vec<_>>(),
                        )
                    });

                    drop(clone_span);
                    drop(model);

                    let calendar_refresh_started = calendar_context_refresh_needed
                        && models::calendar::ensure_loaded(&runtime);
                    let _ = &player_cloned;

                    if let Some((email, avatar_url)) = auth_update.as_ref() {
                        if !email.is_empty() {
                            ui_state.set_guest_mode(false);
                            let avatar_letter = email
                                .chars()
                                .next()
                                .unwrap_or('U')
                                .to_string()
                                .to_uppercase();
                            let parsed_url = avatar_url
                                .as_deref()
                                .and_then(|url_str| url::Url::parse(url_str).ok());
                            let avatar_image = parsed_url
                                .as_ref()
                                .and_then(|u| image_cache::get_poster_image(Some(u)));
                            ui.emit(UiEvent::AuthUpdated {
                                email: email.clone(),
                                avatar_letter,
                                avatar_image,
                                has_avatar_image: parsed_url.is_some(),
                            });
                        } else if !ui_state.guest_mode() {
                            ui.emit(UiEvent::AuthUpdated {
                                email: String::new(),
                                avatar_letter: String::new(),
                                avatar_image: None,
                                has_avatar_image: false,
                            });
                        }
                    }

                    if let Some(event) = event_modal {
                        if let Some((
                            id,
                            title,
                            message,
                            image_url,
                            addon_name,
                            addon_manifest_url,
                            external_url,
                        )) = event
                        {
                            let artwork = image_cache::get_poster_image(Some(&image_url));
                            ui.emit(UiEvent::EventModalUpdated(Some(EventModalView {
                                id,
                                title,
                                message,
                                artwork,
                                addon_name,
                                addon_manifest_url,
                                external_url,
                            })));
                        } else {
                            ui.emit(UiEvent::EventModalUpdated(None));
                        }
                    }

                    if board_sync_needed
                        || discover_sync_needed
                        || library_sync_needed
                        || addons_sync_needed
                        || calendar_sync_needed
                        || search_sync_needed
                    {
                        ui.emit(UiEvent::Loading(false));
                    }

                    if streaming_stats_sync_needed {
                        ui.emit(UiEvent::StreamingStatsUpdated(streaming_stats));
                        if let Some((devices, loading)) = cast_devices {
                            ui.emit(UiEvent::CastDevicesUpdated { devices, loading });
                        }
                    }

                    let details_patch_allowed = details_route_id
                        .as_ref()
                        .is_some_and(|id| navigation.details_presentation(id).is_some());

                    if details_library_sync_needed && details_patch_allowed {
                        ui.emit(UiEvent::DetailsLibraryFlagsUpdated {
                            is_in_library: details_is_in_library,
                            is_watched: details_is_watched,
                            notifications_enabled: details_notifications_enabled,
                        });
                    }

                    if details_stream_sync_needed && details_patch_allowed {
                        ui.emit(UiEvent::DetailsTrailerSelectionId(
                            trailer_selection_id.unwrap_or_default(),
                        ));
                        if let Ok(mut last_id_guard) = last_details_id.lock()
                            && *last_id_guard != details_route_id
                        {
                            *last_id_guard = details_route_id;
                            if let Ok(mut fingerprint) = last_stream_fingerprint.lock() {
                                *fingerprint = None;
                            }
                        }

                        let links_changed = last_stream_fingerprint
                            .lock()
                            .map_or(true, |last| *last != stream_selection_fingerprint);
                        if links_changed {
                            if let Ok(mut last) = last_stream_fingerprint.lock() {
                                *last = stream_selection_fingerprint;
                            }
                            project_stream_selection_views(&ui, stream_selection_views);
                            schedule_debrid_annotations(
                                Arc::clone(&runtime),
                                Arc::clone(&playback_selections),
                                ui.clone(),
                            );
                        }
                        if let Some(loading_count) = detail_stream_loading_count {
                            ui.emit(UiEvent::DetailsStreamLoadingCount(loading_count));
                        }
                    }

                    if addon_details_sync_needed
                        && ui_state.addon_details_open()
                        && let Some(addon_details) = &addon_details_cloned
                    {
                        let view = models::addons::build_details_sync(addon_details);
                        ui.emit(UiEvent::AddonDetailsSynced(view));
                    }

                    let current_active_tab = navigation.active_tab_index();
                    let logical_width = ui_state.logical_width();

                    if current_active_tab == 0 && board_sync_needed {
                        if let (Some(cw), Some(brd), Some(ads)) =
                            (&continue_watching_cloned, &board_cloned, &addons_cloned)
                            && let Some(view) =
                                models::board::build_sync(cw, brd, ads, &runtime, &ui_state)
                        {
                            ui.emit(UiEvent::BoardSynced(view));
                        }
                    } else if discover_tab && discover_sync_needed {
                        if let Some(disc) = &discover_cloned {
                            let (has_next_page, maybe_view) = models::discover::build_sync(
                                disc,
                                &runtime,
                                &navigation,
                                &ui,
                                logical_width,
                            );
                            if let Some(view) = maybe_view {
                                ui.emit(UiEvent::DiscoverSynced(view));
                            } else {
                                ui.emit(UiEvent::DiscoverHasNextPage(has_next_page));
                            }
                        }
                    } else if current_active_tab == 2 && library_sync_needed {
                        if ui_state.continue_watching_mode() {
                            if let Some(lib) = &continue_watching_library_cloned {
                                let ((has_next_page, authenticated), maybe_view) =
                                    models::library::build_sync(
                                        lib,
                                        &runtime,
                                        models::library::LibraryViewMode::ContinueWatching,
                                        logical_width,
                                    );
                                if let Some(view) = maybe_view {
                                    ui.emit(UiEvent::LibrarySynced(view));
                                } else {
                                    ui.emit(UiEvent::LibraryMeta {
                                        has_next_page,
                                        authenticated,
                                    });
                                }
                            }
                        } else if let Some(lib) = &library_cloned {
                            let ((has_next_page, authenticated), maybe_view) =
                                models::library::build_sync(
                                    lib,
                                    &runtime,
                                    models::library::LibraryViewMode::FullLibrary,
                                    logical_width,
                                );
                            if let Some(view) = maybe_view {
                                ui.emit(UiEvent::LibrarySynced(view));
                            } else {
                                ui.emit(UiEvent::LibraryMeta {
                                    has_next_page,
                                    authenticated,
                                });
                            }
                        }
                    } else if current_active_tab == 3 && addons_sync_needed {
                        if let (Some(rem), Some(ads)) = (&remote_addons_cloned, &addons_cloned) {
                            let raw_query = ui_state.addons_search_query();
                            if let Some((has_next_page, items)) =
                                models::addons::build_sync(rem, ads, &raw_query)
                            {
                                ui.emit(UiEvent::AddonsSynced {
                                    has_next_page,
                                    items,
                                });
                            }
                        }
                    } else if current_active_tab == 5 && calendar_sync_needed {
                        if let Some(calendar) = &calendar_cloned
                            && let Some(view) = models::calendar::build_sync(calendar)
                        {
                            ui.emit(UiEvent::CalendarSynced(view));
                        }
                    } else if current_active_tab == 6
                        && search_sync_needed
                        && let (Some(search), Some(addons)) =
                            (&search_cloned, &search_addons_cloned)
                        && let Some(view) = models::search::build_results_sync(search, addons)
                    {
                        ui.emit(UiEvent::SearchResultsSynced(view));
                    }

                    if calendar_refresh_started && navigation.active_tab_index() == 5 {
                        ui.emit(UiEvent::CalendarLoading(true));
                    }

                    if details_sync_needed
                        && details_patch_allowed
                        && let (Some(det), Some((filter_revision, route_revision))) =
                            (&meta_details_cloned, details_revisions)
                    {
                        models::details::sync(
                            det,
                            &details_membership,
                            &navigation,
                            &ui,
                            filter_revision,
                            route_revision,
                        );
                    }

                    if settings_sync_needed
                        && let Some((
                            settings,
                            user_id,
                            trakt_authenticated,
                            server_urls,
                            streaming_settings,
                        )) = &settings_cloned
                    {
                        models::settings::sync(
                            &ui,
                            settings,
                            user_id,
                            *trakt_authenticated,
                            server_urls,
                            streaming_settings.as_ref(),
                        );
                    }
                    if data_export_sync_needed && let Some(data_export) = &data_export_cloned {
                        models::settings::sync_data_export(&ui, data_export, &runtime);
                    }

                    #[cfg(debug_assertions)]
                    tracing::trace!(
                        elapsed_micros = state_started.elapsed().as_micros(),
                        "core state projected and emitted"
                    );
                }
                RuntimeEvent::CoreEvent(event) => {
                    handle_core_event(&event, &runtime, &ui, &ui_state);
                }
            }
        }
    })
}

fn format_ctx_error(error: &CtxError) -> String {
    match error {
        CtxError::API(api) => {
            if api.message.trim().is_empty() {
                format!("Request failed (error code {})", api.code)
            } else {
                api.message.clone()
            }
        }
        CtxError::Env(env) => env.message(),
        CtxError::Other(other) => other.message(),
    }
}

fn auth_update_for_projection(
    profile_generation: u64,
    projection: Option<(String, Option<String>)>,
    ui_state: &AppUiState,
    last_auth_projection: &mut Option<(u64, String, Option<String>)>,
) -> Option<(String, Option<String>)> {
    // While a profile switch is resolving, core may still show the
    // outgoing profile under the new generation: never cache that as the
    // new generation's projection, or the target profile's identical
    // email/avatar would be suppressed as already emitted. The barrier
    // is armed even when no auth attempt is pending.
    if ui_state.auth_projection_barrier_active() {
        return None;
    }
    if projection
        .as_ref()
        .is_some_and(|(email, _)| !email.is_empty())
        && (ui_state.has_cancelled_auth() || ui_state.guest_mode())
    {
        return None;
    }

    projection.and_then(|projection| {
        let identity = (
            profile_generation,
            projection.0.clone(),
            projection.1.clone(),
        );
        if last_auth_projection.as_ref() == Some(&identity) {
            None
        } else {
            *last_auth_projection = Some(identity);
            Some(projection)
        }
    })
}

/// Dispatches a tokenless (guest) selection's logout as a
/// local-only transition: core's Logout resets its in-memory
/// profile to the guest default, but the previously selected
/// profile's server session must not be deleted (that account
/// stays saved locally and may be switched back to), so the
/// session deletion for the currently installed key is suppressed
/// in the env layer. Explicit sign-out keeps the plain remote
/// `ActionCtx::Logout` dispatch.
pub(crate) fn dispatch_local_guest_logout(runtime: &Arc<Runtime<DesktopEnv, AppModel>>) {
    let installed_key = runtime
        .model()
        .ok()
        .and_then(|model| model.ctx.profile.auth_key().cloned());
    if let Some(auth_key) = installed_key {
        core_env::suppress_session_deletion_for_guest_logout(&auth_key.0);
    }
    runtime.dispatch(RuntimeAction {
        field: None,
        action: Action::Ctx(ActionCtx::Logout),
    });
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "logout_on_settle distinguishes a cancelled success from a cancelled error"
)]
fn handle_cancelled_auth_completion(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui_state: &AppUiState,
    auth_request: &stremio_core::types::api::AuthRequest,
    logout_on_settle: bool,
) {
    if ui_state.has_cancelled_auth() {
        // The barrier attempt's own completion arrived; settle it without
        // retiring a phantom late completion. A logout requested while
        // the attempt ran was deferred until now: core still had this
        // attempt as its loading request, so dispatching logout earlier
        // would have suppressed its completion and let an identical
        // retry be completed by this attempt's late result.
        let deferred_logout = ui_state.take_logout_on_auth_settle();
        let logout_dispatched = logout_on_settle || deferred_logout;
        // A deferred logout owed by a tokenless selection is its
        // local-only guest transition; a deferred explicit sign-out
        // (no pending guest logout) keeps remote session deletion.
        let guest_generation = if deferred_logout {
            ui_state.pending_guest_logout_generation()
        } else {
            None
        };
        let deferred_guest_logout = guest_generation.is_some();
        if logout_dispatched {
            if deferred_guest_logout {
                dispatch_local_guest_logout(runtime);
            } else {
                runtime.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::Logout),
                });
            }
            // A caller racing this settlement (profile switch, manual
            // logout) must be able to tell the logout was already
            // dispatched from a settlement that dispatched none —
            // keyed to the generation that owned it, so a later
            // selection/account cannot consume it.
            let dispatched_generation =
                guest_generation.unwrap_or_else(|| ui_state.profile_generation());
            ui_state.note_logout_dispatched_on_auth_settle(dispatched_generation);
            if let Some(generation) = guest_generation {
                // This dispatch is also the tokenless selection's
                // owed guest logout; it no longer needs dispatching.
                ui_state.clear_pending_guest_logout_for(generation);
            }
        }
        ui_state.settle_cancelled_auth(auth_request);
        let mut guest_logout_dispatched = false;
        if !logout_dispatched {
            let dispatch_runtime = Arc::clone(runtime);
            let generation = ui_state.profile_generation();
            guest_logout_dispatched = ui_state.dispatch_pending_guest_logout_if_ready(move || {
                dispatch_local_guest_logout(&dispatch_runtime);
                ui_state.note_logout_dispatched_on_auth_settle(generation);
            });
        }
        // Guest add-on pull behind the guest logout: claim it only
        // now that the logout is dispatched (never before, while
        // the outgoing account may still be installed in core);
        // core processes the logout first, so the pull reads the
        // default profile exactly as an immediate dispatch would.
        if (deferred_guest_logout || guest_logout_dispatched)
            && ui_state.arm_profile_addons_pull(None)
        {
            runtime.dispatch(RuntimeAction {
                field: Some(crate::app_model::AppModelField::Ctx),
                action: Action::Ctx(ActionCtx::PullAddonsFromAPI),
            });
        }
    }
    // A retired attempt never triggers another Authenticate dispatch: its
    // logout was already dispatched when it was retired, and a live pending
    // attempt receives the first matching completion through
    // `take_auth_completion` instead.
}

/// Restores the profile active before a failed switch. The storage scope
/// is restored synchronously — generation-checked under the profile
/// transition lock, so a newer selection that armed meanwhile cannot
/// be clobbered — before any deferred refresh is dispatched against
/// the still-installed outgoing account; the persisted active profile
/// and cached secrets follow on a spawned task guarded by the switch
/// generation. The switch barrier stays active until that task
/// finishes, and a manual refresh retained meanwhile is replayed
/// against the restored profile — but only when every restore step
/// succeeded: a partial restore is reported instead of dispatching
/// against mismatched state, and the retained refresh stays retained
/// for the next manual sync.
///
/// Returns `false` when a newer selection already superseded this
/// rollback (nothing was kicked off).
pub(crate) fn restore_previous_profile_scope(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui: &UiHandle,
    ui_state: &Arc<AppUiState>,
    previous_profile_id: String,
    generation: u64,
) -> bool {
    if !ui_state.restore_profile_scope_if_current(generation, &previous_profile_id) {
        return false;
    }
    ui_state.begin_profile_restore(generation);
    let runtime = Arc::clone(runtime);
    let ui = ui.clone();
    let ui_state = Arc::clone(ui_state);
    tokio::spawn(async move {
        // Serialize the persisted-selection write (and secrets
        // restore) against whole profile selections, which hold the
        // same lock for their entire transition: rechecking the
        // generation only after acquiring it means a SQL write here
        // can never land after a newer selection's own write.
        let switch_lock = ui_state.profile_switch_lock();
        let _switch_guard = switch_lock.lock().await;
        let mut restore_ok = true;
        if ui_state.profile_generation() == generation {
            match crate::profiles::ProfileId::parse(previous_profile_id.clone()) {
                Ok(previous) => {
                    if let Err(error) = crate::profiles::set_active_profile(&previous).await {
                        tracing::warn!(%error, "could not restore previous active profile");
                        if ui_state.profile_generation() == generation {
                            restore_ok = false;
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "could not parse previous profile for restore");
                    if ui_state.profile_generation() == generation {
                        restore_ok = false;
                    }
                }
            }
        }
        if ui_state.profile_generation() == generation {
            match crate::secure_settings::prepare_profile(&previous_profile_id, None).await {
                Ok(prepared) => {
                    // Generation-checked together with the writes, so
                    // a newer selection's secrets/scope cannot be
                    // clobbered by this commit landing late.
                    let _ = ui_state.commit_restored_profile_if_current(
                        generation,
                        prepared,
                        &previous_profile_id,
                    );
                }
                Err(error) => {
                    tracing::warn!(%error, "could not restore previous profile secrets");
                    if ui_state.profile_generation() == generation {
                        restore_ok = false;
                    }
                }
            }
        }
        if ui_state.profile_generation() != generation {
            // A newer switch owns the barrier and any retained
            // refresh now.
            ui_state.end_profile_restore(generation);
            return;
        }
        if !restore_ok {
            // Report the partial restore without releasing the
            // barrier or dispatching account work: the persisted
            // selection and/or cached secrets may still point at the
            // failed switch's target. The restore marker stays and
            // the retry target stays owed, so manual Refresh retains
            // its request and retries this restoration (`sync_now`)
            // instead of dispatching against mismatched state;
            // re-selecting the profile retries through the normal
            // switch path.
            ui_state.store_failed_profile_restore(previous_profile_id.clone(), generation);
            ui.emit(UiEvent::CoreError(
                "The previous profile could not be fully restored. Refresh or switch profiles to retry."
                    .to_owned(),
            ));
            return;
        }
        ui_state.end_profile_restore(generation);
        // Replay a refresh retained while restoration ran, unless a
        // newer switch has taken over (its own ticket owns the flag).
        if !ui_state.switch_barrier_active() && ui_state.take_pending_sync() {
            crate::app_session::dispatch_sync_now_actions(&runtime, &ui_state);
        }
    });
    true
}

/// Reinstalls the profile active before a failed switch whose target
/// token expired (API error 1): pinned core logs out the *installed*
/// profile for that error even though only the switch target's token
/// failed, so the rollback target is reinstalled from its own stored
/// token (claimed/queued like a switch pull, so it serializes with any
/// newer switch) instead of stranding the user on a logged-out core
/// session while their profile is active. Runs only once core's own
/// logout from the expired pull has landed (see the deferred restore
/// in the `UserPulledFromAPI` error handler), so the logout's storage
/// writes cannot land in the restored scope.
fn spawn_reinstall_previous_profile(
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui_state: Arc<AppUiState>,
    previous_id: String,
    generation: u64,
) {
    tokio::spawn(async move {
        // A newer selection armed meanwhile owns the account slot now;
        // reinstalling the rollback target would only fight it (and
        // queueing behind its pull would be discarded by the generation
        // check at handoff anyway).
        if ui_state.profile_generation() != generation {
            return;
        }
        let Ok(Some(previous_scope)) = core_env::load_profile_scope(&previous_id).await else {
            return;
        };
        let Some(token) = previous_scope.auth_key().cloned() else {
            return;
        };
        // Bind claim and dispatch to the current transition: ownership
        // is revalidated at claim (after the await above, and including
        // when the slot is free), so a newer selection that took
        // ownership meanwhile rejects this stale ticket instead of
        // receiving the previous profile's explicit token.
        let dispatch_runtime = Arc::clone(&runtime);
        let dispatch_token = token.clone();
        ui_state.claim_switch_user_pull_and_dispatch(token, generation, &previous_id, move || {
            dispatch_runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::PullUserFromAPI {
                    token: Some(dispatch_token),
                }),
            });
        });
        // Not claimed: either queued behind the in-flight pull (handed
        // off, generation checked, on its completion) or rejected as
        // stale.
    });
}

/// Dispatches a tokenless selection's owed guest logout when it
/// became ready with this user-pull completion (no switch pull in
/// flight, no cancelled login running), as one operation ordered
/// against profile selection and switch-pull admission, followed
/// by claiming/dispatching the guest add-on pull behind it. Core
/// processes the logout first, so the pull reads the guest profile.
fn dispatch_pending_guest_logout_if_ready(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui_state: &AppUiState,
) {
    let dispatch_runtime = Arc::clone(runtime);
    let generation = ui_state.profile_generation();
    let dispatched = ui_state.dispatch_pending_guest_logout_if_ready(move || {
        dispatch_local_guest_logout(&dispatch_runtime);
        ui_state.note_logout_dispatched_on_auth_settle(generation);
    });
    if dispatched && ui_state.arm_profile_addons_pull(None) {
        runtime.dispatch(RuntimeAction {
            field: Some(crate::app_model::AppModelField::Ctx),
            action: Action::Ctx(ActionCtx::PullAddonsFromAPI),
        });
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the core event dispatcher handles every authentication, pull, and error transition in one ordered match"
)]
fn handle_core_event(
    event: &Event,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui: &UiHandle,
    ui_state: &Arc<AppUiState>,
) {
    match event {
        Event::AddonsPulledFromAPI { .. } => {
            handle_addon_pull_completion(runtime, ui, ui_state, true);
        }
        Event::Error { source, .. }
            if matches!(source.as_ref(), Event::AddonsPulledFromAPI { .. }) =>
        {
            handle_addon_pull_completion(runtime, ui, ui_state, false);
        }
        _ => {}
    }

    match &event {
        Event::UserPulledFromAPI { uid } => {
            // Completions are correlated with the one claimed pull: only the
            // current switch's own pull may consume its ticket, so a refresh
            // that started before the switch cannot resolve it early.
            let outcome = ui_state.consume_user_pull_success(uid);
            if outcome.resolved_switch_uid.is_some() {
                tracing::debug!("profile account installed; starting deferred library sync");
                for action in [ActionCtx::SyncLibraryWithAPI, ActionCtx::PullNotifications] {
                    runtime.dispatch(RuntimeAction {
                        field: Some(crate::app_model::AppModelField::Ctx),
                        action: Action::Ctx(action),
                    });
                }
                // The outgoing account's in-flight pull is superseded now
                // that this account is installed. Core discards its result
                // only when the account key changed; with the same key its
                // completion is still coming and must be consumed as
                // retired before the profile pull dispatches (see
                // `replace_inflight_addon_pull_with_profile`).
                let target_key = runtime
                    .model()
                    .ok()
                    .and_then(|model| model.ctx.profile.auth_key().cloned());
                if ui_state.replace_inflight_addon_pull_with_profile(target_key) {
                    runtime.dispatch(RuntimeAction {
                        field: Some(crate::app_model::AppModelField::Ctx),
                        action: Action::Ctx(ActionCtx::PullAddonsFromAPI),
                    });
                }
                // A manual refresh retained while the switch was pending
                // runs now, against the installed profile. Its library,
                // notification, and add-on components were dispatched
                // above as part of resolving the switch; the remaining
                // component is the user pull. A newer switch already
                // owning the barrier keeps the request retained.
                if !ui_state.switch_barrier_active()
                    && ui_state.take_pending_sync()
                    && runtime
                        .model()
                        .is_ok_and(|model| model.ctx.profile.auth.is_some())
                {
                    if ui_state.try_claim_refresh_user_pull() {
                        ui_state.mark_sync_started();
                        runtime.dispatch(RuntimeAction {
                            field: Some(crate::app_model::AppModelField::Ctx),
                            action: Action::Ctx(ActionCtx::PullUserFromAPI { token: None }),
                        });
                    } else {
                        ui_state.request_pending_sync();
                    }
                }
            } else if outcome.completed_refresh
                && outcome.queued_switch_token.is_none()
                && !ui_state.switch_barrier_active()
                && ui_state.take_pending_sync()
            {
                // A refresh retained behind this one runs now — unless
                // a profile switch owns the barrier (its scope change
                // may already be in flight while no switch pull is
                // queued yet), in which case the request stays
                // retained for the switch's resolution.
                crate::app_session::dispatch_sync_now_actions(runtime, ui_state);
            }
            if let Some(token) = outcome.queued_switch_token {
                runtime.dispatch(RuntimeAction {
                    field: Some(crate::app_model::AppModelField::Ctx),
                    action: Action::Ctx(ActionCtx::PullUserFromAPI { token: Some(token) }),
                });
            }
            dispatch_pending_guest_logout_if_ready(runtime, ui_state);
        }
        Event::UserLoggedOut { .. } => {
            // A guest profile switch resolves here: its auth projection
            // may be cached again. A cancelled auth attempt is retired
            // into the FIFO queue rather than forgotten (logout does not
            // abort its core future), and a retired attempt is no longer
            // dropped sight-unseen: its late completion, if core emits
            // one, is consumed as cancelled ahead of an identical retry.
            ui_state.end_auth_projection_barrier_current();
            // A tokenless profile selection installs its guest account
            // here: record it as the last installed profile (and as a
            // newer pending ticket's rollback target).
            ui_state.note_guest_profile_installed();
            if ui_state.has_cancelled_auth() {
                ui_state.retire_cancelled_auth();
            }
            let current_key = runtime
                .model()
                .ok()
                .and_then(|model| model.ctx.profile.auth_key().cloned());
            if ui_state
                .invalidate_inflight_addon_pull(current_key.clone())
                .is_some()
            {
                ui_state.note_addon_pull_dispatched(current_key);
                runtime.dispatch(RuntimeAction {
                    field: Some(crate::app_model::AppModelField::Ctx),
                    action: Action::Ctx(ActionCtx::PullAddonsFromAPI),
                });
            }
            // A refresh pull under the outgoing account will be discarded
            // by core without a completion; release its claim and dispatch
            // any switch pull queued behind it.
            if let Some(token) = ui_state.invalidate_inflight_refresh_user_pull() {
                runtime.dispatch(RuntimeAction {
                    field: Some(crate::app_model::AppModelField::Ctx),
                    action: Action::Ctx(ActionCtx::PullUserFromAPI { token: Some(token) }),
                });
            }
            // Core's logout for an expired switch target has landed:
            // its storage writes were queued under the target scope, so
            // only now restore the previous profile's scope (before the
            // pending-sync replay below, which the restore barrier
            // keeps retained until the restoration finishes) and
            // reinstall its account. A deferred restore from a
            // superseded generation is discarded by the restore's own
            // generation check.
            if let Some((previous_id, generation)) = ui_state.take_pending_deferred_restore() {
                let _ = restore_previous_profile_scope(
                    runtime,
                    ui,
                    ui_state,
                    previous_id.clone(),
                    generation,
                );
                spawn_reinstall_previous_profile(
                    Arc::clone(runtime),
                    Arc::clone(ui_state),
                    previous_id,
                    generation,
                );
            }
            // The guest logout confirmation released the tokenless
            // selection's barrier (`note_guest_profile_installed`
            // above): replay a manual refresh retained while it (or
            // a deferred logout) was resolving, now against the
            // installed guest profile.
            if !ui_state.switch_barrier_active() && ui_state.take_pending_sync() {
                crate::app_session::dispatch_sync_now_actions(runtime, ui_state);
            }
        }
        Event::UserAuthenticated { auth_request } => {
            match ui_state.take_auth_completion(auth_request) {
                AuthCompletion::Cancelled => {
                    tracing::info!("ignoring cancelled authentication completion");
                    handle_cancelled_auth_completion(runtime, ui_state, auth_request, true);
                }
                AuthCompletion::Stale => {
                    tracing::info!("ignoring stale authentication completion");
                }
                AuthCompletion::Active => {
                    for action in [ActionCtx::SyncLibraryWithAPI, ActionCtx::PullNotifications] {
                        runtime.dispatch(RuntimeAction {
                            field: Some(crate::app_model::AppModelField::Ctx),
                            action: Action::Ctx(action),
                        });
                    }
                    // The newly installed account supersedes any refresh pull
                    // in flight for the previous one, whose completion core
                    // will discard silently; release it and dispatch a
                    // switch pull queued behind it.
                    if let Some(token) = ui_state.invalidate_inflight_refresh_user_pull() {
                        runtime.dispatch(RuntimeAction {
                            field: Some(crate::app_model::AppModelField::Ctx),
                            action: Action::Ctx(ActionCtx::PullUserFromAPI { token: Some(token) }),
                        });
                    }
                }
            }
        }
        Event::UserAccountDeleted { .. } => {
            ui.emit(UiEvent::Loading(false));
            ui.emit(UiEvent::LoggedOut);
        }
        Event::Error { error, source } => match source.as_ref() {
            Event::UserAuthenticated { auth_request } => {
                match ui_state.take_auth_completion(auth_request) {
                    AuthCompletion::Cancelled => {
                        tracing::debug!("ignoring cancelled authentication error");
                        handle_cancelled_auth_completion(runtime, ui_state, auth_request, false);
                    }
                    AuthCompletion::Stale => {
                        tracing::debug!("ignoring stale authentication error");
                    }
                    AuthCompletion::Active => {
                        let message = format_ctx_error(error);
                        tracing::warn!(%message, "authentication error received");
                        ui.emit(UiEvent::AuthError(message));
                    }
                }
            }
            Event::SessionDeleted { .. } => {
                tracing::warn!(
                    error = %format_ctx_error(error),
                    "remote session deletion failed during logout; local session cleared"
                );
            }
            Event::UserPulledFromAPI { .. } => {
                // Only the switch pull's own failure may consume its ticket:
                // a refresh that started before the switch fails against the
                // still-installed outgoing account and says nothing about
                // the switch pull still to come.
                //
                // The switch failed, so the target account was never
                // installed while the local scope already points at the
                // target profile. Peek the rollback target from the
                // in-flight switch pull and restore the previous profile
                // and scope *before* consuming the ticket: consuming first
                // would lift the switch barrier while the scope still
                // points at the target, letting a concurrent refresh
                // dispatch against the wrong scope. The barrier then
                // stays active until the async restoration finishes.
                let restore_target = ui_state.pending_switch_failure_restore_target();
                let mut restore_kicked = false;
                if let Some((previous_id, generation)) = restore_target {
                    if matches!(error, CtxError::API(api) if api.code == 1) {
                        // Pinned core treats API error 1 on the switch
                        // pull as session expiry and runs its own logout
                        // of the installed profile. Restoring the
                        // previous scope now would let that logout's
                        // guest-profile storage write (and vault
                        // credential deletion) land in the restored
                        // profile, so defer the rollback — and the
                        // reinstall of the previous account, which the
                        // `UserLoggedOut` handler spawns from the same
                        // deferred entry — until core's logout lands.
                        // The restore marker keeps the switch barrier
                        // (and retained refreshes) active meanwhile;
                        // `restore_kicked` suppresses the immediate
                        // pending-sync replay below just like a kicked
                        // restoration. A refresh pull expiring against
                        // the installed profile's own account never
                        // reaches this branch (no switch restore
                        // target) and keeps its normal logout.
                        ui_state.store_pending_deferred_restore(previous_id, generation);
                        ui_state.begin_profile_restore(generation);
                        restore_kicked = true;
                    } else {
                        restore_kicked = restore_previous_profile_scope(
                            runtime,
                            ui,
                            ui_state,
                            previous_id,
                            generation,
                        );
                    }
                }
                let outcome = ui_state.consume_user_pull_failure();
                // The pulled account was not installed, so no deferred sync may follow.
                // Settle the add-on loading state here: no add-on pull will be
                // dispatched for an account that was never installed.
                if let Some(expected_uid) = outcome.resolved_switch_uid
                    && ui_state.settle_profile_addons_sync()
                {
                    // The runtime model still holds the outgoing account:
                    // only republish its board when it is verified to be
                    // the ticket's account, otherwise emit a cleared board
                    // instead of leaking the outgoing profile's titles.
                    let model_uid = runtime.model().ok().map(|model| model.ctx.profile.uid());
                    if expected_uid.is_some() && model_uid == Some(expected_uid) {
                        models::board::sync_from_runtime(runtime, ui, ui_state);
                    } else {
                        models::board::emit_cleared_sync(runtime, ui, ui_state);
                    }
                    // A manual refresh retained while the switch was
                    // pending runs now, against the restored profile —
                    // unless the async scope restoration kicked off
                    // above is still running: the barrier stays active
                    // until it finishes, and its completion replays the
                    // retained refresh against the fully restored
                    // profile. Dispatching here would bypass that
                    // barrier while the persisted selection and cached
                    // secrets still point at the failed switch's target.
                    if !restore_kicked
                        && !ui_state.switch_barrier_active()
                        && ui_state.take_pending_sync()
                    {
                        crate::app_session::dispatch_sync_now_actions(runtime, ui_state);
                    }
                } else if outcome.completed_refresh
                    && outcome.queued_switch_token.is_none()
                    && !ui_state.switch_barrier_active()
                    && ui_state.take_pending_sync()
                {
                    // A refresh retained behind this one runs now,
                    // unless a switch/restore owns the barrier.
                    crate::app_session::dispatch_sync_now_actions(runtime, ui_state);
                }
                if let Some(token) = outcome.queued_switch_token {
                    runtime.dispatch(RuntimeAction {
                        field: Some(crate::app_model::AppModelField::Ctx),
                        action: Action::Ctx(ActionCtx::PullUserFromAPI { token: Some(token) }),
                    });
                }
                dispatch_pending_guest_logout_if_ready(runtime, ui_state);
                if matches!(error, CtxError::Other(OtherError::UserNotLoggedIn)) {
                    tracing::debug!("ignored user pull while logged out");
                    return;
                }
                let message = format_ctx_error(error);
                tracing::warn!(%message, "user pull failed");
                if matches!(error, CtxError::API(api) if api.code == 1) {
                    ui.emit(UiEvent::AuthError(
                        "Your session has expired. Please log in again.".to_owned(),
                    ));
                } else {
                    ui.emit(UiEvent::CoreError(message));
                }
            }
            Event::UserPushedToAPI { .. }
                if matches!(error, CtxError::Other(OtherError::UserNotLoggedIn)) =>
            {
                tracing::debug!("ignored user push while logged out");
            }
            _ => {
                let message = format_ctx_error(error);
                tracing::warn!(%message, "core error event received");
                ui.emit(UiEvent::CoreError(message));
            }
        },
        _ => {
            tracing::debug!("core event received");
        }
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "success distinguishes a settled pull from a failed one in the same consumption path"
)]
fn handle_addon_pull_completion(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui: &UiHandle,
    ui_state: &AppUiState,
    success: bool,
) {
    let outcome = ui_state.consume_addon_pull_completion(success);
    // A pull queued behind this one was claimed by the consumption;
    // dispatch it now that the prior completion has been consumed.
    if outcome.queued_pull.is_some() {
        let dispatched_key = runtime
            .model()
            .ok()
            .and_then(|model| model.ctx.profile.auth_key().cloned());
        ui_state.note_addon_pull_dispatched(dispatched_key);
        runtime.dispatch(RuntimeAction {
            field: Some(crate::app_model::AppModelField::Ctx),
            action: Action::Ctx(ActionCtx::PullAddonsFromAPI),
        });
    }
    if outcome.board_sync_needed {
        models::board::sync_from_runtime(runtime, ui, ui_state);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use stremio_core::{
        models::ctx::{CtxError, OtherError},
        runtime::{EnvError, Runtime, msg::Event},
        types::{
            api::{APIError, AuthRequest},
            profile::AuthKey,
        },
    };

    use super::{format_ctx_error, handle_core_event};
    use crate::{
        app_model::AppModel,
        ui::{UiEvent, UiHandle, UiSink},
        ui_state::AppUiState,
    };

    // Board projections dedupe through a process-wide fingerprint, so the
    // board-sync tests must not interleave their syncs.
    static BOARD_SYNC_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct RecordingSink(Arc<Mutex<Vec<UiEvent>>>);

    impl UiSink for RecordingSink {
        fn send(&self, event: UiEvent) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(event);
        }

        fn quit(&self) {}
    }

    fn test_runtime() -> Arc<Runtime<core_env::DesktopEnv, AppModel>> {
        test_runtime_with_board(
            stremio_core::models::catalogs_with_extra::CatalogsWithExtra::default(),
        )
    }

    fn test_runtime_with_selected_board() -> Arc<Runtime<core_env::DesktopEnv, AppModel>> {
        test_runtime_with_board(
            stremio_core::models::catalogs_with_extra::CatalogsWithExtra {
                selected: Some(stremio_core::models::catalogs_with_extra::Selected {
                    r#type: None,
                    extra: vec![],
                }),
                ..Default::default()
            },
        )
    }

    fn test_runtime_with_board(
        board: stremio_core::models::catalogs_with_extra::CatalogsWithExtra,
    ) -> Arc<Runtime<core_env::DesktopEnv, AppModel>> {
        use stremio_core::{
            models::{ctx::Ctx, streaming_server::StreamingServer},
            types::{
                content_settings::ContentSettingsBucket, events::DismissedEventsBucket,
                library::LibraryBucket, notifications::NotificationsBucket, profile::Profile,
                search_history::SearchHistoryBucket, server_urls::ServerUrlsBucket,
                stream_presets::StreamPresetsBucket, streams::StreamsBucket,
            },
        };
        let mut profile = Profile::default();
        // No addons: the fixture board's genuinely empty plan matches.
        profile.addons.clear();
        let uid = profile.uid();
        let (streaming_server, _) = StreamingServer::new::<core_env::DesktopEnv>(&profile);
        let model = AppModel {
            ctx: Ctx::new(
                profile,
                LibraryBucket::new(uid.clone(), vec![]),
                StreamsBucket::new(uid.clone()),
                ContentSettingsBucket::new(uid.clone()),
                StreamPresetsBucket::new(uid.clone()),
                ServerUrlsBucket::new::<core_env::DesktopEnv>(uid.clone()),
                NotificationsBucket::new::<core_env::DesktopEnv>(uid.clone(), vec![]),
                SearchHistoryBucket::new(uid.clone()),
                DismissedEventsBucket::new(uid),
            ),
            auth_link: stremio_core::models::link::Link::default(),
            data_export: stremio_core::models::data_export::DataExport::default(),
            continue_watching_preview:
                stremio_core::models::continue_watching_preview::ContinueWatchingPreview::default(),
            board,
            discover:
                stremio_core::models::catalog_with_filters::CatalogWithFilters::default(),
            library:
                stremio_core::models::library_with_filters::LibraryWithFilters::default(),
            continue_watching:
                stremio_core::models::library_with_filters::LibraryWithFilters::default(),
            search: stremio_core::models::catalogs_with_extra::CatalogsWithExtra::default(),
            local_search: stremio_core::models::local_search::LocalSearch::default(),
            calendar: stremio_core::models::calendar::Calendar::default(),
            meta_details: stremio_core::models::meta_details::MetaDetails::default(),
            player: stremio_core::models::player::Player::default(),
            remote_addons:
                stremio_core::models::catalog_with_filters::CatalogWithFilters::default(),
            installed_addons:
                stremio_core::models::installed_addons_with_filters::InstalledAddonsWithFilters::default(),
            addon_details: stremio_core::models::addon_details::AddonDetails::default(),
            streaming_server,
        };
        let (runtime, rx) = Runtime::<core_env::DesktopEnv, _>::new(model, vec![], 16);
        // Keep the receiver open for the test's lifetime: handlers under
        // test dispatch actions whose processing emits events, and the
        // runtime panics when emitting to a disconnected channel.
        std::mem::forget(rx);
        Arc::new(runtime)
    }

    #[test]
    fn formats_ctx_errors_without_rust_debug_syntax() {
        let api_error = CtxError::API(APIError {
            code: 2,
            message: "Invalid password".to_owned(),
        });
        let env_error = CtxError::Env(EnvError::StorageUnavailable);
        let other_error = CtxError::Other(OtherError::UserNotLoggedIn);

        assert_eq!(format_ctx_error(&api_error), "Invalid password");
        assert_eq!(format_ctx_error(&env_error), "Storage is not available");
        assert_eq!(format_ctx_error(&other_error), "User is not logged in");
    }

    #[test]
    fn empty_board_waits_for_profile_addons_to_settle() {
        let _board_guard = BOARD_SYNC_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::models::board::clear_sync_state();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime_with_selected_board();
        ui_state.begin_profile_addons_sync();

        crate::models::board::sync_from_runtime(&runtime, &ui, &ui_state);
        // A stale pull completing before this sync's own pull was dispatched
        // must not settle the new sync.
        handle_core_event(
            &Event::AddonsPulledFromAPI {
                transport_urls: vec![],
            },
            &runtime,
            &ui,
            &ui_state,
        );
        assert!(ui_state.profile_addons_sync_pending());
        ui_state.arm_profile_addons_pull(None);
        handle_core_event(
            &Event::AddonsPulledFromAPI {
                transport_urls: vec![],
            },
            &runtime,
            &ui,
            &ui_state,
        );

        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let completion_states = recorded
            .iter()
            .filter_map(|event| match event {
                UiEvent::BoardSynced(view) => Some(view.first_sync_complete),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(completion_states, [false, true]);
    }

    #[test]
    fn profile_addons_sync_finishes_after_pull_error() {
        let _board_guard = BOARD_SYNC_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::models::board::clear_sync_state();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime_with_selected_board();
        ui_state.begin_profile_addons_sync();
        ui_state.arm_profile_addons_pull(None);

        handle_core_event(
            &Event::Error {
                error: CtxError::Env(EnvError::Fetch("offline".to_owned())),
                source: Box::new(Event::AddonsPulledFromAPI {
                    transport_urls: vec![],
                }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        assert!(!ui_state.profile_addons_sync_pending());
        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(recorded.iter().any(|event| matches!(
            event,
            UiEvent::BoardSynced(view) if view.first_sync_complete
        )));
    }

    #[test]
    fn routes_auth_errors_to_auth_error_and_ignores_offline_logout() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();
        let auth_request = AuthRequest::Login {
            email: "viewer@example.com".to_owned(),
            password: String::new(),
            facebook: false,
        };
        ui_state.begin_auth(auth_request.clone());

        handle_core_event(
            &Event::Error {
                error: CtxError::API(APIError {
                    code: 2,
                    message: "Wrong password".to_owned(),
                }),
                source: Box::new(Event::UserAuthenticated { auth_request }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        handle_core_event(
            &Event::Error {
                error: CtxError::Env(EnvError::Fetch("offline".to_owned())),
                source: Box::new(Event::SessionDeleted {
                    auth_key: AuthKey("expired".to_owned()),
                }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        handle_core_event(
            &Event::Error {
                error: CtxError::Other(OtherError::UserNotLoggedIn),
                source: Box::new(Event::UserPulledFromAPI { uid: None }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(recorded.len(), 1);
        assert!(matches!(&recorded[0], UiEvent::AuthError(msg) if msg == "Wrong password"));
    }

    #[test]
    fn cancelled_auth_error_releases_only_after_suppressing_its_result() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let auth_request = AuthRequest::Login {
            email: "viewer@example.com".to_owned(),
            password: String::new(),
            facebook: false,
        };
        assert!(ui_state.begin_auth(auth_request.clone()));
        let _ = ui_state.cancel_auth_attempt();
        let runtime = test_runtime();

        handle_core_event(
            &Event::Error {
                error: CtxError::Env(EnvError::Fetch("timed out".to_owned())),
                source: Box::new(Event::UserAuthenticated {
                    auth_request: auth_request.clone(),
                }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(recorded.is_empty());
        assert!(ui_state.begin_auth(auth_request));
    }

    #[test]
    fn retired_auth_completion_never_redispatches_pending_auth() {
        use stremio_core::models::ctx::CtxStatus;

        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let retired_request = AuthRequest::Login {
            email: "old@example.com".to_owned(),
            password: String::new(),
            facebook: false,
        };
        let live_request = AuthRequest::Login {
            email: "viewer@example.com".to_owned(),
            password: String::new(),
            facebook: false,
        };
        assert!(ui_state.begin_auth(retired_request.clone()));
        let _ = ui_state.cancel_auth_attempt();
        ui_state.finish_cancelled_auth(&retired_request);
        assert!(ui_state.begin_auth(live_request.clone()));
        let runtime = test_runtime();

        handle_core_event(
            &Event::Error {
                error: CtxError::Env(EnvError::Fetch("timed out".to_owned())),
                source: Box::new(Event::UserAuthenticated {
                    auth_request: retired_request,
                }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        // The retired completion is ignored without dispatching Authenticate
        // for the live attempt: core must not enter its loading state. Yield
        // so a wrongful dispatch would have time to be processed.
        for _ in 0..1_000 {
            let model = runtime.model().expect("model read");
            if model.ctx.status != CtxStatus::Ready {
                break;
            }
            drop(model);
            std::thread::yield_now();
        }
        let model = runtime.model().expect("model read");
        assert_eq!(model.ctx.status, CtxStatus::Ready);
        drop(model);
        assert_eq!(ui_state.pending_auth_request(), Some(live_request));
        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(recorded.is_empty());
    }

    #[test]
    fn logout_confirmation_releases_cancelled_auth_barrier() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();
        let auth_request = AuthRequest::Login {
            email: "viewer@example.com".to_owned(),
            password: String::new(),
            facebook: false,
        };
        assert!(ui_state.begin_auth(auth_request.clone()));
        let _ = ui_state.cancel_auth_attempt();
        // Until core confirms the logout, an identical retry is rejected.
        assert!(!ui_state.begin_auth(auth_request.clone()));

        handle_core_event(
            &Event::UserLoggedOut { uid: None },
            &runtime,
            &ui,
            &ui_state,
        );

        assert!(!ui_state.has_cancelled_auth());
        assert!(ui_state.begin_auth(auth_request));
    }

    #[test]
    fn failed_switch_user_pull_settles_profile_addons_loading() {
        let _board_guard = BOARD_SYNC_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::models::board::clear_sync_state();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime_with_selected_board();
        let generation = ui_state.advance_profile_generation();
        ui_state.begin_profile_addons_sync();
        ui_state.begin_post_user_pull_sync(generation, None, None);
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("switch-token".to_owned()),
            generation,
            "target-profile"
        ));

        handle_core_event(
            &Event::Error {
                error: CtxError::Env(EnvError::Fetch("offline".to_owned())),
                source: Box::new(Event::UserPulledFromAPI { uid: None }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        assert!(!ui_state.profile_addons_sync_pending());
        assert!(!ui_state.post_user_pull_sync_pending());
        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(recorded.iter().any(|event| matches!(
            event,
            UiEvent::BoardSynced(view) if view.first_sync_complete
        )));
    }

    #[test]
    fn guest_mode_is_not_overwritten_by_auth_projection() {
        let ui_state = AppUiState::new();
        ui_state.set_guest_mode(true);
        let mut last_auth_projection = Some((0, String::new(), None));

        let auth_update = super::auth_update_for_projection(
            ui_state.profile_generation(),
            Some(("viewer@example.com".to_owned(), None)),
            &ui_state,
            &mut last_auth_projection,
        );

        assert_eq!(auth_update, None);
        assert!(ui_state.guest_mode());
        assert_eq!(last_auth_projection, Some((0, String::new(), None)));

        let authenticated_state = AppUiState::new();
        let mut last_auth_projection = None;
        let projection = ("viewer@example.com".to_owned(), None);
        assert_eq!(
            super::auth_update_for_projection(
                authenticated_state.profile_generation(),
                Some(projection.clone()),
                &authenticated_state,
                &mut last_auth_projection,
            ),
            Some(projection)
        );
    }

    #[test]
    fn identical_auth_projection_is_emitted_after_profile_switch() {
        let ui_state = AppUiState::new();
        let projection = ("viewer@example.com".to_owned(), None);
        let mut last_auth_projection = None;

        assert_eq!(
            super::auth_update_for_projection(
                ui_state.profile_generation(),
                Some(projection.clone()),
                &ui_state,
                &mut last_auth_projection,
            ),
            Some(projection.clone())
        );
        assert_eq!(
            super::auth_update_for_projection(
                ui_state.profile_generation(),
                Some(projection.clone()),
                &ui_state,
                &mut last_auth_projection,
            ),
            None
        );

        ui_state.advance_profile_generation();
        assert_eq!(
            super::auth_update_for_projection(
                ui_state.profile_generation(),
                Some(projection.clone()),
                &ui_state,
                &mut last_auth_projection,
            ),
            Some(projection)
        );
    }

    #[test]
    fn retired_completion_with_identical_retry_pending_settles_retry() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();
        let auth_request = AuthRequest::Login {
            email: "viewer@example.com".to_owned(),
            password: "secret".to_owned(),
            facebook: false,
        };
        assert!(ui_state.begin_auth(auth_request.clone()));
        let _ = ui_state.cancel_auth_attempt();
        // Barrier released (logout confirmation) while the earlier
        // attempt still runs in core; an identical retry begins.
        ui_state.finish_cancelled_auth(&auth_request);
        assert!(ui_state.begin_auth(auth_request.clone()));

        // Core tracks one loading request by value, so whichever
        // identical future finishes first produces the single emitted
        // completion and the other is suppressed in core. That event
        // therefore settles the live retry (its error surfaces and
        // pending clears) rather than being consumed as the retired
        // attempt's and leaving the retry blocked forever.
        handle_core_event(
            &Event::Error {
                error: CtxError::Env(EnvError::Fetch("timed out".to_owned())),
                source: Box::new(Event::UserAuthenticated {
                    auth_request: auth_request.clone(),
                }),
            },
            &runtime,
            &ui,
            &ui_state,
        );
        assert_eq!(ui_state.pending_auth_request(), None);
        {
            let recorded = events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(recorded.len(), 1);
            assert!(matches!(recorded[0], UiEvent::AuthError(_)));
        }

        // Login is not blocked: a fresh attempt begins and its own
        // success completes it.
        assert!(ui_state.begin_auth(auth_request.clone()));
        handle_core_event(
            &Event::UserAuthenticated { auth_request },
            &runtime,
            &ui,
            &ui_state,
        );
        assert_eq!(ui_state.pending_auth_request(), None);
    }

    #[test]
    fn deferred_logout_dispatches_only_after_cancelled_attempt_settles() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();
        let auth_request = AuthRequest::Login {
            email: "viewer@example.com".to_owned(),
            password: "secret".to_owned(),
            facebook: false,
        };
        assert!(ui_state.begin_auth(auth_request.clone()));
        let _ = ui_state.cancel_auth_attempt();
        ui_state.request_logout_on_auth_settle();

        handle_core_event(
            &Event::Error {
                error: CtxError::Env(EnvError::Fetch("timed out".to_owned())),
                source: Box::new(Event::UserAuthenticated {
                    auth_request: auth_request.clone(),
                }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        // The cancelled failure consumed the deferred logout request and
        // settled the barrier; an identical retry may now begin safely.
        assert!(!ui_state.take_logout_on_auth_settle());
        assert!(ui_state.begin_auth(auth_request));
        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(recorded.is_empty());
    }

    #[test]
    fn auth_projection_not_cached_under_new_generation_during_switch() {
        use stremio_core::types::profile::UserId;

        let ui_state = AppUiState::new();
        let projection = (
            "viewer@example.com".to_owned(),
            Some("https://example.com/avatar.png".to_owned()),
        );
        let mut last_auth_projection = None;

        assert_eq!(
            super::auth_update_for_projection(
                ui_state.profile_generation(),
                Some(projection.clone()),
                &ui_state,
                &mut last_auth_projection,
            ),
            Some(projection.clone())
        );

        // Profile switch with no auth attempt pending: the barrier is
        // armed before the generation advances, so a queued pre-switch
        // update showing the outgoing profile (identical email/avatar)
        // is neither emitted nor cached under the new generation.
        ui_state.begin_auth_projection_barrier();
        let generation = ui_state.advance_profile_generation();
        assert_eq!(
            super::auth_update_for_projection(
                generation,
                Some(projection.clone()),
                &ui_state,
                &mut last_auth_projection,
            ),
            None
        );
        assert_eq!(
            last_auth_projection,
            Some((0, projection.0.clone(), projection.1.clone()))
        );

        // The switch resolves; the target profile's identical projection
        // is emitted instead of being suppressed by the stale cache.
        let target_uid = Some(UserId("target-user".to_owned()));
        ui_state.begin_post_user_pull_sync(generation, target_uid.clone(), None);
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("switch-token".to_owned()),
            generation,
            "target-profile"
        ));
        let _ = ui_state.consume_user_pull_success(&target_uid);
        assert_eq!(
            super::auth_update_for_projection(
                generation,
                Some(projection.clone()),
                &ui_state,
                &mut last_auth_projection,
            ),
            Some(projection.clone())
        );
        assert_eq!(
            super::auth_update_for_projection(
                generation,
                Some(projection),
                &ui_state,
                &mut last_auth_projection,
            ),
            None
        );
    }

    #[test]
    fn late_outgoing_addon_completion_after_claim_replacement_does_not_settle_sync() {
        let _board_guard = BOARD_SYNC_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::models::board::clear_sync_state();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime_with_selected_board();
        let uid = runtime.model().expect("model read").ctx.profile.uid();

        // Outgoing standalone pull in flight (guest: no auth key). The
        // switch's own sync begins behind it.
        assert!(ui_state.try_claim_standalone_addon_pull(None));
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull(None));

        let generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(
            generation,
            uid.clone(),
            Some("previous-profile".to_owned()),
        );
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("switch-token".to_owned()),
            generation,
            "target-profile"
        ));

        handle_core_event(&Event::UserPulledFromAPI { uid }, &runtime, &ui, &ui_state);
        // Same key (guest), so core still emits the outgoing pull's
        // completion: the profile pull is queued behind it, not settled.
        assert!(ui_state.profile_addons_sync_pending());

        handle_core_event(
            &Event::Error {
                error: CtxError::Env(EnvError::Fetch("offline".to_owned())),
                source: Box::new(Event::AddonsPulledFromAPI {
                    transport_urls: vec![],
                }),
            },
            &runtime,
            &ui,
            &ui_state,
        );
        assert!(ui_state.profile_addons_sync_pending());
        assert!(!ui_state.profile_addons_pull_completed());

        handle_core_event(
            &Event::AddonsPulledFromAPI {
                transport_urls: vec![],
            },
            &runtime,
            &ui,
            &ui_state,
        );
        // The replacement pull's success completes through the board
        // sync, which settles the profile sync.
        assert!(!ui_state.profile_addons_sync_pending());
    }

    // The profile-scope tests below share the process-wide active
    // scope, so they must not run concurrently with each other.
    static PROFILE_SCOPE_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn failed_switch_setup(ui_state: &AppUiState) -> u64 {
        let generation = ui_state.advance_profile_generation();
        ui_state.begin_post_user_pull_sync(generation, None, Some("profile-a".to_owned()));
        assert!(ui_state.try_claim_switch_user_pull(
            AuthKey("switch-token".to_owned()),
            generation,
            "profile-b"
        ));
        generation
    }

    #[tokio::test]
    async fn expired_switch_target_defers_restore_until_logout_lands() {
        let _scope_guard = PROFILE_SCOPE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let original_scope = core_env::active_profile_scope();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();
        failed_switch_setup(&ui_state);
        // The switch already pointed storage at the target profile.
        core_env::set_active_profile_scope("profile-b");

        handle_core_event(
            &Event::Error {
                error: CtxError::API(APIError {
                    code: 1,
                    message: "session expired".to_owned(),
                }),
                source: Box::new(Event::UserPulledFromAPI { uid: None }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        // Core's own logout for the expired pull has not landed in the
        // event loop yet: restoring profile-a's scope now would let
        // its guest-profile write land in profile-a. The rollback (and
        // the barrier keeping refreshes retained) stays deferred.
        assert_eq!(core_env::active_profile_scope(), "profile-b");
        assert!(ui_state.switch_barrier_active());

        handle_core_event(
            &Event::UserLoggedOut { uid: None },
            &runtime,
            &ui,
            &ui_state,
        );

        assert_eq!(core_env::active_profile_scope(), "profile-a");
        assert_eq!(ui_state.take_pending_deferred_restore(), None);
        core_env::set_active_profile_scope(original_scope);
    }

    #[tokio::test]
    async fn network_failed_switch_restores_scope_without_deferral() {
        let _scope_guard = PROFILE_SCOPE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let original_scope = core_env::active_profile_scope();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();
        failed_switch_setup(&ui_state);
        core_env::set_active_profile_scope("profile-b");

        handle_core_event(
            &Event::Error {
                error: CtxError::Env(EnvError::Fetch("offline".to_owned())),
                source: Box::new(Event::UserPulledFromAPI { uid: None }),
            },
            &runtime,
            &ui,
            &ui_state,
        );

        // No expiry logout is coming, so the rollback runs immediately
        // and nothing is deferred.
        assert_eq!(core_env::active_profile_scope(), "profile-a");
        assert_eq!(ui_state.take_pending_deferred_restore(), None);
        core_env::set_active_profile_scope(original_scope);
    }

    #[test]
    fn emits_logged_out_on_account_deleted() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();

        handle_core_event(
            &Event::UserAccountDeleted { uid: None },
            &runtime,
            &ui,
            &ui_state,
        );

        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(recorded.len(), 2);
        assert!(matches!(recorded[0], UiEvent::Loading(false)));
        assert!(matches!(recorded[1], UiEvent::LoggedOut));
    }
}
