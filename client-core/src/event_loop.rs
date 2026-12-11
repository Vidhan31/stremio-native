use std::sync::{Arc, Mutex};

use core_env::DesktopEnv;
use futures::StreamExt;
use stremio_core::{
    models::{
        common::{Loadable, ResourceLoadable},
        ctx::{CtxError, OtherError},
    },
    runtime::{
        Runtime, RuntimeAction, RuntimeEvent,
        msg::{Action, ActionCatalogsWithExtra, ActionCtx, Event},
    },
    types::{
        addon::Descriptor,
        content_settings::{ContentSettingsBucket, ContentSettingsGroup},
        resource::Stream,
    },
};

use crate::{
    app_model::{AppModel, AppModelField, format_rate},
    discord::DiscordRpc,
    image_cache, models,
    navigation::{NavigationController, NavigationIntent, Tab},
    playback::{PlaybackSelections, StreamSelectionView, TrailerPreview},
    ui::{
        CastDeviceView, CloudProfilesSnapshot, EventModalView, StreamLinkView, StreamingStatsView,
        UiEvent, UiHandle,
    },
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

/// Counts pending stream requests, mirroring the Streams-group
/// visibility rule in `PlaybackSelections::rebuild`: a hidden addon's
/// pending request must not hold the details spinner open, while
/// visible providers that are still loading still count.
fn visible_stream_loading_count(
    streams: &[ResourceLoadable<Vec<Stream>>],
    addons: &[Descriptor],
    content_settings: &ContentSettingsBucket,
) -> i32 {
    i32::try_from(
        streams
            .iter()
            .filter(|resource| {
                let hidden = addons
                    .iter()
                    .find(|addon| addon.transport_url == resource.request.base)
                    .is_some_and(|addon| {
                        content_settings.addon_hidden(&ContentSettingsGroup::Streams, addon)
                    });
                !hidden && matches!(resource.content, Some(Loadable::Loading))
            })
            .count(),
    )
    .unwrap_or(i32::MAX)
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

/// The scope of the identity currently live in the runtime model:
/// the signed-in user's id, or the guest scope when signed out.
fn live_profile_scope(runtime: &Arc<Runtime<DesktopEnv, AppModel>>) -> String {
    runtime
        .model()
        .ok()
        .and_then(|model| model.ctx.profile.uid())
        .map_or_else(
            || crate::profile_scope::DEFAULT_SCOPE.to_owned(),
            |uid| crate::profile_scope::scope_for_uid(Some(&uid)),
        )
}

/// Loads one scope's desktop credential settings under the
/// activation `generation` claimed for it at dispatch time. On
/// failure the scope is bound without its key (so writes cannot
/// land on the previous identity) and the failure is reported to
/// the UI. Both paths are fenced: a stale activation — including
/// its failure handler — publishes nothing once a newer identity
/// has claimed its own activation.
async fn activate_secure_settings(ui: &UiHandle, scope_id: &str, generation: u64) {
    if let Err(error) =
        crate::secure_settings::activate_scope_fenced(generation, scope_id, None).await
    {
        let _ = crate::secure_settings::bind_scope_without_key_fenced(generation, scope_id);
        tracing::warn!(%error, scope_id, "could not load profile credential settings");
        ui.emit(UiEvent::IntegrationsStatus(format!(
            "Could not load this profile's credential settings: {error}"
        )));
    }
}

/// Rebinds desktop secure settings to `scope_id` off the event path.
fn spawn_secure_settings_rebind(ui: &UiHandle, scope_id: String) {
    // Claim the generation synchronously, in event order, before
    // spawning: task scheduling must not reorder the fencing.
    let generation = crate::secure_settings::begin_scope_activation();
    let ui = ui.clone();
    core_env::spawn_on_runtime(async move {
        activate_secure_settings(&ui, &scope_id, generation).await;
    });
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
        // Prefer the live session identity over a stored-profile read:
        // the vault read can lag a profile switch, and account-scoped
        // debrid annotations must not fall back to the guest scope.
        let live_scope = runtime
            .model()
            .ok()
            .and_then(|model| model.ctx.profile.uid())
            .map(|uid| crate::profile_scope::scope_for_uid(Some(&uid)));
        let scope_id = match live_scope {
            Some(scope_id) => scope_id,
            None => match crate::profile_scope::active_scope().await {
                Ok(scope_id) => scope_id,
                Err(error) => {
                    tracing::warn!(%error, "could not read the active profile identity for debrid annotations");
                    return;
                }
            },
        };
        let Ok(providers) = crate::integrations::enabled_debrid_providers(&scope_id).await else {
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
        let views = playback_selections.rebuild(
            &model.meta_details,
            &model.ctx.profile.addons,
            &model.ctx.content_settings,
        );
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
#[expect(
    clippy::too_many_arguments,
    reason = "each controller is an independent event-loop dependency"
)]
pub fn start_event_loop(
    mut rx: futures::channel::mpsc::Receiver<RuntimeEvent<DesktopEnv, AppModel>>,
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
    playback_selections: Arc<PlaybackSelections>,
    navigation: NavigationController,
    discord_rpc: Arc<DiscordRpc>,
    community_addons: crate::community_addons::CommunityAddonsController,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut first_render = true;
        let mut last_discord_enabled: Option<bool> = None;
        let mut last_profile_catalogs_fingerprint = None;
        let mut last_profile_addons_fingerprint = None;
        let mut last_auth_projection: Option<(String, Option<String>)> = None;
        let mut last_profiles_snapshot: Option<CloudProfilesSnapshot> = None;
        let mut last_addon_permissions: Option<(bool, bool)> = None;
        let mut profiles_picker_checked = false;
        let mut last_calendar_fingerprint = None;
        let mut last_details_projection_fingerprint = None;
        let mut last_content_settings_fingerprint = None;
        let mut last_target_content_settings_fingerprint = None;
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
                                handle_core_event(
                                    &event,
                                    &runtime,
                                    &ui,
                                    &ui_state,
                                    &navigation,
                                    &playback_selections,
                                    &community_addons,
                                );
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
                        auth_projection,
                        &ui_state,
                        &mut last_auth_projection,
                    );
                    let profiles_snapshot = (first_render
                        || fields.contains(&AppModelField::Ctx)
                        || fields.contains(&AppModelField::ProfilesManager))
                    .then(|| models::profiles_manager::project_snapshot(&model));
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

                    // Content-settings edits (hide, reorder, rename) are
                    // Ctx-only changes: Board/Search hide and reorder are
                    // already re-planned upstream, but title-only edits and
                    // Streams-group edits leave those fields structurally
                    // unchanged, so track the bucket separately and let it
                    // retrigger every affected projection.
                    let content_settings_changed = profile_sync_needed
                        .then(|| {
                            models::content_settings::state_fingerprint(
                                &model.ctx.content_settings,
                                &model.ctx.profile.addons,
                                models::content_settings::can_customize(&model.ctx.profile),
                                model.ctx.profile.auth.is_some(),
                                model
                                    .ctx
                                    .profile
                                    .uid()
                                    .as_ref()
                                    .map_or("", |uid| uid.0.as_str()),
                            )
                        })
                        .is_some_and(|fingerprint| {
                            let changed = last_content_settings_fingerprint != Some(fingerprint);
                            last_content_settings_fingerprint = Some(fingerprint);
                            changed
                        });
                    // While the master account edits a sub-profile, its
                    // bucket lives in the ProfilesManager model, so watch
                    // that field through the target fingerprint as well.
                    let target_content_settings_changed = ui_state
                        .content_settings_edit_target()
                        .is_some_and(|target_id| {
                            fields.contains(&AppModelField::ProfilesManager) && {
                                let fingerprint =
                                    models::content_settings::target_state_fingerprint(
                                        &model, &target_id,
                                    );
                                let changed =
                                    last_target_content_settings_fingerprint != Some(fingerprint);
                                last_target_content_settings_fingerprint = Some(fingerprint);
                                changed
                            }
                        });
                    let content_settings_changed =
                        content_settings_changed || target_content_settings_changed;
                    let content_settings_sync_needed = first_render || content_settings_changed;

                    let board_sync_needed = (first_render
                        || fields.contains(&AppModelField::ContinueWatching)
                        || fields.contains(&AppModelField::ContinueWatchingPreview)
                        || fields.contains(&AppModelField::Board)
                        || profile_catalogs_changed
                        || content_settings_changed)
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
                    let details_stream_sync_needed = (meta_details_changed
                        || content_settings_changed)
                        && details_route_id.is_some();
                    let details_library_sync_needed =
                        details_context_changed && details_route_id.is_some();
                    // Native user rating rides its own targeted patch, like
                    // the library flags: rating flips must not rebuild the
                    // details snapshot (episodes, scroll, streams).
                    let details_authenticated = model.ctx.profile.auth.is_some();
                    let user_rating_sync_needed = (meta_details_changed || details_context_changed)
                        && details_route_id.is_some();
                    let user_rating_view = user_rating_sync_needed.then(|| {
                        models::details::build_user_rating_view(
                            &model.meta_details,
                            details_authenticated,
                        )
                    });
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
                        || profile_catalogs_changed
                        || content_settings_changed)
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
                    let content_settings_cloned = (board_sync_needed || search_sync_needed)
                        .then(|| model.ctx.content_settings.clone());
                    let content_settings_snapshot_cloned =
                        content_settings_sync_needed.then(|| {
                            models::content_settings::snapshot_for_sync(
                                &model,
                                ui_state.content_settings_edit_target().as_deref(),
                            )
                        });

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
                        playback_selections.rebuild(
                            &model.meta_details,
                            &model.ctx.profile.addons,
                            &model.ctx.content_settings,
                        )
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
                        visible_stream_loading_count(
                            &model.meta_details.streams,
                            &model.ctx.profile.addons,
                            &model.ctx.content_settings,
                        )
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

                    if let Some(snapshot) = &profiles_snapshot {
                        if last_profiles_snapshot.as_ref() != Some(snapshot) {
                            last_profiles_snapshot = Some(snapshot.clone());
                            ui.emit(UiEvent::CloudProfilesUpdated(snapshot.clone()));
                        }
                        // Cold-start idle lock: a persisted last-activity
                        // older than the timeout (app closed past the
                        // window) locks on this first eligible snapshot.
                        // Fresh logins stamp activity on authentication,
                        // so this cannot fire for a just-signed-in user.
                        ui_state.note_profile_activity(snapshot.profile_lock_last_activity_ms);
                        if snapshot.idle_lock_eligible
                            && !ui_state.profile_picker_locked()
                            && models::profiles_manager::idle_lock_expired(
                                models::profiles_manager::now_ms(),
                                snapshot.profile_lock_timeout_ms,
                                ui_state.profile_lock_last_activity_ms(),
                            )
                        {
                            models::profiles_manager::lock_profile_idle(&runtime, &ui, &ui_state);
                        }
                        if !profiles_picker_checked {
                            profiles_picker_checked = true;
                            if snapshot.profiles.len() > 1 {
                                ui_state.set_profile_picker_open(true);
                                ui.emit(UiEvent::ProfilePickerState {
                                    open: true,
                                    locked: ui_state.profile_picker_locked(),
                                    error: String::new(),
                                });
                            }
                        }
                        let permissions = (snapshot.addons_locked, snapshot.can_manage_addons);
                        if last_addon_permissions != Some(permissions) {
                            last_addon_permissions = Some(permissions);
                            ui.emit(UiEvent::AddonPermissionsUpdated {
                                addons_locked: permissions.0,
                                can_manage_addons: permissions.1,
                            });
                        }
                    }

                    if let Some(snapshot) = &content_settings_snapshot_cloned
                        && let Some(view) = models::content_settings::build_sync(
                            &snapshot.addons,
                            &snapshot.bucket,
                            snapshot.customize_allowed,
                            snapshot.authenticated,
                            &snapshot.target_profile_id,
                            &snapshot.target_profile_name,
                        )
                    {
                        ui.emit(UiEvent::ContentSettingsSynced(view));
                    }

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
                                .and_then(|u| image_cache::get_avatar_image(Some(u)));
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

                    if user_rating_sync_needed
                        && details_patch_allowed
                        && let Some(view) = user_rating_view
                    {
                        models::details::sync_user_rating_patch(&ui, view);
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
                        if let (Some(cw), Some(brd), Some(ads), Some(bucket)) = (
                            &continue_watching_cloned,
                            &board_cloned,
                            &addons_cloned,
                            &content_settings_cloned,
                        ) && let Some(view) =
                            models::board::build_sync(cw, brd, ads, bucket, &runtime, &ui_state)
                        {
                            ui.emit(UiEvent::BoardSynced(view));
                            // A content-settings edit can unhide or move a
                            // row into the top slots with no loaded page;
                            // preload the top window so it does not wait
                            // for a delegate visibility pass.
                            if content_settings_changed
                                && let Some(range) = models::initial_catalog_load_range(brd)
                            {
                                runtime.dispatch(RuntimeAction {
                                    field: Some(AppModelField::Board),
                                    action: Action::CatalogsWithExtra(
                                        ActionCatalogsWithExtra::LoadRange(range),
                                    ),
                                });
                            }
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
                        && let (Some(search), Some(addons), Some(bucket)) = (
                            &search_cloned,
                            &search_addons_cloned,
                            &content_settings_cloned,
                        )
                        && let Some(view) =
                            models::search::build_results_sync(search, addons, bucket)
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
                            details_authenticated,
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
                    handle_core_event(
                        &event,
                        &runtime,
                        &ui,
                        &ui_state,
                        &navigation,
                        &playback_selections,
                        &community_addons,
                    );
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
    projection: Option<(String, Option<String>)>,
    ui_state: &AppUiState,
    last_auth_projection: &mut Option<(String, Option<String>)>,
) -> Option<(String, Option<String>)> {
    if projection
        .as_ref()
        .is_some_and(|(email, _)| !email.is_empty())
        && (ui_state.has_cancelled_auth() || ui_state.guest_mode())
    {
        return None;
    }

    projection.and_then(|projection| {
        if last_auth_projection.as_ref() == Some(&projection) {
            None
        } else {
            *last_auth_projection = Some(projection.clone());
            Some(projection)
        }
    })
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
        if logout_on_settle || deferred_logout {
            runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::Logout),
            });
            // A caller racing this settlement (manual logout) must be
            // able to tell the logout was already dispatched from a
            // settlement that dispatched none.
            ui_state.note_logout_dispatched_on_auth_settle();
        }
        ui_state.settle_cancelled_auth(auth_request);
    }
    // A retired attempt never triggers another Authenticate dispatch: its
    // logout was already dispatched when it was retired, and a live pending
    // attempt receives the first matching completion through
    // `take_auth_completion` instead.
}

/// Resets content-settings projection and error state for an identity
/// change, telling the frontend to drop any stale sync error. The clean
/// snapshot for the new profile follows through the normal Ctx projection.
fn reset_content_settings_sync(ui: &UiHandle, ui_state: &AppUiState) {
    ui_state.set_content_settings_edit_target(None);
    if models::content_settings::clear_sync_state() {
        ui.emit(UiEvent::ContentSettingsSyncError(String::new()));
    }
}

/// The sync-error target for the profile currently being edited,
/// normalized against the live model (the active profile's own id
/// resolves to the active sentinel). Upstream push completions carry no
/// profile id for cloud pushes, so this decides only which recorded
/// error is visible when a completion surfaces; the failed/succeeded
/// profile comes from the identity retained at submission time (see
/// [`submitted_cloud_save_target`]).
fn current_error_target(
    runtime: &Runtime<DesktopEnv, AppModel>,
    ui_state: &AppUiState,
) -> models::content_settings::SyncErrorTarget {
    let target = ui_state.content_settings_edit_target();
    match runtime.model() {
        Ok(model) => models::content_settings::effective_error_target(&model, target.as_deref()),
        Err(_) => target,
    }
}

/// The profile identity submitted with the oldest unconsumed cloud save,
/// falling back to the current editor target for a completion from a
/// save recorded outside the content-settings controller (or none).
fn submitted_cloud_save_target(
    runtime: &Runtime<DesktopEnv, AppModel>,
    ui_state: &AppUiState,
    current_target: &models::content_settings::SyncErrorTarget,
) -> models::content_settings::SyncErrorTarget {
    let Some(submitted) = ui_state.take_content_settings_cloud_save() else {
        return current_target.clone();
    };
    // Re-normalize against the live model: a profile switched into the
    // active seat since submission resolves to the active sentinel.
    match runtime.model() {
        Ok(model) => models::content_settings::effective_error_target(&model, submitted.as_deref()),
        Err(_) => submitted,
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
    navigation: &NavigationController,
    playback_selections: &Arc<PlaybackSelections>,
    community_addons: &crate::community_addons::CommunityAddonsController,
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
        Event::ContentSettingsPushedToAPI => {
            // Clear only the submitted save's cloud error; a device-save
            // error for the same profile is still unsaved locally and
            // remains. The editor target only decides what is visible.
            let current = current_error_target(runtime, ui_state);
            let submitted = submitted_cloud_save_target(runtime, ui_state, &current);
            if let Some(visible) =
                models::content_settings::clear_cloud_sync_error_for(&submitted, &current)
            {
                ui.emit(UiEvent::ContentSettingsSyncError(visible));
            }
        }
        Event::CatalogsPushedToStorage { uid } => {
            // A stale success from before a profile switch must not clear
            // the new profile's device error, so match the stored uid
            // against the live identity first.
            let matches_live_identity = runtime
                .model()
                .is_ok_and(|model| model.ctx.profile.uid() == *uid);
            if matches_live_identity {
                let current = current_error_target(runtime, ui_state);
                if let Some(visible) = models::content_settings::clear_device_sync_error(&current) {
                    ui.emit(UiEvent::ContentSettingsSyncError(visible));
                }
            }
        }
        Event::UserPulledFromAPI { .. } => {
            // A profile modification refreshes the user through this same
            // success event; settle any in-flight manager operation with it
            // and acknowledge the completion to its submitter.
            if ui_state.consume_profile_manager_operation() {
                ui.emit(UiEvent::ProfileManagerCompleted);
            }
            let outcome = ui_state.consume_user_pull_success();
            if outcome.completed_refresh && ui_state.take_pending_sync() {
                // A refresh retained behind this one runs now.
                crate::app_session::dispatch_sync_now_actions(runtime, ui_state);
            }
        }
        Event::ProfileSwitched { uid } => {
            // Upstream core has already reset and re-synced its model
            // state for the newly active profile; mirror the cleanup
            // for desktop-side caches and restart the board flow.
            playback_selections.clear();
            community_addons.reset_for_profile_switch();
            crate::metadata_enrichment::clear();
            crate::models::addons::clear_pending_order();
            models::calendar::clear_sync_state();
            models::board::clear_sync_state();
            reset_content_settings_sync(ui, ui_state);
            models::details::clear_user_rating_sync_state();
            ui_state.set_guest_mode(false);
            let _ = ui_state.consume_profile_manager_operation();
            ui.emit(UiEvent::ProfileSwitchedCleanup);
            let transition = navigation.dispatch(NavigationIntent::SelectTab(Tab::Board));
            ui.emit(UiEvent::NavigationChanged(transition.after));
            ui_state.set_profile_picker_open(false);
            // A completed switch is also the PIN-verified unlock path.
            ui_state.set_profile_picker_locked(false);
            models::profiles_manager::record_profile_activity(
                runtime,
                ui_state,
                models::profiles_manager::now_ms(),
                true,
            );
            ui.emit(UiEvent::ProfilePickerState {
                open: false,
                locked: false,
                error: String::new(),
            });
            ui_state.begin_profile_addons_sync();
            let auth_key = runtime
                .model()
                .ok()
                .and_then(|model| model.ctx.profile.auth_key().cloned());
            // Upstream already dispatched its own `pull_addons_from_api`
            // for the new profile alongside this event (the
            // `Internal::ProfileSwitched` effect), so only track that pull
            // as this sync's in-flight pull instead of dispatching a second.
            let _ = ui_state.replace_inflight_addon_pull_with_profile(auth_key);
            for action in [ActionCtx::SyncLibraryWithAPI, ActionCtx::PullNotifications] {
                runtime.dispatch(RuntimeAction {
                    field: Some(AppModelField::Ctx),
                    action: Action::Ctx(action),
                });
            }
            // Per-account desktop secrets and ranking preferences follow
            // the newly active upstream user id from the event itself:
            // reading the stored profile here would race upstream's
            // asynchronous `push_profile_to_storage` for the switch.
            let scope_id = crate::profile_scope::scope_for_uid(uid.as_ref());
            let generation = crate::secure_settings::begin_scope_activation();
            let playback_selections = Arc::clone(playback_selections);
            let ui = ui.clone();
            core_env::spawn_on_runtime(async move {
                activate_secure_settings(&ui, &scope_id, generation).await;
                let ranking_mode_str =
                    crate::db::get_profile_setting(&scope_id, "stream-ranking-mode")
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| "Smart".to_owned());
                let ranking_mode = match ranking_mode_str.as_str() {
                    "Quality" => stream_ranking::RankingMode::Quality,
                    "Smallest" => stream_ranking::RankingMode::Smallest,
                    "Seeders" => stream_ranking::RankingMode::Seeders,
                    "Original" => stream_ranking::RankingMode::Original,
                    _ => stream_ranking::RankingMode::Smart,
                };
                playback_selections.set_ranking_mode(ranking_mode);
                let show_filtered = matches!(
                    crate::db::get_profile_setting(&scope_id, "stream-show-filtered").await,
                    Ok(Some(value)) if value == "true"
                );
                playback_selections.set_show_filtered(show_filtered);
                ui.emit(UiEvent::RankingSettings {
                    mode: ranking_mode_str,
                    show_filtered,
                });
                // Theme and home layout follow the switched-to profile
                // (default appearance when it saved no customization).
                crate::app_session::load_profile_customization_for_scope(&ui, Some(&scope_id))
                    .await;
                crate::app_session::refresh_integration_projection(&ui, &scope_id, None).await;
            });
        }
        Event::UserAddonsLocked { addons_locked } => {
            let can_manage_addons = runtime.model().map_or(true, |model| {
                models::profiles_manager::project_snapshot(&model).can_manage_addons
            });
            ui.emit(UiEvent::AddonPermissionsUpdated {
                addons_locked: *addons_locked,
                can_manage_addons,
            });
        }
        Event::UserLoggedOut { .. } => {
            // A cancelled auth attempt is retired into the FIFO queue
            // rather than forgotten (logout does not abort its core
            // future); its late completion, if core emits one, is
            // consumed as cancelled ahead of an identical retry.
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
                    field: Some(AppModelField::Ctx),
                    action: Action::Ctx(ActionCtx::PullAddonsFromAPI),
                });
            }
            // A refresh pull under the outgoing account will be discarded
            // by core without a completion; release its claim.
            ui_state.invalidate_inflight_refresh_user_pull();
            community_addons.reset_for_logout();
            reset_content_settings_sync(ui, ui_state);
            models::details::clear_user_rating_sync_state();
            // Desktop credential settings follow the now-signed-out
            // (guest) scope from the live identity on every transition.
            spawn_secure_settings_rebind(ui, live_profile_scope(runtime));
            ui_state.set_profile_picker_open(false);
            ui_state.set_profile_picker_locked(false);
            models::profiles_manager::clear_profile_lock_activity(runtime, ui_state);
            let _ = ui_state.consume_profile_manager_operation();
            if ui_state.take_pending_sync() {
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
                    // Fresh sign-in with multiple cloud profiles lands on
                    // the profile picker (matching upstream web).
                    let profile_count = runtime.model().map_or(0, |model| {
                        models::profiles_manager::project_snapshot(&model)
                            .profiles
                            .len()
                    });
                    // Fresh sign-in starts a full idle window, unlocked.
                    ui_state.set_profile_picker_locked(false);
                    models::profiles_manager::record_profile_activity(
                        runtime,
                        ui_state,
                        models::profiles_manager::now_ms(),
                        true,
                    );
                    if profile_count > 1 {
                        ui_state.set_profile_picker_open(true);
                        ui.emit(UiEvent::ProfilePickerState {
                            open: true,
                            locked: false,
                            error: String::new(),
                        });
                    }
                    // The newly installed account supersedes any refresh pull
                    // in flight for the previous one, whose completion core
                    // will discard silently; release its claim.
                    ui_state.invalidate_inflight_refresh_user_pull();
                    // Bind desktop credential settings to the newly
                    // signed-in identity from the live model.
                    spawn_secure_settings_rebind(ui, live_profile_scope(runtime));
                }
            }
        }
        Event::UserAccountDeleted { .. } => {
            ui_state.set_profile_picker_locked(false);
            ui_state.set_profile_picker_open(false);
            models::profiles_manager::clear_profile_lock_activity(runtime, ui_state);
            community_addons.reset_for_logout();
            reset_content_settings_sync(ui, ui_state);
            spawn_secure_settings_rebind(ui, live_profile_scope(runtime));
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
                let outcome = ui_state.consume_user_pull_failure();
                if outcome.completed_refresh && ui_state.take_pending_sync() {
                    // A refresh retained behind this one runs now.
                    crate::app_session::dispatch_sync_now_actions(runtime, ui_state);
                }
                // A failed profile create/update/delete surfaces here: the
                // modification's follow-up user fetch reports its failure
                // as a user-pull error. Attribute it to the picker (which
                // clears its loading state on `ProfileManagerError`)
                // instead of the global error surface.
                if ui_state.consume_profile_manager_operation() {
                    let message = format_ctx_error(error);
                    tracing::warn!(%message, "profile manager operation failed");
                    ui.emit(UiEvent::ProfileManagerError(message));
                    return;
                }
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
            Event::ProfileSwitched { .. } => {
                // Wrong PIN or another upstream switch failure: keep the
                // picker open and surface the reason there.
                let _ = ui_state.consume_profile_manager_operation();
                let message = format_ctx_error(error);
                tracing::warn!(%message, "profile switch failed");
                ui.emit(UiEvent::ProfileManagerError(format!(
                    "Could not switch profile: {message}"
                )));
            }
            Event::UserPushedToAPI { .. } => {
                // Logged-out profile modifications and failed profile-data
                // fetches report through this source; while a manager
                // operation is in flight or the picker is open, surface
                // the failure in the picker rather than discarding it.
                let manager_operation = ui_state.consume_profile_manager_operation();
                if manager_operation || ui_state.profile_picker_open() {
                    let message = format_ctx_error(error);
                    tracing::warn!(%message, "profile manager operation failed");
                    ui.emit(UiEvent::ProfileManagerError(message));
                } else if matches!(error, CtxError::Other(OtherError::UserNotLoggedIn)) {
                    tracing::debug!("ignored user push while logged out");
                } else {
                    let message = format_ctx_error(error);
                    tracing::warn!(%message, "user push failed");
                    ui.emit(UiEvent::CoreError(message));
                }
            }
            Event::ContentSettingsPushedToAPI => {
                // Local customization stays applied; only the cloud copy
                // failed, with a manual retry available.
                let message = match error {
                    CtxError::Other(OtherError::PremiumAccessRequired) => {
                        "Catalog customization sync requires an entitled account.".to_owned()
                    }
                    CtxError::Other(OtherError::UserNotLoggedIn) => {
                        "Sign in to sync catalog customization.".to_owned()
                    }
                    _ => format!(
                        "Could not sync catalog customization: {}",
                        format_ctx_error(error)
                    ),
                };
                tracing::warn!(%message, "content settings cloud sync failed");
                let current = current_error_target(runtime, ui_state);
                let failed_target = submitted_cloud_save_target(runtime, ui_state, &current);
                let visible = models::content_settings::record_cloud_sync_error(
                    message,
                    failed_target,
                    &current,
                );
                ui.emit(UiEvent::ContentSettingsSyncError(visible));
            }
            Event::CatalogsPushedToStorage { .. } => {
                let message = format!(
                    "Could not save catalog customization on this device: {}",
                    format_ctx_error(error)
                );
                tracing::warn!(%message, "content settings storage push failed");
                let current = current_error_target(runtime, ui_state);
                let visible = models::content_settings::record_device_sync_error(message, &current);
                ui.emit(UiEvent::ContentSettingsSyncError(visible));
            }
            Event::MetaItemRated { .. } => {
                // Upstream already stored the failure in `rating_info`;
                // the user-rating projection surfaces it on the details
                // page, so keep it off the global error banner. Never log
                // the raw error: rating requests carry the auth token in
                // the URL query.
                tracing::warn!("rating update failed");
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
            profiles_manager: stremio_core::models::profiles_manager::ProfilesManager::default(),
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
    fn stream_loading_count_excludes_hidden_providers() {
        use stremio_core::{
            models::common::{Loadable, ResourceLoadable},
            types::{
                addon::{Descriptor, ResourcePath, ResourceRequest},
                content_settings::{
                    ContentSettings, ContentSettingsBucket, ContentSettingsGroup,
                    ContentSettingsKey,
                },
                resource::Stream,
            },
        };

        let addon_a = crate::models::fixture_addon(
            "https://addon-a.example/manifest.json",
            "Addon A",
            serde_json::json!([]),
        );
        let addon_b = crate::models::fixture_addon(
            "https://addon-b.example/manifest.json",
            "Addon B",
            serde_json::json!([]),
        );
        let loading = |addon: &Descriptor| ResourceLoadable::<Vec<Stream>> {
            request: ResourceRequest {
                base: addon.transport_url.clone(),
                path: ResourcePath {
                    resource: "stream".to_owned(),
                    r#type: "movie".to_owned(),
                    id: "tt1".to_owned(),
                    extra: vec![],
                },
            },
            content: Some(Loadable::Loading),
        };
        let streams = vec![loading(&addon_a), loading(&addon_b)];
        let addons = vec![addon_a.clone(), addon_b];

        assert_eq!(
            super::visible_stream_loading_count(
                &streams,
                &addons,
                &ContentSettingsBucket::new(None),
            ),
            2,
            "visible loading providers count"
        );

        let mut hidden_bucket = ContentSettingsBucket::new(None);
        hidden_bucket.items.insert(
            ContentSettingsKey::from((&ContentSettingsGroup::Streams, &addon_a)),
            ContentSettings {
                group: ContentSettingsGroup::Streams,
                position: 0,
                hidden: true,
                title: None,
            },
        );
        assert_eq!(
            super::visible_stream_loading_count(&streams, &addons, &hidden_bucket),
            1,
            "a hidden provider's pending request is excluded while the visible one counts"
        );
    }

    #[test]
    fn empty_board_waits_for_profile_addons_to_settle() {
        let _board_guard = crate::models::board::BOARD_SYNC_TEST_LOCK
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
        let _board_guard = crate::models::board::BOARD_SYNC_TEST_LOCK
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
        );

        handle_core_event(
            &Event::Error {
                error: CtxError::Other(OtherError::UserNotLoggedIn),
                source: Box::new(Event::UserPulledFromAPI { uid: None }),
            },
            &runtime,
            &ui,
            &ui_state,
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
        // The logout handler resets content-settings sync state.
        let _sync_guard = crate::models::content_settings::SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
        );

        assert!(!ui_state.has_cancelled_auth());
        assert!(ui_state.begin_auth(auth_request));
    }

    #[test]
    fn guest_mode_is_not_overwritten_by_auth_projection() {
        let ui_state = AppUiState::new();
        ui_state.set_guest_mode(true);
        let mut last_auth_projection = Some((String::new(), None));

        let auth_update = super::auth_update_for_projection(
            Some(("viewer@example.com".to_owned(), None)),
            &ui_state,
            &mut last_auth_projection,
        );

        assert_eq!(auth_update, None);
        assert!(ui_state.guest_mode());
        assert_eq!(last_auth_projection, Some((String::new(), None)));

        let authenticated_state = AppUiState::new();
        let mut last_auth_projection = None;
        let projection = ("viewer@example.com".to_owned(), None);
        assert_eq!(
            super::auth_update_for_projection(
                Some(projection.clone()),
                &authenticated_state,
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
    fn late_outgoing_addon_completion_after_claim_replacement_does_not_settle_sync() {
        let _board_guard = crate::models::board::BOARD_SYNC_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The profile-switch handler also resets content-settings state.
        let _sync_guard = crate::models::content_settings::SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::models::board::clear_sync_state();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime_with_selected_board();
        let uid = runtime.model().expect("model read").ctx.profile.uid();

        // Outgoing standalone pull in flight (guest: no auth key). The
        // profile switch's own sync begins behind it.
        assert!(ui_state.try_claim_standalone_addon_pull(None));
        ui_state.begin_profile_addons_sync();
        assert!(!ui_state.arm_profile_addons_pull(None));

        handle_core_event(
            &Event::ProfileSwitched { uid },
            &runtime,
            &ui,
            &ui_state,
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
        );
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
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
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
        );
        // The replacement pull's success completes through the board
        // sync, which settles the profile sync.
        assert!(!ui_state.profile_addons_sync_pending());
    }

    #[test]
    fn profile_manager_failures_surface_as_manager_errors() {
        let runtime = test_runtime();
        let navigation = crate::navigation::NavigationController::new(0);
        let playback = Arc::new(crate::playback::PlaybackSelections::default());
        let community = crate::community_addons::CommunityAddonsController::new();

        // A failed create/update/delete reports as a user-pull error (the
        // modification's follow-up fetch): with a manager operation in
        // flight it must surface in the picker, clearing the frontend's
        // loading state, instead of the global error surface.
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        assert!(ui_state.begin_profile_manager_operation());
        handle_core_event(
            &Event::Error {
                error: CtxError::API(APIError {
                    code: 2,
                    message: "Profile name is too short".to_owned(),
                }),
                source: Box::new(Event::UserPulledFromAPI { uid: None }),
            },
            &runtime,
            &ui,
            &ui_state,
            &navigation,
            &playback,
            &community,
        );
        assert!(
            !ui_state.profile_manager_operation_in_flight(),
            "the failed operation's claim is consumed"
        );
        {
            let recorded = events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(recorded.len(), 1);
            assert!(matches!(
                &recorded[0],
                UiEvent::ProfileManagerError(message) if message == "Profile name is too short"
            ));
        }
    }

    #[test]
    fn profile_manager_push_failure_surfaces_only_for_manager_operations() {
        let runtime = test_runtime();
        let navigation = crate::navigation::NavigationController::new(0);
        let playback = Arc::new(crate::playback::PlaybackSelections::default());
        let community = crate::community_addons::CommunityAddonsController::new();

        // A logged-out modification reports as a user-push error that was
        // previously discarded entirely; in flight it must still surface.
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        assert!(ui_state.begin_profile_manager_operation());
        handle_core_event(
            &Event::Error {
                error: CtxError::Other(OtherError::UserNotLoggedIn),
                source: Box::new(Event::UserPushedToAPI { uid: None }),
            },
            &runtime,
            &ui,
            &ui_state,
            &navigation,
            &playback,
            &community,
        );
        {
            let recorded = events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(recorded.len(), 1);
            assert!(matches!(
                &recorded[0],
                UiEvent::ProfileManagerError(message) if message == "User is not logged in"
            ));
        }

        // Without an in-flight operation (or open picker), the same
        // failures keep their existing global routing.
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        handle_core_event(
            &Event::Error {
                error: CtxError::API(APIError {
                    code: 2,
                    message: "Profile name is too short".to_owned(),
                }),
                source: Box::new(Event::UserPulledFromAPI { uid: None }),
            },
            &runtime,
            &ui,
            &ui_state,
            &navigation,
            &playback,
            &community,
        );
        handle_core_event(
            &Event::Error {
                error: CtxError::Other(OtherError::UserNotLoggedIn),
                source: Box::new(Event::UserPushedToAPI { uid: None }),
            },
            &runtime,
            &ui,
            &ui_state,
            &navigation,
            &playback,
            &community,
        );
        {
            let recorded = events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(recorded.len(), 1);
            assert!(matches!(
                &recorded[0],
                UiEvent::CoreError(message) if message == "Profile name is too short"
            ));
        }
    }

    #[test]
    fn emits_logged_out_on_account_deleted() {
        // The account-deleted handler resets content-settings sync state.
        let _sync_guard = crate::models::content_settings::SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();

        handle_core_event(
            &Event::UserAccountDeleted { uid: None },
            &runtime,
            &ui,
            &ui_state,
            &crate::navigation::NavigationController::new(0),
            &Arc::new(crate::playback::PlaybackSelections::default()),
            &crate::community_addons::CommunityAddonsController::new(),
        );

        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(recorded.len(), 2);
        assert!(matches!(recorded[0], UiEvent::Loading(false)));
        assert!(matches!(recorded[1], UiEvent::LoggedOut));
    }

    #[test]
    fn content_settings_push_errors_track_kind_and_success_clears_only_its_kind() {
        let _sync_guard = crate::models::content_settings::SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::models::content_settings::clear_sync_state();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();
        let navigation = crate::navigation::NavigationController::new(0);
        let playback_selections = Arc::new(crate::playback::PlaybackSelections::default());
        let community_addons = crate::community_addons::CommunityAddonsController::new();
        let dispatch = |event: &Event| {
            handle_core_event(
                event,
                &runtime,
                &ui,
                &ui_state,
                &navigation,
                &playback_selections,
                &community_addons,
            );
        };

        // Storage failure surfaces a device-local message.
        dispatch(&Event::Error {
            error: CtxError::Env(EnvError::StorageUnavailable),
            source: Box::new(Event::CatalogsPushedToStorage { uid: None }),
        });
        // Cloud failure while logged out surfaces a sign-in message.
        dispatch(&Event::Error {
            error: CtxError::Other(OtherError::UserNotLoggedIn),
            source: Box::new(Event::ContentSettingsPushedToAPI),
        });
        // Repeating the same failure is a new attempt and re-emits; the
        // frontend suppresses it while the banner is already showing,
        // and shows it again after a dismiss.
        dispatch(&Event::Error {
            error: CtxError::Other(OtherError::UserNotLoggedIn),
            source: Box::new(Event::ContentSettingsPushedToAPI),
        });

        {
            let recorded = events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(recorded.len(), 3);
            assert!(matches!(
                &recorded[0],
                UiEvent::ContentSettingsSyncError(message)
                    if message == "Could not save catalog customization on this device: Storage is not available"
            ));
            assert!(matches!(
                &recorded[1],
                UiEvent::ContentSettingsSyncError(message)
                    if message == "Sign in to sync catalog customization."
            ));
            assert!(matches!(
                &recorded[2],
                UiEvent::ContentSettingsSyncError(message)
                    if message == "Sign in to sync catalog customization."
            ));
        }

        // A successful cloud push clears only the cloud error: the
        // device-save error remains visible. A second cloud success
        // finds nothing left to clear.
        dispatch(&Event::ContentSettingsPushedToAPI);
        dispatch(&Event::ContentSettingsPushedToAPI);

        {
            let recorded = events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(recorded.len(), 4);
            assert!(matches!(
                &recorded[3],
                UiEvent::ContentSettingsSyncError(message)
                    if message == "Could not save catalog customization on this device: Storage is not available"
            ));
        }

        // A successful storage push for the live identity finally clears
        // the device error.
        dispatch(&Event::CatalogsPushedToStorage { uid: None });

        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(recorded.len(), 5);
        assert!(matches!(
            &recorded[4],
            UiEvent::ContentSettingsSyncError(message) if message.is_empty()
        ));
        crate::models::content_settings::clear_sync_state();
    }

    #[test]
    fn cloud_completions_bind_to_submitted_profile_not_current_editor() {
        let _sync_guard = crate::models::content_settings::SYNC_STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::models::content_settings::clear_sync_state();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let runtime = test_runtime();
        let navigation = crate::navigation::NavigationController::new(0);
        let playback_selections = Arc::new(crate::playback::PlaybackSelections::default());
        let community_addons = crate::community_addons::CommunityAddonsController::new();
        let dispatch = |event: &Event| {
            handle_core_event(
                event,
                &runtime,
                &ui,
                &ui_state,
                &navigation,
                &playback_selections,
                &community_addons,
            );
        };
        let sub = Some("sub-1".to_owned());
        let last_visible = |events: &Arc<Mutex<Vec<UiEvent>>>| {
            let recorded = events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            recorded.last().map(|event| match event {
                UiEvent::ContentSettingsSyncError(message) => message.clone(),
                other => panic!("expected sync error event, got {other:?}"),
            })
        };
        let cloud_error = |message: &str| Event::Error {
            error: CtxError::API(APIError {
                code: 2,
                message: message.to_owned(),
            }),
            source: Box::new(Event::ContentSettingsPushedToAPI),
        };

        // The editor target is the active profile (None) when both
        // completions surface, but the saves were submitted for a
        // sub-profile and then the active profile respectively.
        ui_state.note_content_settings_cloud_save(sub.clone());
        dispatch(&cloud_error("sub boom"));
        assert_eq!(
            crate::models::content_settings::visible_sync_error(&sub),
            "Could not sync catalog customization: sub boom",
            "failure is recorded against the submitted sub-profile"
        );
        assert_eq!(
            last_visible(&events).as_deref(),
            Some(""),
            "the sub-profile failure is not visible on the active profile"
        );

        ui_state.note_content_settings_cloud_save(None);
        dispatch(&cloud_error("active boom"));
        assert_eq!(
            crate::models::content_settings::visible_sync_error(&None),
            "Could not sync catalog customization: active boom"
        );
        assert_eq!(
            crate::models::content_settings::visible_sync_error(&sub),
            "Could not sync catalog customization: sub boom",
            "active failure does not overwrite the sub-profile failure"
        );

        // A successful sub-profile save clears only that profile's
        // error; the visible error is still the active profile's.
        ui_state.note_content_settings_cloud_save(sub.clone());
        dispatch(&Event::ContentSettingsPushedToAPI);
        assert_eq!(
            crate::models::content_settings::visible_sync_error(&sub),
            "",
            "submitted sub-profile success clears its own error"
        );
        assert_eq!(
            last_visible(&events).as_deref(),
            Some("Could not sync catalog customization: active boom"),
            "visibility still follows the current editor target"
        );

        // With nothing outstanding, a completion falls back to the
        // current editor target as before.
        dispatch(&Event::ContentSettingsPushedToAPI);
        assert_eq!(
            crate::models::content_settings::visible_sync_error(&None),
            "",
            "unrecorded completion clears the current target"
        );
        crate::models::content_settings::clear_sync_state();
    }
}
