//! UI-agnostic application session lifecycle and top-level domain controllers.
//!
//! [`AppSession`] owns startup initialization, embedded `stream-server`
//! orchestration, storage hydration, profile switching, integrations, backups,
//! diagnostics, stream actions, playback engines, and graceful shutdown.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Context as _;
use core_env::DesktopEnv;
use stremio_core::{
    constants::{
        CONTENT_SETTINGS_STORAGE_KEY, DISMISSED_EVENTS_STORAGE_KEY, LIBRARY_RECENT_STORAGE_KEY,
        LIBRARY_STORAGE_KEY, NOTIFICATIONS_STORAGE_KEY, PROFILE_STORAGE_KEY,
        SEARCH_HISTORY_STORAGE_KEY, STREAM_PRESETS_STORAGE_KEY, STREAMING_SERVER_URLS_STORAGE_KEY,
        STREAMS_STORAGE_KEY,
    },
    models::{
        calendar::Calendar,
        catalog_with_filters::CatalogWithFilters,
        catalogs_with_extra::CatalogsWithExtra,
        common::Loadable,
        continue_watching_preview::ContinueWatchingPreview,
        ctx::Ctx,
        installed_addons_with_filters::{InstalledAddonsRequest, InstalledAddonsWithFilters},
        library_with_filters::{
            ContinueWatchingFilter, LibraryRequest, LibraryWithFilters, NotRemovedFilter, Sort,
        },
        local_search::LocalSearch,
        player::Player,
        streaming_server::StreamingServer,
    },
    runtime::{
        Env, Runtime, RuntimeAction,
        msg::{Action, ActionCtx, ActionLoad, ActionStreamingServer, CreateTorrentArgs},
    },
    types::{addon::Descriptor, resource::MetaItemPreview},
};

use crate::{
    app_model::{AppModel, AppModelField},
    backup,
    community_addons::CommunityAddonsController,
    config::{self, DEFAULT_HOVER_PREVIEW_DELAY_MS},
    customization, db, deep_link, diagnostics, discord,
    downloads::{self, DownloadManager, DownloadSource, DownloadSourceKind},
    event_loop::{self, HoverPreviewController},
    image_cache, integrations,
    local_library::LocalLibraryController,
    lock_handler,
    media_session::MediaSession,
    metadata_enrichment,
    models::{
        self,
        addons::AddonsController,
        auth::AuthController,
        board::BoardController,
        calendar::CalendarController,
        details::DetailsController,
        discover::DiscoverController,
        library::LibraryController,
        search::SearchController,
        settings::{SettingsBootstrapView, SettingsController},
    },
    navigation::{NavigationController, NavigationIntent, Tab},
    network_tools, paths,
    playback::PlaybackSelections,
    profiles, secure_settings,
    single_instance::AppCommand,
    ui::{
        PlayerOpeningView, ProfileItemView, StartupConfigView, ThemeAppearanceUpdate, UiEvent,
        UiHandle,
    },
    ui_state::AppUiState,
    updater::{self, InstallerRequest, UpdaterHandle},
};

/// Holds the hydrated `stremio-core` storage buckets read during startup.
pub struct StartupStorage {
    pub profile: stremio_core::types::profile::Profile,
    pub library: stremio_core::types::library::LibraryBucket,
    pub streams_bucket: stremio_core::types::streams::StreamsBucket,
    pub content_settings: stremio_core::types::content_settings::ContentSettingsBucket,
    pub stream_presets: stremio_core::types::stream_presets::StreamPresetsBucket,
    pub server_urls: stremio_core::types::server_urls::ServerUrlsBucket,
    pub notifications: stremio_core::types::notifications::NotificationsBucket,
    pub search_history: stremio_core::types::search_history::SearchHistoryBucket,
    pub dismissed_events: stremio_core::types::events::DismissedEventsBucket,
}

/// Parameters supplied by a frontend shell to bootstrap [`AppSession`].
pub struct SessionStartOptions {
    pub ui: UiHandle,
    pub navigation: NavigationController,
    pub ui_state: Arc<AppUiState>,
    pub initial_command: Option<AppCommand>,
    pub commands: tokio::sync::mpsc::UnboundedReceiver<AppCommand>,
    pub profile_selection_rx: tokio::sync::mpsc::UnboundedReceiver<(String, String)>,
    pub media_session: Arc<MediaSession>,
    pub updater_installer_request: InstallerRequest,
}

static PENDING_CREDENTIAL_RETRY_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Rust's saturating float-to-integer cast preserves the validated bandwidth setting semantics"
)]
fn mbps_to_bytes_per_second(mbps: f64) -> u64 {
    (mbps * 1_000_000.0 / 8.0) as u64
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the displayed bandwidth value is approximate to one decimal place"
)]
fn format_bandwidth_mbps(bytes_per_second: u64) -> String {
    format!("{:.1}", bytes_per_second as f64 * 8.0 / 1_000_000.0)
}

async fn run_pending_credential_delete_retry_loop() {
    for delay_secs in [15_u64, 30, 60, 120] {
        tokio::time::sleep(std::time::Duration::from_secs(delay_secs)).await;
        if !core_env::flush_pending_credential_deletes().await {
            return;
        }
    }
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(300)).await;
        if !core_env::flush_pending_credential_deletes().await {
            return;
        }
    }
}

fn schedule_pending_credential_delete_retry() {
    if PENDING_CREDENTIAL_RETRY_ACTIVE
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    tokio::spawn(async {
        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                PENDING_CREDENTIAL_RETRY_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        let reset = ResetGuard;
        run_pending_credential_delete_retry_loop().await;
        drop(reset);
        if core_env::has_pending_credential_deletes().await {
            schedule_pending_credential_delete_retry();
        }
    });
}

fn maybe_flush_pending_credential_deletes() {
    if PENDING_CREDENTIAL_RETRY_ACTIVE.load(std::sync::atomic::Ordering::Acquire) {
        tokio::spawn(async {
            let _ = core_env::flush_pending_credential_deletes().await;
        });
    }
}

/// Controller for creating, deleting, and live-switching local profiles.
#[derive(Clone)]
pub struct ProfileController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    playback_selections: Arc<PlaybackSelections>,
    navigation: NavigationController,
    download_manager: Arc<DownloadManager>,
    community_addons: CommunityAddonsController,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
    limiter: Arc<profiles::PinAttemptLimiter>,
    pending_confirmation: Arc<Mutex<Option<String>>>,
    switch_lock: Arc<tokio::sync::Mutex<()>>,
}

impl ProfileController {
    #[expect(
        clippy::too_many_lines,
        reason = "profile switching is one ordered workflow spanning authorization, persistence, runtime replacement, and UI projection"
    )]
    #[expect(
        clippy::single_match_else,
        reason = "the token and tokenless arms dispatch different core actions in one ordered workflow"
    )]
    pub fn select_profile(&self, profile_id: &str, pin: &str) {
        let Ok(target_id) = profiles::ProfileId::parse(profile_id.to_owned()) else {
            return;
        };
        let target_id_string = target_id.as_str().to_owned();
        if self.navigation.is_player_visible() {
            let mut pending = self
                .pending_confirmation
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if pending.as_deref() != Some(target_id.as_str()) {
                *pending = Some(target_id_string);
                self.ui.emit(UiEvent::ProfilePickerState {
                    open: true,
                    error: "Playback will stop. Select this profile again to confirm.".to_owned(),
                });
                return;
            }
            *pending = None;
        }

        let runtime = Arc::clone(&self.runtime);
        let playback_selections = Arc::clone(&self.playback_selections);
        let navigation = self.navigation.clone();
        let download_manager = Arc::clone(&self.download_manager);
        let community_addons = self.community_addons.clone();
        let limiter = Arc::clone(&self.limiter);
        let ui = self.ui.clone();
        let ui_state = Arc::clone(&self.ui_state);
        let switch_lock = Arc::clone(&self.switch_lock);
        let pin = pin.to_owned();

        tokio::spawn(async move {
            let _switch_guard = switch_lock.lock().await;
            // Generation this selection armed (if it got that far):
            // the failure path below may only release its own barrier,
            // never a still-running earlier switch's.
            let mut armed_generation: Option<u64> = None;
            let result = async {
                let previous_id = profiles::active_profile_id().await?;
                if previous_id == target_id
                    && !ui_state.failed_profile_restore_matches(
                        target_id.as_str(),
                        ui_state.profile_generation(),
                    )
                {
                    return Ok::<_, anyhow::Error>((previous_id, None, None, 0, false));
                }
                // (When a failed restore for this already-persisted
                // profile is still owed, fall through: the normal
                // switch path re-prepares its secrets/scope and
                // reconciles instead of no-oping.)
                let all_profiles = profiles::list_profiles().await?;
                let target = all_profiles
                    .iter()
                    .find(|profile| profile.id == target_id)
                    .ok_or(profiles::ProfileError::NotFound)?;
                if target.has_pin {
                    profiles::verify_pin(&target_id, &pin, &limiter).await?;
                }
                let target_core_profile = core_env::load_profile_scope(target_id.as_str())
                    .await
                    .map_err(|error| anyhow::anyhow!(error.to_string()))?
                    .unwrap_or_default();
                let prepared_secure = secure_settings::prepare_profile(target_id.as_str(), None)
                    .await
                    .map_err(|error| anyhow::anyhow!(error.to_string()))?;
                // Arm the refresh barrier before the persisted
                // selection and storage scope change: from here until
                // the target account is installed (or rollback
                // finishes) a manual refresh must not dispatch against
                // the still-installed outgoing account, because its
                // storage writes would resolve under the target scope.
                let generation = ui_state.arm_switch_barrier();
                armed_generation = Some(generation);
                profiles::set_active_profile(&target_id).await?;
                // The persisted selection committed: this successor
                // now owns the switch barrier and the predecessor
                // arm snapshot is no longer restorable.
                ui_state.commit_switch_arm(generation);
                // Secrets commit + scope write under the transition
                // lock, serialized against failed-switch rollback.
                ui_state.commit_prepared_profile_scope(prepared_secure, target_id.as_str());
                if let Err(error) = download_manager.pause_profile(previous_id.as_str()).await {
                    tracing::warn!(%error, "could not pause every previous-profile download");
                }
                let token = target_core_profile.auth_key().cloned();
                let switch_uid = target_core_profile.uid();
                Ok((previous_id, token, switch_uid, generation, true))
            }
            .await;

            match result {
                Ok((_previous_id, _token, _target_uid, _generation, false)) => {
                    ui.emit(UiEvent::ProfilePickerState {
                        open: false,
                        error: String::new(),
                    });
                }
                Ok((previous_id, token, switch_uid, generation, true)) => {
                    playback_selections.clear();
                    metadata_enrichment::clear();
                    community_addons.reset_for_profile_switch();
                    crate::models::addons::clear_pending_order();
                    let ranking_mode_str = profiles::setting(&target_id, "stream-ranking-mode")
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
                        profiles::setting(&target_id, "stream-show-filtered").await,
                        Ok(Some(value)) if value == "true"
                    );
                    playback_selections.set_show_filtered(show_filtered);
                    ui.emit(UiEvent::RankingSettings {
                        mode: ranking_mode_str,
                        show_filtered,
                    });
                    models::calendar::clear_sync_state();
                    models::board::clear_sync_state();
                    ui_state.set_guest_mode(false);
                    // The generation was already advanced and the
                    // projection barrier armed before the persisted
                    // selection/scope change (see `arm_switch_barrier`
                    // above), so a queued pre-switch model update in
                    // between cannot cache the old profile's auth under
                    // the new generation. Cancelling the auth attempt
                    // now keeps its barrier held until it settles.
                    let cancelled_auth = ui_state.cancel_auth_attempt();
                    ui_state.begin_profile_addons_sync();
                    ui.emit(UiEvent::ProfileSwitchedCleanup);
                    let transition = navigation.dispatch(NavigationIntent::SelectTab(Tab::Board));
                    ui.emit(UiEvent::NavigationChanged(transition.after));

                    ui.emit(UiEvent::ProfilePickerState {
                        open: false,
                        error: String::new(),
                    });
                    let has_token = token.is_some();
                    if has_token {
                        // The previous account is still installed until the pull
                        // finishes; defer library/notification sync and the
                        // add-on pull until then (see the UserPulledFromAPI
                        // handling in the event loop), so neither reads the
                        // outgoing account's key under the new local scope.
                        ui_state.begin_post_user_pull_sync(
                            generation,
                            switch_uid,
                            Some(previous_id.as_str().to_owned()),
                        );
                    }
                    let mut tokenless_addon_ready = false;
                    match token {
                        Some(token) => {
                            // Serialize behind any in-flight user pull (e.g. a
                            // refresh started before the switch): core reports
                            // no request identity on completion, so the queued
                            // pull is dispatched by the event loop only once
                            // the in-flight completion has been consumed.
                            let dispatch_runtime = Arc::clone(&runtime);
                            let dispatch_token = token.clone();
                            ui_state.claim_switch_user_pull_and_dispatch(
                                token,
                                generation,
                                target_id.as_str(),
                                move || {
                                    dispatch_runtime.dispatch(RuntimeAction {
                                        field: None,
                                        action: Action::Ctx(ActionCtx::PullUserFromAPI {
                                            token: Some(dispatch_token),
                                        }),
                                    });
                                },
                            );
                        }
                        None => {
                            // Retire the superseded switch ticket as this
                            // tokenless selection starts: no token pull
                            // will resolve it, and the generation check
                            // inside keeps a newer switch's ticket safe.
                            ui_state.begin_tokenless_profile_selection(target_id.as_str());
                            // A cancelled login still running in core must
                            // settle before the logout: dispatching Logout
                            // now would suppress its completion and let a
                            // later identical retry be completed by the old
                            // attempt. Registration is atomic against the
                            // attempt's settlement — if it already settled
                            // after the cancel above, deferring would strand
                            // a flag no completion consumes, so dispatch the
                            // guest logout immediately instead, unless the
                            // settle handler already dispatched one.
                            // The guest logout is owned as pending
                            // state, dispatched only when no switch
                            // pull is in flight and no cancelled login
                            // is running: core would otherwise accept
                            // a superseded explicit-token pull's result
                            // after the logout and install that account
                            // under the guest scope. The pull-completion
                            // and auth-settle handlers dispatch it (and
                            // the add-on pull below) when it becomes
                            // ready.
                            ui_state.store_pending_guest_logout(generation);
                            let tokenless_logout_deferred = cancelled_auth.is_some()
                                && ui_state.defer_logout_until_auth_settles();
                            if tokenless_logout_deferred {
                                // The settle handler dispatches the
                                // (local-only) guest logout and then
                                // claims/dispatches the add-on pull.
                            } else if ui_state.take_logout_dispatched_on_auth_settle(generation) {
                                // Only a logout dispatched for this
                                // selection's generation satisfies it.
                                ui_state.clear_pending_guest_logout_for(generation);
                                tokenless_addon_ready = true;
                            } else {
                                let dispatch_runtime = Arc::clone(&runtime);
                                let dispatch_ui_state = Arc::clone(&ui_state);
                                tokenless_addon_ready = ui_state
                                    .dispatch_pending_guest_logout_if_ready(move || {
                                        crate::event_loop::dispatch_local_guest_logout(
                                            &dispatch_runtime,
                                        );
                                        dispatch_ui_state
                                            .note_logout_dispatched_on_auth_settle(generation);
                                    });
                            }
                        }
                    }
                    if !has_token && tokenless_addon_ready {
                        // The guest logout was dispatched first (here
                        // or by the cancelled attempt's settle
                        // handler), so core installs the default
                        // profile before processing this pull; its
                        // completion settles the add-on loading state.
                        // When the logout is not ready yet, the pull
                        // is neither claimed nor queued here: the
                        // obligation stays with the pending guest
                        // logout, whose dispatch sites claim/dispatch
                        // it once the guest profile is installed.
                        if ui_state.arm_profile_addons_pull(None) {
                            runtime.dispatch(RuntimeAction {
                                field: Some(AppModelField::Ctx),
                                action: Action::Ctx(ActionCtx::PullAddonsFromAPI),
                            });
                        }
                    }
                    trigger_initial_load(&runtime);
                    ui_state.set_addon_details_open(false);
                    refresh_profile_projection(&ui, None).await;

                    let _ = download_manager.resume_profile(target_id.as_str()).await;
                    downloads::project_active_profile(ui.clone()).await;
                    refresh_integration_projection(&ui, &target_id, None).await;
                    load_profile_customization(&ui, &target_id).await;
                    maybe_flush_pending_credential_deletes();
                }
                Err(error) => {
                    // Release only the barrier this selection armed,
                    // and only if it armed one: failing before arming
                    // (e.g. a wrong PIN for a later profile) must not
                    // clear an earlier switch's still-active barrier.
                    if let Some(generation) = armed_generation
                        && !ui_state.rollback_failed_switch_arm(generation)
                    {
                        // Already committed (or superseded): fall back
                        // to releasing only this generation's marker.
                        ui_state.release_switch_pending_for(generation);
                        ui_state.end_auth_projection_barrier_for(generation);
                    }
                    ui.emit(UiEvent::ProfilePickerState {
                        open: true,
                        error: error.to_string(),
                    });
                }
            }
        });
    }

    pub fn open_picker(&self) {
        let ui = self.ui.clone();
        tokio::spawn(async move {
            refresh_profile_projection(&ui, None).await;
            ui.emit(UiEvent::ProfilePickerState {
                open: true,
                error: String::new(),
            });
        });
    }

    pub fn close_picker(&self) {
        self.ui.emit(UiEvent::ProfilePickerState {
            open: false,
            error: String::new(),
        });
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "clear_pin mirrors a distinct checkbox in the legacy profile editor API"
    )]
    pub fn update_profile(
        &self,
        profile_id: &str,
        name: &str,
        role: &str,
        new_pin: &str,
        clear_pin: bool,
        owner_pin: &str,
    ) {
        let limiter = Arc::clone(&self.limiter);
        let ui = self.ui.clone();
        let profile_id = profile_id.to_owned();
        let name = name.to_owned();
        let new_pin = new_pin.to_owned();
        let owner_pin = owner_pin.to_owned();
        let role = role.to_owned();
        tokio::spawn(async move {
            let result: Result<(), profiles::ProfileError> = async {
                let profile_id = profiles::ProfileId::parse(profile_id)?;
                let role = match role.as_str() {
                    "Owner" => profiles::ProfileRole::Owner,
                    "Kids" => profiles::ProfileRole::Kids,
                    "Standard" => profiles::ProfileRole::Standard,
                    _ => return Err(profiles::ProfileError::InvalidRole),
                };
                let pin_update = if clear_pin {
                    profiles::ProfilePinUpdate::Clear
                } else if !new_pin.is_empty() {
                    profiles::ProfilePinUpdate::Set(&new_pin)
                } else {
                    profiles::ProfilePinUpdate::Keep
                };
                profiles::validate_profile_edit(&name, pin_update)?;
                // Deferred enrollment: if no owner has a PIN yet, the
                // supplied PIN becomes the enrollment candidate, but
                // it is committed only after the edit succeeds — a
                // rejected edit (e.g. demoting the last owner) must
                // not leave a newly enrolled PIN behind.
                let authorization =
                    profiles::authorize_owner_pin_deferred(&owner_pin, &limiter).await?;
                // The edit and any first-time owner PIN enrollment
                // commit in one transaction: success is reported only
                // after both writes commit, and a failure of either
                // leaves both unchanged.
                let enroll_pin = match &authorization {
                    profiles::OwnerPinAuthorization::Enroll(_) => Some(owner_pin.as_str()),
                    profiles::OwnerPinAuthorization::Verified(_) => None,
                };
                profiles::update_profile_with_pin_and_owner_enrollment(
                    &profile_id,
                    &name,
                    role,
                    None,
                    pin_update,
                    enroll_pin,
                )
                .await?;
                Ok(())
            }
            .await;
            match result {
                Ok(()) => refresh_profile_projection(&ui, Some("Profile updated".to_owned())).await,
                Err(error) => ui.emit(UiEvent::ProfileManagerError(error.to_string())),
            }
        });
    }

    pub fn create_profile(&self, name: &str, role: &str, profile_pin: &str, owner_pin: &str) {
        let limiter = Arc::clone(&self.limiter);
        let ui = self.ui.clone();
        let name = name.to_owned();
        let profile_pin = profile_pin.to_owned();
        let owner_pin = owner_pin.to_owned();
        let role = match role {
            "Owner" => profiles::ProfileRole::Owner,
            "Kids" => profiles::ProfileRole::Kids,
            _ => profiles::ProfileRole::Standard,
        };
        tokio::spawn(async move {
            let result: Result<(), profiles::ProfileError> = async {
                profiles::authorize_owner_pin(&owner_pin, &limiter).await?;
                let profile = profiles::create_profile(&name, role, None).await?;
                if !profile_pin.is_empty()
                    && let Err(error) = profiles::set_pin(&profile.id, &profile_pin).await
                {
                    let _ = profiles::delete_profile(&profile.id).await;
                    return Err(error);
                }
                Ok(())
            }
            .await;
            match result {
                Ok(()) => refresh_profile_projection(&ui, Some("Profile created".to_owned())).await,
                Err(error) => ui.emit(UiEvent::ProfileManagerError(error.to_string())),
            }
        });
    }

    #[expect(
        clippy::too_many_lines,
        reason = "profile deletion coordinates authorization, cleanup, runtime state, and UI projection"
    )]
    pub fn delete_profile(&self, profile_id: &str, owner_pin: &str) {
        let limiter = Arc::clone(&self.limiter);
        let ui = self.ui.clone();
        let profile_id = profile_id.to_owned();
        let owner_pin = owner_pin.to_owned();
        tokio::spawn(async move {
            let result: Result<bool, profiles::ProfileError> = async {
                profiles::authorize_owner_pin(&owner_pin, &limiter).await?;
                let profile_id = profiles::ProfileId::parse(profile_id)?;
                if profiles::active_profile_id().await? == profile_id {
                    return Err(profiles::ProfileError::ActiveProfile);
                }
                let all_profiles = profiles::list_profiles().await?;
                let target = all_profiles
                    .iter()
                    .find(|profile| profile.id == profile_id)
                    .ok_or(profiles::ProfileError::NotFound)?;
                if target.role == profiles::ProfileRole::Owner
                    && all_profiles
                        .iter()
                        .filter(|profile| profile.role == profiles::ProfileRole::Owner)
                        .count()
                        <= 1
                {
                    return Err(profiles::ProfileError::LastOwner);
                }
                let _delete_guard = core_env::profile_delete_lock().lock().await;
                let integration_refs = integrations::profile_credential_refs(profile_id.as_str())
                    .await
                    .map_err(|error| profiles::ProfileError::Database(error.to_string()))?;
                let tidb_ref = secure_settings::tidb_reference(profile_id.as_str())
                    .map_err(|error| profiles::ProfileError::Database(error.to_string()))?;
                let mut extra_refs = integration_refs.clone();
                extra_refs.push(tidb_ref.clone());
                let newly_queued =
                    core_env::queue_profile_credential_delete(profile_id.as_str(), &extra_refs)
                        .await
                        .map_err(|error| profiles::ProfileError::Database(error.to_string()))?;
                if let Err(error) = profiles::delete_profile(&profile_id).await {
                    if newly_queued {
                        let _ =
                            core_env::dequeue_profile_credential_delete(profile_id.as_str()).await;
                    }
                    return Err(error);
                }
                let mut cleanup_incomplete = false;
                if let Err(error) =
                    secure_settings::delete_profile_credentials(profile_id.as_str()).await
                {
                    tracing::warn!(
                        %error,
                        profile_id = profile_id.as_str(),
                        "failed to remove secure settings credentials after deleting profile"
                    );
                    cleanup_incomplete = true;
                } else if let Err(error) = core_env::resolve_pending_credential_refs(
                    profile_id.as_str(),
                    std::slice::from_ref(&tidb_ref),
                )
                .await
                {
                    tracing::warn!(
                        %error,
                        profile_id = profile_id.as_str(),
                        "failed to clear pending secure settings credential cleanup record after deleting profile"
                    );
                    cleanup_incomplete = true;
                }
                if let Err(error) = integrations::delete_credential_refs(&integration_refs).await {
                    tracing::warn!(
                        %error,
                        profile_id = profile_id.as_str(),
                        "failed to remove integration credentials after deleting profile"
                    );
                    cleanup_incomplete = true;
                } else if !integration_refs.is_empty()
                    && let Err(error) = core_env::resolve_pending_credential_refs(
                        profile_id.as_str(),
                        &integration_refs,
                    )
                    .await
                    {
                        tracing::warn!(
                            %error,
                            profile_id = profile_id.as_str(),
                            "failed to clear pending integration credential cleanup records after deleting profile"
                        );
                        cleanup_incomplete = true;
                    }
                if let Err(error) = core_env::delete_profile_credential(profile_id.as_str()).await {
                    tracing::warn!(
                        %error,
                        profile_id = profile_id.as_str(),
                        "failed to remove account credential after deleting profile"
                    );
                    cleanup_incomplete = true;
                }
                Ok(cleanup_incomplete)
            }
            .await;
            match result {
                Ok(false) => {
                    refresh_profile_projection(&ui, Some("Profile deleted".to_owned())).await;
                }
                Ok(true) => {
                    schedule_pending_credential_delete_retry();
                    refresh_profile_projection(
                        &ui,
                        Some(
                            "Profile deleted, but account and integration credential cleanup is pending until the credential vault is available."
                                .to_owned(),
                        ),
                    )
                    .await;
                }
                Err(error) => ui.emit(UiEvent::ProfileManagerError(error.to_string())),
            }
        });
    }
}

/// Controller for configuring and disconnecting debrid, metadata, and webhook providers.
#[derive(Clone)]
pub struct IntegrationController {
    ui: UiHandle,
}

impl IntegrationController {
    pub fn configure(&self, provider: &str, secret: &str, endpoint: &str, chat_id: &str) {
        let ui = self.ui.clone();
        let provider = provider.to_owned();
        let secret = secret.to_owned();
        let endpoint = endpoint.to_owned();
        let chat_id = chat_id.to_owned();
        tokio::spawn(async move {
            let result = async {
                let profile = profiles::active_profile_id().await?;
                let status = match provider.as_str() {
                    "Real-Debrid" => format_debrid_status(
                        integrations::configure_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::RealDebrid,
                            &secret,
                        )
                        .await?,
                    ),
                    "AllDebrid" => format_debrid_status(
                        integrations::configure_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::AllDebrid,
                            &secret,
                        )
                        .await?,
                    ),
                    "Premiumize" => format_debrid_status(
                        integrations::configure_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::Premiumize,
                            &secret,
                        )
                        .await?,
                    ),
                    "Debrid-Link" => format_debrid_status(
                        integrations::configure_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::DebridLink,
                            &secret,
                        )
                        .await?,
                    ),
                    "TorBox" => format_debrid_status(
                        integrations::configure_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::TorBox,
                            &secret,
                        )
                        .await?,
                    ),
                    "TMDB" | "OMDb" | "MDBList" | "Fanart.tv" | "RPDB" => {
                        integrations::configure_metadata_provider(
                            profile.as_str(),
                            metadata_provider_kind(&provider).expect("matched metadata provider"),
                            &secret,
                        )
                        .await?;
                        format!("{provider} connected and tested")
                    }
                    "Webhook" | "Telegram" => {
                        let kind = if provider == "Telegram" {
                            integrations::NotificationKind::Telegram
                        } else {
                            integrations::NotificationKind::Webhook
                        };
                        let endpoint = if provider == "Telegram" && endpoint.trim().is_empty() {
                            "https://api.telegram.org"
                        } else {
                            endpoint.as_str()
                        };
                        integrations::test_notification(
                            kind,
                            endpoint,
                            (!secret.is_empty()).then_some(secret.as_str()),
                            (!chat_id.is_empty()).then_some(chat_id.as_str()),
                            "Stremio Native notification test succeeded.",
                        )
                        .await?;
                        integrations::configure_notification(
                            profile.as_str(),
                            kind,
                            endpoint,
                            (!secret.is_empty()).then_some(secret.as_str()),
                            (!chat_id.is_empty()).then_some(chat_id.as_str()),
                        )
                        .await?;
                        format!("{provider} connected and tested")
                    }
                    _ => return Err(anyhow::anyhow!("unknown integration provider")),
                };
                Ok::<_, anyhow::Error>((profile, status))
            }
            .await;
            match result {
                Ok((profile, status)) => {
                    maybe_flush_pending_credential_deletes();
                    refresh_integration_projection(&ui, &profile, Some(status)).await;
                }
                Err(error) => ui.emit(UiEvent::IntegrationsStatus(error.to_string())),
            }
        });
    }

    pub fn disconnect(&self, provider: &str) {
        let ui = self.ui.clone();
        let provider = provider.to_owned();
        tokio::spawn(async move {
            let result = async {
                let profile = profiles::active_profile_id().await?;
                match provider.as_str() {
                    "Real-Debrid" => {
                        integrations::disconnect_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::RealDebrid,
                        )
                        .await?;
                    }
                    "AllDebrid" => {
                        integrations::disconnect_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::AllDebrid,
                        )
                        .await?;
                    }
                    "Premiumize" => {
                        integrations::disconnect_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::Premiumize,
                        )
                        .await?;
                    }
                    "Debrid-Link" => {
                        integrations::disconnect_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::DebridLink,
                        )
                        .await?;
                    }
                    "TorBox" => {
                        integrations::disconnect_debrid(
                            profile.as_str(),
                            debrid::ProviderKind::TorBox,
                        )
                        .await?;
                    }
                    "TMDB" | "OMDb" | "MDBList" | "Fanart.tv" | "RPDB" => {
                        integrations::disconnect_metadata_provider(
                            profile.as_str(),
                            metadata_provider_kind(&provider).expect("matched provider"),
                        )
                        .await?;
                    }
                    "Webhook" => {
                        integrations::disconnect_notification(
                            profile.as_str(),
                            integrations::NotificationKind::Webhook,
                        )
                        .await?;
                    }
                    "Telegram" => {
                        integrations::disconnect_notification(
                            profile.as_str(),
                            integrations::NotificationKind::Telegram,
                        )
                        .await?;
                    }
                    _ => return Err(anyhow::anyhow!("unknown integration provider")),
                }
                Ok::<_, anyhow::Error>(profile)
            }
            .await;
            match result {
                Ok(profile) => {
                    maybe_flush_pending_credential_deletes();
                    refresh_integration_projection(
                        &ui,
                        &profile,
                        Some(format!("{provider} disconnected")),
                    )
                    .await;
                }
                Err(error) => ui.emit(UiEvent::IntegrationsStatus(error.to_string())),
            }
        });
    }
}

/// Controller for backups, diagnostics, speed tests, bandwidth limits, and customization.
#[derive(Clone)]
pub struct OperationsController {
    ui: UiHandle,
    downloads: Arc<DownloadManager>,
    restore_confirmation: Arc<Mutex<Option<(PathBuf, String)>>>,
}

impl OperationsController {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "include_secrets is the backup form's independent checkbox value"
    )]
    pub fn create_backup(&self, path: &str, include_secrets: bool, passphrase: &str) {
        let ui = self.ui.clone();
        let path = PathBuf::from(path);
        let passphrase = passphrase.to_owned();
        tokio::spawn(async move {
            let result: anyhow::Result<backup::BackupManifestV1> = async {
                let secrets = if include_secrets {
                    let entries = integrations::exportable_secrets()
                        .await?
                        .into_iter()
                        .map(|(credential_ref, kind, value)| backup::SecretExportEntry {
                            credential_ref,
                            kind,
                            value,
                        })
                        .collect();
                    Some(backup::SecretExport {
                        passphrase,
                        entries,
                    })
                } else {
                    None
                };
                Ok(backup::create_backup(&path, secrets).await?)
            }
            .await;
            match result {
                Ok(manifest) => emit_operations_status(
                    &ui,
                    format!(
                        "Backup created · {} tables · secrets: {}",
                        manifest.table_rows.len(),
                        manifest.includes_secrets
                    ),
                    false,
                ),
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }

    pub fn preview_restore(&self, path: &str, passphrase: &str) {
        let path = PathBuf::from(path);
        let passphrase = passphrase.to_owned();
        let confirmation = Arc::clone(&self.restore_confirmation);
        let ui = self.ui.clone();
        tokio::spawn(async move {
            let result = async {
                let preview = backup::preview_restore(&path).await?;
                if preview.manifest.includes_secrets {
                    backup::read_secret_export(&path, &passphrase).await?;
                }
                Ok::<_, backup::BackupError>(preview)
            }
            .await;
            match result {
                Ok(preview) => {
                    *confirmation
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((path, preview.manifest.payload_checksum.clone()));
                    emit_operations_status(
                        &ui,
                        format!(
                            "Validated restore preview · {} profiles · {} downloads · {} local items",
                            preview.profile_count,
                            preview.download_count,
                            preview.local_media_count
                        ),
                        true,
                    );
                }
                Err(error) => {
                    *confirmation
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                    emit_operations_status(&ui, error.to_string(), false);
                }
            }
        });
    }

    pub fn apply_restore(&self, path: &str, passphrase: &str) {
        let path = PathBuf::from(path);
        let passphrase = passphrase.to_owned();
        let expected = self
            .restore_confirmation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let ui = self.ui.clone();
        tokio::spawn(async move {
            let result = async {
                let Some((confirmed_path, expected_checksum)) = expected else {
                    return Err(anyhow::anyhow!(
                        "restore confirmation expired; preview the archive again"
                    ));
                };
                if confirmed_path != path {
                    return Err(anyhow::anyhow!(
                        "restore confirmation expired; preview the archive again"
                    ));
                }
                let preview = backup::preview_restore(&path).await?;
                let secrets = if preview.manifest.includes_secrets {
                    Some(backup::read_secret_export(&path, &passphrase).await?)
                } else {
                    None
                };
                let safety = paths::get().root().join("backups").join(format!(
                    "pre-restore-{}.zip",
                    chrono::Utc::now().format("%Y%m%d-%H%M%S")
                ));
                backup::create_backup(&safety, None).await?;
                let restored = backup::restore(&path, &expected_checksum).await?;
                if let Some(secrets) = secrets
                    && let Err(error) = integrations::restore_secrets(secrets).await
                {
                    return Err(anyhow::anyhow!(
                        "Database restore applied for {} profiles, but restoring encrypted credentials failed: {error}. Restart the app to rebuild runtime state.",
                        restored.profile_count
                    ));
                }
                Ok::<_, anyhow::Error>(restored)
            }
            .await;
            match result {
                Ok(preview) => {
                    refresh_profile_projection(&ui, None).await;
                    emit_operations_status(
                        &ui,
                        format!(
                            "Restore applied for {} profiles. Restart the app to rebuild every runtime.",
                            preview.profile_count
                        ),
                        false,
                    );
                }
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }

    pub fn create_diagnostics(&self, path: &str) {
        let ui = self.ui.clone();
        let path = PathBuf::from(path);
        tokio::spawn(async move {
            match diagnostics::create_redacted_zip(&path).await {
                Ok(path) => emit_operations_status(
                    &ui,
                    format!("Redacted diagnostics created at {}", path.display()),
                    false,
                ),
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }

    pub fn run_speed_test(&self, endpoint: &str) {
        let ui = self.ui.clone();
        let disclosure = network_tools::SpeedTestDisclosure::accept(endpoint);
        tokio::spawn(async move {
            let result = match disclosure {
                Ok(disclosure) => network_tools::run_speed_test(disclosure).await,
                Err(error) => Err(error),
            };
            match result {
                Ok(result) => emit_operations_status(
                    &ui,
                    format!(
                        "Speed test: {:.1} Mbps ({} bytes)",
                        result.bits_per_second / 1_000_000.0,
                        result.bytes_received
                    ),
                    false,
                ),
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }

    pub fn save_network(&self, region: &str, bandwidth: &str) {
        let Ok(mbps) = bandwidth.trim().parse::<f64>() else {
            emit_operations_status(
                &self.ui,
                "Bandwidth must be a non-negative number".to_owned(),
                false,
            );
            return;
        };
        if !mbps.is_finite() || mbps < 0.0 {
            emit_operations_status(
                &self.ui,
                "Bandwidth must be a non-negative number".to_owned(),
                false,
            );
            return;
        }
        let mut config = config::load_config();
        config.region = region.trim().to_ascii_uppercase();
        config.download_bandwidth_limit_bps = mbps_to_bytes_per_second(mbps);
        self.downloads.set_bandwidth_limit(
            (config.download_bandwidth_limit_bps > 0)
                .then_some(config.download_bandwidth_limit_bps),
        );
        config::save_config(&config);
        emit_operations_status(
            &self.ui,
            "Network and region settings saved".to_owned(),
            false,
        );
    }

    pub fn apply_layout(&self, preset: &str) {
        let ui = self.ui.clone();
        let preset = preset.to_owned();
        tokio::spawn(async move {
            let result = async {
                let profile = profiles::active_profile_id().await?;
                profiles::set_setting(&profile, "home-layout-preset", &preset).await
            }
            .await;
            match result {
                Ok(()) => {
                    ui.emit(UiEvent::HomeLayoutPreset(preset.clone()));
                    emit_operations_status(&ui, format!("{preset} layout applied"), false);
                }
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }

    pub fn import_theme(&self, path: &str) {
        let ui = self.ui.clone();
        let path = PathBuf::from(path);
        tokio::spawn(async move {
            let result = async {
                let profile = profiles::active_profile_id().await?;
                let managed = paths::get().root().join("themes").join(profile.as_str());
                let manifest = customization::import_theme_manifest(&path, &managed)?;
                profiles::set_setting(
                    &profile,
                    "theme-manifest-v1",
                    &serde_json::to_string(&manifest)?,
                )
                .await?;
                Ok::<_, anyhow::Error>(manifest)
            }
            .await;
            match result {
                Ok(manifest) => {
                    ui.emit(UiEvent::ThemeAppearance(ThemeAppearanceUpdate::Manifest(
                        Box::new(manifest),
                    )));
                    emit_operations_status(&ui, "Theme imported and applied".to_owned(), false);
                }
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }

    pub fn export_theme(&self, path: &str) {
        let ui = self.ui.clone();
        let path = PathBuf::from(path);
        tokio::spawn(async move {
            let result = async {
                let profile = profiles::active_profile_id().await?;
                let preset = profiles::setting(&profile, "home-layout-preset")
                    .await?
                    .unwrap_or_else(|| "Side Rail".to_owned());
                let manifest = profiles::setting(&profile, "theme-manifest-v1")
                    .await?
                    .and_then(|value| serde_json::from_str(&value).ok())
                    .unwrap_or_else(|| customization::default_theme(layout_preset(&preset)));
                customization::export_theme_manifest(&path, &manifest)?;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            match result {
                Ok(()) => emit_operations_status(&ui, "Theme manifest exported".to_owned(), false),
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }

    pub fn import_player_layout(&self, path: &str) {
        let ui = self.ui.clone();
        let path = PathBuf::from(path);
        tokio::spawn(async move {
            let result = async {
                let profile = profiles::active_profile_id().await?;
                let layout = customization::import_player_layout(&path)?;
                profiles::set_setting(
                    &profile,
                    "player-layout-v1",
                    &serde_json::to_string(&layout)?,
                )
                .await?;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            match result {
                Ok(()) => emit_operations_status(&ui, "Player layout imported".to_owned(), false),
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }

    pub fn export_player_layout(&self, path: &str) {
        let ui = self.ui.clone();
        let path = PathBuf::from(path);
        tokio::spawn(async move {
            let result = async {
                let profile = profiles::active_profile_id().await?;
                let layout = profiles::setting(&profile, "player-layout-v1")
                    .await?
                    .and_then(|value| serde_json::from_str(&value).ok())
                    .unwrap_or_else(customization::default_player_layout);
                customization::export_player_layout(&path, &layout)?;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            match result {
                Ok(()) => emit_operations_status(&ui, "Player layout exported".to_owned(), false),
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }

    pub fn reset_customization(&self) {
        let ui = self.ui.clone();
        tokio::spawn(async move {
            let result = async {
                let profile = profiles::active_profile_id().await?;
                profiles::delete_setting(&profile, "theme-manifest-v1").await?;
                profiles::delete_setting(&profile, "player-layout-v1").await?;
                profiles::delete_setting(&profile, "home-layout-preset").await?;
                Ok::<_, profiles::ProfileError>(())
            }
            .await;
            match result {
                Ok(()) => {
                    let config = config::load_config();
                    ui.emit(UiEvent::ThemeAppearance(ThemeAppearanceUpdate::Config(
                        Box::new(config),
                    )));
                    ui.emit(UiEvent::HomeLayoutPreset("Side Rail".to_owned()));
                    emit_operations_status(&ui, "Customization reset safely".to_owned(), false);
                }
                Err(error) => emit_operations_status(&ui, error.to_string(), false),
            }
        });
    }
}

/// Controller for stream selection, ranking, clipboard deep links, downloads, and navigation.
#[derive(Clone)]
pub struct StreamActionController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    playback_selections: Arc<PlaybackSelections>,
    navigation: NavigationController,
    download_manager: Arc<DownloadManager>,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
    discover: DiscoverController,
    clipboard: Arc<Mutex<Option<arboard::Clipboard>>>,
    play_generation: Arc<std::sync::atomic::AtomicU64>,
    play_commit_lock: Arc<Mutex<()>>,
}

impl StreamActionController {
    pub fn ranking_mode_changed(&self, mode: &str) {
        let mode = match mode {
            "Quality" => stream_ranking::RankingMode::Quality,
            "Smallest" => stream_ranking::RankingMode::Smallest,
            "Seeders" => stream_ranking::RankingMode::Seeders,
            "Original" => stream_ranking::RankingMode::Original,
            _ => stream_ranking::RankingMode::Smart,
        };
        self.playback_selections.set_ranking_mode(mode);
        self.project_current_streams();
        persist_profile_setting("stream-ranking-mode", ranking_mode_name(mode));
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "show is the direct value of the stream-filter visibility setting"
    )]
    pub fn show_filtered_changed(&self, show: bool) {
        self.playback_selections.set_show_filtered(show);
        self.project_current_streams();
        persist_profile_setting("stream-show-filtered", if show { "true" } else { "false" });
    }

    #[expect(
        clippy::too_many_lines,
        reason = "stream selection is an ordered playback transaction with cancellation and UI state updates"
    )]
    pub fn play_stream(&self, selection_id: &str) {
        tracing::info!(%selection_id, "playback selection requested");
        let Some((selected, stream_name)) = self.playback_selections.resolve(selection_id) else {
            tracing::warn!(%selection_id, "playback selection expired");
            self.ui.emit(UiEvent::ErrorMessage(
                "That stream is no longer available. Choose it again.".to_owned(),
            ));
            return;
        };

        let (request_gen, expected_nav_revision, expected_meta_id) = {
            let _commit_guard = self
                .play_commit_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            let request_gen = self
                .play_generation
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            let expected_nav_revision = self.navigation.snapshot().revision;
            let expected_meta_id = self.runtime.model().ok().and_then(|model| {
                model
                    .meta_details
                    .selected
                    .as_ref()
                    .map(|sel| sel.meta_path.id.clone())
            });
            (request_gen, expected_nav_revision, expected_meta_id)
        };

        let ui = self.ui.clone();
        let runtime = Arc::clone(&self.runtime);
        let navigation = self.navigation.clone();
        let play_generation = Arc::clone(&self.play_generation);
        let play_commit_lock = Arc::clone(&self.play_commit_lock);
        tokio::spawn(async move {
            let selected = integrations::resolve_explicit_selection(selected).await;

            let _commit_guard = play_commit_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if play_generation.load(std::sync::atomic::Ordering::SeqCst) != request_gen {
                return;
            }
            if navigation.snapshot().revision != expected_nav_revision {
                return;
            }

            let Some((title, is_series, active_video_id, poster)) =
                runtime.model().ok().and_then(|model| {
                    let selected_id = model
                        .meta_details
                        .selected
                        .as_ref()
                        .map(|sel| sel.meta_path.id.as_str());
                    if selected_id != expected_meta_id.as_deref() {
                        return None;
                    }
                    let is_series = model
                        .meta_details
                        .selected
                        .as_ref()
                        .is_some_and(|sel| sel.meta_path.r#type == "series");
                    let meta_item = selected_id.and_then(|id| {
                        model
                            .meta_details
                            .meta_items
                            .iter()
                            .find_map(|res| match &res.content {
                                Some(Loadable::Ready(item)) if item.preview.id == id => Some(item),
                                _ => None,
                            })
                    });
                    let poster = meta_item.and_then(|item| {
                        image_cache::get_poster_image(item.preview.poster.as_ref())
                    });
                    let video_id = selected
                        .stream_request
                        .as_ref()
                        .map(|req| req.path.id.clone())
                        .unwrap_or_default();
                    let detail_title = meta_item
                        .map(|item| item.preview.name.as_str())
                        .unwrap_or_default();
                    let title = if is_series {
                        if let Some(ep) =
                            meta_item.and_then(|item| item.videos.iter().find(|v| v.id == video_id))
                        {
                            let season = ep
                                .series_info
                                .as_ref()
                                .map(|info| info.season)
                                .unwrap_or_default();
                            let ep_num = ep
                                .series_info
                                .as_ref()
                                .map(|info| info.episode)
                                .unwrap_or_default();
                            if !ep.title.is_empty() && ep.title != detail_title {
                                if ep_num > 0 && season > 0 {
                                    format!("{detail_title} - {} ({season}x{ep_num})", ep.title)
                                } else {
                                    format!("{detail_title} - {}", ep.title)
                                }
                            } else if ep_num > 0 && season > 0 {
                                format!("{detail_title} ({season}x{ep_num})")
                            } else {
                                detail_title.to_owned()
                            }
                        } else {
                            detail_title.to_owned()
                        }
                    } else {
                        detail_title.to_owned()
                    };
                    Some((title, is_series, video_id, poster))
                })
            else {
                return;
            };

            ui.emit(UiEvent::PlayerOpening(PlayerOpeningView {
                title,
                stream_name,
                is_series,
                active_video_id,
                poster,
                clear_menus: true,
            }));
            ui.emit(UiEvent::PlayerFocusAppShortcuts);
            let transition = navigation.dispatch(NavigationIntent::OpenPlayer);
            if transition.changed {
                ui.emit(UiEvent::NavigationChanged(transition.after));
            }
            runtime.dispatch(RuntimeAction {
                field: None,
                action: Action::Load(ActionLoad::Player(Box::new(selected))),
            });
        });
    }

    pub fn play_url_magnet_from_clipboard(&self) {
        let text = self
            .clipboard
            .lock()
            .ok()
            .and_then(|mut cb| cb.as_mut()?.get_text().ok())
            .unwrap_or_default();
        let trimmed = text.trim();
        if !trimmed.is_empty()
            && (trimmed.starts_with("magnet:")
                || trimmed.starts_with("stremio:")
                || trimmed.starts_with("http://")
                || trimmed.starts_with("https://"))
        {
            deep_link::handle_command(
                AppCommand::Open(trimmed.to_owned()),
                &self.ui,
                &self.runtime,
                &self.navigation,
                &self.ui_state,
            );
        } else {
            self.ui.emit(UiEvent::ErrorMessage(
                "Clipboard does not contain a valid URL or magnet link.".to_owned(),
            ));
        }
    }

    pub fn copy_stream_link(&self, selection_id: &str) {
        let rt = Arc::clone(&self.runtime);
        let playback_selections = Arc::clone(&self.playback_selections);
        let clipboard = Arc::clone(&self.clipboard);
        let selection_id = selection_id.to_owned();
        tokio::spawn(async move {
            let Ok(model) = rt.model() else {
                return;
            };
            let settings = model.ctx.profile.settings.clone();
            let streaming_server_url = model.streaming_server.base_url.clone();
            drop(model);

            if let Some((selected, _)) = playback_selections.resolve(&selection_id) {
                let sdl = stremio_core::deep_links::StreamDeepLinks::from((
                    &selected.stream,
                    streaming_server_url.as_ref(),
                    &settings,
                ));
                let link = sdl.external_player.streaming.unwrap_or_else(|| {
                    match &selected.stream.source {
                        stremio_core::types::resource::StreamSource::Url { url } => url.to_string(),
                        stremio_core::types::resource::StreamSource::YouTube { yt_id } => {
                            format!("https://youtube.com/watch?v={yt_id}")
                        }
                        stremio_core::types::resource::StreamSource::Torrent {
                            info_hash, ..
                        } => format!("magnet:?xt=urn:btih:{}", hex::encode(info_hash)),
                        _ => String::new(),
                    }
                });
                if !link.is_empty()
                    && let Ok(mut cb) = clipboard.lock()
                    && let Some(cb) = cb.as_mut()
                {
                    let _ = cb.set_text(link);
                }
            }
        });
    }

    pub fn copy_magnet_link(&self, selection_id: &str) {
        let rt = Arc::clone(&self.runtime);
        let playback_selections = Arc::clone(&self.playback_selections);
        let clipboard = Arc::clone(&self.clipboard);
        let ui = self.ui.clone();
        let selection_id = selection_id.to_owned();
        tokio::spawn(async move {
            let Ok(model) = rt.model() else {
                return;
            };
            let settings = model.ctx.profile.settings.clone();
            let streaming_server_url = model.streaming_server.base_url.clone();
            drop(model);

            if let Some((selected, _)) = playback_selections.resolve(&selection_id) {
                let sdl = stremio_core::deep_links::StreamDeepLinks::from((
                    &selected.stream,
                    streaming_server_url.as_ref(),
                    &settings,
                ));
                let link =
                    sdl.external_player
                        .magnet
                        .unwrap_or_else(|| match &selected.stream.source {
                            stremio_core::types::resource::StreamSource::Torrent {
                                info_hash,
                                ..
                            } => format!("magnet:?xt=urn:btih:{}", hex::encode(info_hash)),
                            _ => String::new(),
                        });
                if link.is_empty() {
                    ui.emit(UiEvent::ErrorMessage(
                        "No magnet link available for this stream.".to_owned(),
                    ));
                } else if let Ok(mut cb) = clipboard.lock()
                    && let Some(cb) = cb.as_mut()
                {
                    let _ = cb.set_text(link);
                }
            }
        });
    }

    pub fn download_stream(&self, selection_id: &str) {
        let rt = Arc::clone(&self.runtime);
        let playback_selections = Arc::clone(&self.playback_selections);
        let download_manager = Arc::clone(&self.download_manager);
        let ui = self.ui.clone();
        let selection_id = selection_id.to_owned();
        tokio::spawn(async move {
            let (settings, streaming_server_url, title) = {
                let Ok(model) = rt.model() else {
                    return;
                };
                (
                    model.ctx.profile.settings.clone(),
                    model.streaming_server.base_url.clone(),
                    model.meta_details.selected.as_ref().map_or_else(
                        || "Stremio download".to_owned(),
                        |selected| selected.meta_path.id.clone(),
                    ),
                )
            };

            if let Some((selected, stream_name)) = playback_selections.resolve(&selection_id) {
                let sdl = stremio_core::deep_links::StreamDeepLinks::from((
                    &selected.stream,
                    streaming_server_url.as_ref(),
                    &settings,
                ));
                if let Some(link) = sdl.external_player.download {
                    let profile_id = match profiles::active_profile_id().await {
                        Ok(profile_id) => profile_id,
                        Err(error) => {
                            ui.emit(UiEvent::ErrorMessage(error.to_string()));
                            return;
                        }
                    };
                    let filename = download_filename(&title, &link);
                    let source = DownloadSource {
                        url: link,
                        headers: Vec::new(),
                        kind: DownloadSourceKind::DirectHttp,
                    };
                    match download_manager
                        .enqueue(
                            profile_id.as_str(),
                            &stream_name,
                            &filename,
                            paths::get().downloads(),
                            source,
                        )
                        .await
                    {
                        Ok(_) => downloads::project_active_profile(ui).await,
                        Err(error) => ui.emit(UiEvent::ErrorMessage(error.to_string())),
                    }
                } else {
                    ui.emit(UiEvent::ErrorMessage(
                        "No download link is available for this stream.".to_owned(),
                    ));
                }
            }
        });
    }

    pub fn open_external_url(&self, url: &str) {
        if let Err(error) = open::that(url) {
            tracing::error!(%error, %url, "failed to open external url");
        }
    }

    pub fn navigation_back(&self) {
        let transition = self.navigation.dispatch(NavigationIntent::Back);
        self.ui.emit(UiEvent::NavigationChanged(transition.after));
        self.ui.emit(UiEvent::DetailsLoading(false));
    }

    pub fn navigation_forward(&self) {
        let transition = self.navigation.dispatch(NavigationIntent::Forward);
        self.ui.emit(UiEvent::NavigationChanged(transition.after));
        self.ui.emit(UiEvent::DetailsLoading(false));
    }

    pub fn request_poster(&self, url: &str) {
        image_cache::request_image(url);
    }

    pub fn tab_changed(&self, tab: i32) {
        let _tab_span = tracing::info_span!("Tab_Changed", tab).entered();
        tracing::info!(tab, "active tab changed by user");
        let Ok(selected_tab) = Tab::try_from(tab) else {
            tracing::warn!(tab, "ignoring invalid tab navigation");
            return;
        };
        let continue_watching =
            selected_tab == Tab::Library && self.ui_state.take_continue_watching_tab_entry();
        self.ui_state.set_continue_watching_mode(continue_watching);
        self.ui
            .emit(UiEvent::LibraryContinueWatchingMode(continue_watching));
        let transition = self
            .navigation
            .dispatch(NavigationIntent::SelectTab(selected_tab));
        let expected_revision = transition.after.revision;
        self.ui.emit(UiEvent::NavigationChanged(transition.after));
        self.ui.emit(UiEvent::Loading(false));
        sync_tab_from_model(
            selected_tab,
            &self.runtime,
            &self.navigation,
            &self.ui,
            &self.ui_state,
        );
        match selected_tab {
            Tab::Movies => self.discover.type_changed("movie"),
            Tab::Shows => self.discover.type_changed("series"),
            Tab::Anime => self.discover.type_changed("anime"),
            Tab::Kids => {
                self.discover.type_changed("movie");
                let discover = self.discover.clone();
                let navigation = self.navigation.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    let snapshot = navigation.snapshot();
                    if snapshot.revision == expected_revision && snapshot.root_tab() == Tab::Kids {
                        discover.genre_changed("Family");
                    }
                });
            }
            _ => {}
        }
        if selected_tab == Tab::Calendar && models::calendar::ensure_loaded(&self.runtime) {
            self.ui.emit(UiEvent::CalendarLoading(true));
        }
    }

    fn project_current_streams(&self) {
        let Ok(model) = self.runtime.model() else {
            return;
        };
        let views = self
            .playback_selections
            .rebuild(&model.meta_details, &model.ctx.profile.addons);
        drop(model);
        event_loop::project_stream_selection_views(&self.ui, views);
    }
}

const FOCUS_SYNC_DEBOUNCE: Duration = Duration::from_secs(5);

/// Controller for native window lifecycle events (focus sync, dropped `.torrent` files).
#[derive(Clone)]
pub struct WindowController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui_state: Arc<AppUiState>,
    ui: UiHandle,
}

impl WindowController {
    /// Synchronizes library, addons, profile, and notifications when the window regains focus.
    pub fn dispatch_focus_sync(&self) {
        if !self.ui_state.focus_sync_elapsed(FOCUS_SYNC_DEBOUNCE) {
            return;
        }
        self.sync_now();
    }

    /// Immediately synchronizes library, addons, profile, and notifications with the Stremio API.
    pub fn sync_now(&self) {
        // A failed-switch rollback that could not finish reconciling
        // (persisted selection/cached secrets still disagree with
        // the restored scope) gates all account work: Refresh
        // retries the restoration itself first — reloading the
        // previous profile's cached secrets and persisted-selection
        // write — and only replays the retained sync once it
        // succeeds. It must never dispatch API sync actions against
        // the mismatched state.
        if let Some((profile_id, generation)) = self.ui_state.take_failed_profile_restore() {
            self.ui_state.request_pending_sync();
            if crate::event_loop::restore_previous_profile_scope(
                &self.runtime,
                &self.ui,
                &self.ui_state,
                profile_id,
                generation,
            ) {
                return;
            }
            // Superseded meanwhile: fall through to the retained
            // request handling below.
        }
        // Serialize refresh pulls behind a pending profile-switch pull: core
        // reports only an account UID on completion, which cannot separate a
        // refresh (tokenless) pull from the switch pull when local profiles
        // share an account. Retain the request instead of dropping it; the
        // event loop runs it against the current profile once the switch
        // resolves. The barrier also covers a failed switch's scope
        // restoration, so the refresh cannot dispatch against the target
        // profile's scope while the outgoing account is installed. The
        // focus-sync debounce only advances when a refresh actually starts
        // (see `dispatch_sync_now_actions`).
        if self.ui_state.switch_barrier_active() {
            self.ui_state.request_pending_sync();
            // The switch may have resolved between the check above and
            // retaining the request, in which case the event loop's
            // deferred-refresh handling already ran and will not see this
            // flag. Re-check: if the barrier is gone, take the retained flag
            // and dispatch now; otherwise leave it for the event loop (or
            // the restoration completion) to replay.
            if !self.ui_state.switch_barrier_active() && self.ui_state.take_pending_sync() {
                dispatch_sync_now_actions(&self.runtime, &self.ui_state);
            }
            return;
        }
        // Consume any retained flag this direct dispatch satisfies
        // (e.g. retained through a failed rollback); a failed claim
        // inside the dispatch re-retains it.
        let _ = self.ui_state.take_pending_sync();
        dispatch_sync_now_actions(&self.runtime, &self.ui_state);
    }

    /// Returns `true` when `path` is a `.torrent` file (case-insensitive).
    #[must_use]
    pub fn is_torrent_file(path: &Path) -> bool {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("torrent"))
    }

    /// Reads and imports a dropped `.torrent` file into the embedded streaming server.
    pub fn import_dropped_torrent(&self, path: PathBuf) {
        if !Self::is_torrent_file(&path) {
            return;
        }
        let runtime = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            let display_path = path.display().to_string();
            let read_result = tokio::task::spawn_blocking(move || std::fs::read(path)).await;
            match read_result {
                Ok(Ok(bytes)) => {
                    runtime.dispatch(RuntimeAction {
                        field: Some(AppModelField::StreamingServer),
                        action: Action::StreamingServer(ActionStreamingServer::CreateTorrent(
                            CreateTorrentArgs::File(bytes),
                        )),
                    });
                    tracing::info!(path = %display_path, "torrent file imported from window drop");
                }
                Ok(Err(error)) => {
                    tracing::warn!(path = %display_path, %error, "failed to read dropped torrent file");
                }
                Err(error) => {
                    tracing::warn!(path = %display_path, %error, "torrent import task stopped");
                }
            }
        });
    }
}

/// Dispatches one manual/focus refresh against the currently installed
/// profile and advances the focus-sync debounce at that moment. The
/// add-on pull is serialized behind any in-flight pull; when busy it is
/// queued and dispatched by the event loop on its completion.
pub(crate) fn dispatch_sync_now_actions(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    ui_state: &AppUiState,
) {
    // Serialize admission + dispatch against profile scope/secrets
    // commits (which take the same transition lock): a switch that
    // wins the lock first makes the refresh claim below fail its
    // barrier check and retain the request; a refresh that wins
    // dispatches while the outgoing scope is still the one its
    // actions were admitted under.
    let _transition_guard = ui_state.profile_transition_lock();
    let (has_auth, auth_key) = runtime.model().map_or((false, None), |model| {
        (
            model.ctx.profile.auth.is_some(),
            model.ctx.profile.auth_key().cloned(),
        )
    });
    // Serialize user pulls behind the one in-flight pull: when busy, the
    // claim itself retains the whole refresh atomically (under the same
    // lock that releases the slot), and the event loop replays it once
    // the in-flight completion is consumed.
    if has_auth && !ui_state.try_claim_refresh_user_pull() {
        return;
    }
    ui_state.mark_sync_started();
    let claim_addon_pull = ui_state.try_claim_standalone_addon_pull(auth_key);
    for action in [
        claim_addon_pull.then_some(ActionCtx::PullAddonsFromAPI),
        has_auth.then_some(ActionCtx::PullUserFromAPI { token: None }),
        has_auth.then_some(ActionCtx::SyncLibraryWithAPI),
        has_auth.then_some(ActionCtx::PullNotifications),
    ]
    .into_iter()
    .flatten()
    {
        runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::Ctx),
            action: Action::Ctx(action),
        });
    }
}

/// Owns the running headless application runtime, embedded server, playback engines,
/// and all UI-agnostic domain controllers.
pub struct AppSession {
    server_handle: stream_server::ServerHandle,
    pub runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    pub navigation: NavigationController,
    pub ui: UiHandle,
    pub ui_state: Arc<AppUiState>,
    pub playback_selections: Arc<PlaybackSelections>,
    pub download_manager: Arc<DownloadManager>,
    pub discord_rpc: Arc<discord::DiscordRpc>,
    pub updater: UpdaterHandle,
    pub auth: AuthController,
    pub board: BoardController,
    pub calendar: CalendarController,
    pub discover: DiscoverController,
    pub library: LibraryController,
    pub search: SearchController,
    pub addons: AddonsController,
    pub community_addons: CommunityAddonsController,
    pub details: DetailsController,
    pub settings: SettingsController,
    pub settings_bootstrap: SettingsBootstrapView,
    pub hover_preview: HoverPreviewController,
    pub local_library: LocalLibraryController,
    pub profiles: ProfileController,
    pub integrations: IntegrationController,
    pub operations: OperationsController,
    pub streams: StreamActionController,
    pub window: WindowController,
    #[cfg(feature = "plugins")]
    plugin_manager: Option<crate::plugins::PluginManager>,
    event_loop_task: tokio::task::JoinHandle<()>,
    command_task: tokio::task::JoinHandle<()>,
    download_ui_task: tokio::task::JoinHandle<()>,
}

impl_opaque_debug!(
    StartupStorage,
    SessionStartOptions,
    ProfileController,
    IntegrationController,
    OperationsController,
    StreamActionController,
    WindowController,
    AppSession,
);

impl AppSession {
    /// Runs asynchronous startup, profile preflight, storage hydration, embedded server
    /// launch, and runtime initialization, returning the live [`AppSession`].
    #[expect(
        clippy::too_many_lines,
        reason = "startup stages share ownership and ordering constraints across runtime, server, and UI initialization"
    )]
    pub async fn start(options: SessionStartOptions) -> anyhow::Result<Self> {
        let SessionStartOptions {
            ui,
            navigation,
            ui_state,
            initial_command,
            commands,
            profile_selection_rx,
            media_session: _,
            updater_installer_request,
        } = options;

        core_env::install_runtime_handle(tokio::runtime::Handle::current());
        lock_handler::init_db_with_lock_handling(paths::get().database()).await?;
        let credential_store: Arc<dyn credential_store::CredentialStore> =
            Arc::new(credential_store::PlatformCredentialStore::default());
        core_env::install_credential_store(Arc::clone(&credential_store));
        secure_settings::install(Arc::clone(&credential_store));
        integrations::install(Arc::clone(&credential_store));
        let download_manager = Arc::new(DownloadManager::new(credential_store, 2));

        let active_profile_id = profiles::active_profile_id()
            .await
            .context("could not load the active local profile")?;
        let local_profiles = profiles::list_profiles()
            .await
            .context("could not load local profiles")?;
        let active_profile_id =
            select_startup_profile(&ui, local_profiles, active_profile_id, profile_selection_rx)
                .await?;

        core_env::set_active_profile_scope(active_profile_id.as_str());
        // Core loads this profile's account at startup: seed the
        // last-installed tracker used as a failed switch's rollback
        // target.
        ui_state.note_profile_installed(active_profile_id.as_str());
        config::init_config().await;
        let mut config = config::load_config();
        download_manager.set_bandwidth_limit(
            (config.download_bandwidth_limit_bps > 0)
                .then_some(config.download_bandwidth_limit_bps),
        );
        let legacy_tidb_key =
            (!config.tidb_api_key.is_empty()).then(|| config.tidb_api_key.clone());
        secure_settings::activate_profile(active_profile_id.as_str(), legacy_tidb_key)
            .await
            .context("could not load the profile credential settings")?;
        if !config.tidb_api_key.is_empty() {
            config.tidb_api_key.clear();
            config::save_config_async(&config)
                .await
                .context("could not remove a migrated provider key from local storage")?;
        }

        ui.emit(UiEvent::ThemeAppearance(ThemeAppearanceUpdate::Config(
            Box::new(config.clone()),
        )));
        let timestamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        ui.emit(UiEvent::StartupConfigLoaded(StartupConfigView {
            hardware_acceleration: config.hardware_acceleration,
            thumbnail_previews: config.thumbnail_previews_enabled,
            tidb_has_api_key: secure_settings::has_tidb_api_key(),
            tidb_show_intro: config.tidb_show_intro,
            tidb_show_recap: config.tidb_show_recap,
            tidb_show_credits: config.tidb_show_credits,
            tidb_show_preview: config.tidb_show_preview,
            operations_region: config.region.clone(),
            operations_bandwidth_mbps: if config.download_bandwidth_limit_bps == 0 {
                "0".to_owned()
            } else {
                format_bandwidth_mbps(config.download_bandwidth_limit_bps)
            },
            operations_backup_path: paths::get()
                .root()
                .join("backups")
                .join(format!("stremio-native-{timestamp}.zip"))
                .to_string_lossy()
                .into_owned(),
            operations_diagnostic_path: paths::get()
                .root()
                .join("diagnostics")
                .join(format!("diagnostics-{timestamp}.zip"))
                .to_string_lossy()
                .into_owned(),
        }));
        load_profile_customization(&ui, &active_profile_id).await;
        if let Ok(active_tab) = Tab::try_from(config.active_tab) {
            let transition = navigation.dispatch(NavigationIntent::SelectTab(active_tab));
            if transition.changed {
                ui.emit(UiEvent::NavigationChanged(transition.after));
            }
        }

        let server_cfg = stream_server::ServerConfig {
            http_addr: std::net::SocketAddr::from(([127, 0, 0, 1], config.torrent_port)),
            config_dir: Some(paths::get().streaming_server().to_path_buf()),
            cache_dir: Some(paths::get().streaming_server_cache().to_path_buf()),
            print_startup: true,
            init_logging: false,
            ..stream_server::ServerConfig::embedded()
        };
        tracing::info!("launching stream-server engine");
        let server_task = tokio::task::spawn_blocking(move || stream_server::start(server_cfg));
        let storage_task = tokio::spawn(load_startup_storage());
        let _playback_files_task = tokio::task::spawn(async {});

        let server_handle = server_task
            .await
            .map_err(|error| anyhow::anyhow!("stream-server startup task failed: {error}"))?
            .map_err(|error| anyhow::anyhow!("failed to start stream-server: {error}"))?;
        let mut startup_storage = storage_task
            .await
            .map_err(|error| anyhow::anyhow!("storage startup task failed: {error}"))?;
        let server_url = format!("http://{}", server_handle.http_addr());
        startup_storage.profile.settings.streaming_server_url = url::Url::parse(&server_url)?;
        ui.emit(UiEvent::ServerStatus {
            url: server_url,
            status: "Online".to_owned(),
        });

        let StartupStorage {
            profile,
            library,
            streams_bucket,
            content_settings,
            stream_presets,
            server_urls,
            notifications,
            search_history,
            dismissed_events,
        } = startup_storage;

        let (continue_watching_preview, continue_watching_preview_effects) =
            ContinueWatchingPreview::new(&library, &notifications);
        let (discover_model, discover_effects) =
            CatalogWithFilters::<MetaItemPreview>::new(&profile);
        let (library_model, library_effects) =
            LibraryWithFilters::<NotRemovedFilter>::new(&library, &notifications);
        let (continue_watching_model, continue_watching_effects) =
            LibraryWithFilters::<ContinueWatchingFilter>::new(&library, &notifications);
        let (remote_addons, remote_addons_effects) =
            CatalogWithFilters::<Descriptor>::new(&profile);
        let (installed_addons, installed_addons_effects) =
            InstalledAddonsWithFilters::new(&profile);
        let (streaming_server, streaming_server_effects) =
            StreamingServer::new::<DesktopEnv>(&profile);
        let (local_search, local_search_effects) = LocalSearch::new::<DesktopEnv>();

        let model = AppModel {
            ctx: Ctx::new(
                profile,
                library,
                streams_bucket,
                content_settings,
                stream_presets,
                server_urls,
                notifications,
                search_history,
                dismissed_events,
            ),
            auth_link: stremio_core::models::link::Link::default(),
            data_export: stremio_core::models::data_export::DataExport::default(),
            continue_watching_preview,
            board: CatalogsWithExtra::default(),
            discover: discover_model,
            library: library_model,
            continue_watching: continue_watching_model,
            search: CatalogsWithExtra::default(),
            local_search,
            calendar: Calendar::default(),
            meta_details: stremio_core::models::meta_details::MetaDetails::default(),
            player: Player {
                collect_seek_logs: true,
                ..Default::default()
            },
            remote_addons,
            installed_addons,
            addon_details: stremio_core::models::addon_details::AddonDetails::default(),
            streaming_server,
        };

        let mut all_effects = Vec::new();
        all_effects.extend(continue_watching_preview_effects);
        all_effects.extend(discover_effects);
        all_effects.extend(library_effects);
        all_effects.extend(continue_watching_effects);
        all_effects.extend(remote_addons_effects);
        all_effects.extend(installed_addons_effects);
        all_effects.extend(streaming_server_effects);
        all_effects.extend(local_search_effects);

        let (runtime, rx) = Runtime::<DesktopEnv, _>::new(model, all_effects, 1000);
        let runtime = Arc::new(runtime);
        image_cache::set_ui_handle(ui.clone());

        let discord_rpc = Arc::new(discord::DiscordRpc::new());
        let playback_selections = Arc::new(PlaybackSelections::default());
        let ranking_mode_str = profiles::setting(&active_profile_id, "stream-ranking-mode")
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
            profiles::setting(&active_profile_id, "stream-show-filtered").await,
            Ok(Some(value)) if value == "true"
        );
        playback_selections.set_show_filtered(show_filtered);
        ui.emit(UiEvent::RankingSettings {
            mode: ranking_mode_str,
            show_filtered,
        });

        ui.emit(UiEvent::HoverPreviewConfig {
            enabled: false,
            delay_ms: i32::try_from(config.hover_trailer_preview_delay_ms).unwrap_or_else(|_| {
                i32::try_from(DEFAULT_HOVER_PREVIEW_DELAY_MS).unwrap_or(i32::MAX)
            }),
        });

        let hover_preview = HoverPreviewController::new(
            Arc::clone(&runtime),
            Arc::clone(&playback_selections),
            navigation.clone(),
            ui.clone(),
        );

        let event_loop_task = event_loop::start_event_loop(
            rx,
            Arc::clone(&runtime),
            ui.clone(),
            Arc::clone(&ui_state),
            Arc::clone(&playback_selections),
            navigation.clone(),
            Arc::clone(&discord_rpc),
        );

        let auth = AuthController::new(Arc::clone(&runtime), ui.clone(), Arc::clone(&ui_state));
        let board = BoardController::new(
            Arc::clone(&runtime),
            navigation.clone(),
            ui.clone(),
            Arc::clone(&ui_state),
        );
        let calendar =
            CalendarController::new(Arc::clone(&runtime), navigation.clone(), ui.clone());
        let discover = DiscoverController::new(
            Arc::clone(&runtime),
            navigation.clone(),
            ui.clone(),
            Arc::clone(&ui_state),
        );
        let library = LibraryController::new(
            Arc::clone(&runtime),
            navigation.clone(),
            ui.clone(),
            Arc::clone(&ui_state),
        );
        let search = SearchController::new(
            Arc::clone(&runtime),
            navigation.clone(),
            ui.clone(),
            Arc::clone(&ui_state),
        );
        let switch_lock = ui_state.profile_switch_lock();
        let addons = AddonsController::new(
            Arc::clone(&runtime),
            navigation.clone(),
            ui.clone(),
            Arc::clone(&ui_state),
            Arc::clone(&switch_lock),
        );
        let community_addons = CommunityAddonsController::new();
        let details = DetailsController::new(Arc::clone(&runtime), navigation.clone(), ui.clone());
        let playback_port: Option<Arc<dyn crate::models::settings::PlaybackSettingsPort>> = None;
        let (settings, settings_bootstrap) = SettingsController::new(
            Arc::clone(&runtime),
            config.clone(),
            ui.clone(),
            playback_port,
        );

        let updater = updater::setup(ui.clone(), updater_installer_request);
        let local_library = LocalLibraryController::start(ui.clone());

        let profiles_controller = ProfileController {
            runtime: Arc::clone(&runtime),
            playback_selections: Arc::clone(&playback_selections),
            navigation: navigation.clone(),
            download_manager: Arc::clone(&download_manager),
            community_addons: community_addons.clone(),
            ui: ui.clone(),
            ui_state: Arc::clone(&ui_state),
            limiter: Arc::new(profiles::PinAttemptLimiter::default()),
            pending_confirmation: Arc::new(Mutex::new(None)),
            switch_lock,
        };
        let integrations_controller = IntegrationController { ui: ui.clone() };
        {
            let startup_ui = ui.clone();
            tokio::spawn(async move {
                if core_env::flush_pending_credential_deletes().await {
                    schedule_pending_credential_delete_retry();
                }
                if let Ok(profile) = profiles::active_profile_id().await {
                    refresh_integration_projection(&startup_ui, &profile, None).await;
                }
            });
        }
        let operations_controller = OperationsController {
            ui: ui.clone(),
            downloads: Arc::clone(&download_manager),
            restore_confirmation: Arc::new(Mutex::new(None)),
        };
        let streams_controller = StreamActionController {
            runtime: Arc::clone(&runtime),
            playback_selections: Arc::clone(&playback_selections),
            navigation: navigation.clone(),
            download_manager: Arc::clone(&download_manager),
            ui: ui.clone(),
            ui_state: Arc::clone(&ui_state),
            discover: discover.clone(),
            clipboard: Arc::new(Mutex::new(arboard::Clipboard::new().ok())),
            play_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            play_commit_lock: Arc::new(Mutex::new(())),
        };
        let window_controller = WindowController {
            runtime: Arc::clone(&runtime),
            ui_state: Arc::clone(&ui_state),
            ui: ui.clone(),
        };

        let mut download_progress = download_manager.subscribe();
        let download_ui = ui.clone();
        let download_ui_task = tokio::spawn(async move {
            while download_progress.changed().await.is_ok() {
                tokio::time::sleep(Duration::from_millis(250)).await;
                downloads::project_active_profile(download_ui.clone()).await;
            }
        });
        {
            let download_manager = Arc::clone(&download_manager);
            let profile_id = active_profile_id;
            tokio::spawn(async move {
                if let Err(error) = download_manager.resume_profile(profile_id.as_str()).await {
                    tracing::warn!(%error, "could not resume persisted downloads");
                }
            });
        }

        #[cfg(feature = "plugins")]
        let plugin_manager = {
            let plugin_dir = paths::get().plugins().to_path_buf();
            crate::plugins::PluginManager::new(ui.clone(), plugin_dir)
        };

        // Track the initial add-on refresh explicitly so the board stays in
        // its loading state (instead of flashing an empty state) until it
        // settles. The stored account is already installed at startup, and
        // for a guest core answers the pull synchronously with its official
        // add-ons, so every path settles through the pull's completion.
        ui_state.begin_profile_addons_sync();
        let startup_auth_key = runtime
            .model()
            .ok()
            .and_then(|model| model.ctx.profile.auth_key().cloned());
        if ui_state.arm_profile_addons_pull(startup_auth_key) {
            runtime.dispatch(RuntimeAction {
                field: Some(AppModelField::Ctx),
                action: Action::Ctx(ActionCtx::PullAddonsFromAPI),
            });
        }

        if let Ok(initial_tab) = Tab::try_from(navigation.active_tab_index()) {
            sync_tab_from_model(initial_tab, &runtime, &navigation, &ui, &ui_state);
            if initial_tab == Tab::Calendar && models::calendar::ensure_loaded(&runtime) {
                ui.emit(UiEvent::CalendarLoading(true));
            }
        }
        ui.emit(UiEvent::Loading(false));
        trigger_initial_load(&runtime);

        let command_task = deep_link::start_command_receiver(
            commands,
            ui.clone(),
            Arc::clone(&runtime),
            navigation.clone(),
            Arc::clone(&ui_state),
        );
        if let Some(command) = initial_command {
            deep_link::handle_command(command, &ui, &runtime, &navigation, &ui_state);
        }
        tracing::info!("background application startup completed");

        Ok(Self {
            server_handle,
            runtime,
            navigation,
            ui,
            ui_state,
            playback_selections,
            download_manager,
            discord_rpc,
            updater,
            auth,
            board,
            calendar,
            discover,
            library,
            search,
            addons,
            community_addons,
            details,
            settings,
            settings_bootstrap,
            hover_preview,
            local_library,
            profiles: profiles_controller,
            integrations: integrations_controller,
            operations: operations_controller,
            streams: streams_controller,
            window: window_controller,
            #[cfg(feature = "plugins")]
            plugin_manager,
            event_loop_task,
            command_task,
            download_ui_task,
        })
    }

    /// Returns a sender for dispatching Lua plugin events when plugins are enabled.
    #[cfg(feature = "plugins")]
    #[must_use]
    pub fn plugin_sender(&self) -> Option<tokio::sync::mpsc::Sender<crate::plugins::LuaEvent>> {
        self.plugin_manager.as_ref().map(|pm| pm.sender())
    }

    /// Triggers a Lua plugin action if the plugin runtime is enabled and running.
    #[cfg(feature = "plugins")]
    pub fn run_plugin_action(&self, action_id: &str) {
        if let Some(pm) = self.plugin_manager.as_ref() {
            let _ = pm
                .sender()
                .try_send(crate::plugins::LuaEvent::RunAction(action_id.to_owned()));
        }
    }

    /// Shuts down updaters, background tasks, MPV, `stream-server`, and Turso checkpoints.
    /// Shuts down background tasks, the embedded server, and checkpoints the database.
    pub fn shutdown(self) -> anyhow::Result<()> {
        self.updater.shutdown();
        self.command_task.abort();
        self.event_loop_task.abort();
        self.download_ui_task.abort();
        if let Err(error) = self.server_handle.shutdown() {
            tracing::warn!(%error, "stream-server was already stopped");
        }
        let server_result = self.server_handle.join();

        let mut first_error: Option<anyhow::Error> = None;
        match server_result {
            Ok(Some(source)) => tracing::info!(?source, "stream-server stopped"),
            Ok(None) => tracing::info!("stream-server stopped"),
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error);
                } else {
                    tracing::error!(%error, "stream-server shutdown failed");
                }
            }
        }
        let checkpoint_result = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(db::close_and_checkpoint_db())
        });
        core_env::clear_runtime_handle();
        match (first_error, checkpoint_result) {
            (Some(error), Err(checkpoint_error)) => {
                tracing::error!(
                    %checkpoint_error,
                    "database WAL checkpoint also failed during shutdown"
                );
                Err(anyhow::anyhow!(
                    "{error} (database WAL checkpoint failed: {checkpoint_error})"
                ))
            }
            (Some(error), Ok(())) => Err(error),
            (None, Err(checkpoint_error)) => Err(checkpoint_error),
            (None, Ok(())) => Ok(()),
        }
    }
}

/// Clears the global runtime handle registered in `core_env` when tearing down
/// a session whose startup failed before [`AppSession::shutdown`] could run.
pub fn clear_runtime_handle() {
    core_env::clear_runtime_handle();
}

pub fn trigger_initial_load(runtime: &Arc<Runtime<DesktopEnv, AppModel>>) {
    let rt = Arc::clone(runtime);
    tokio::spawn(async move {
        rt.dispatch(RuntimeAction {
            field: None,
            action: Action::Load(ActionLoad::CatalogWithFilters(None)),
        });
        rt.dispatch(RuntimeAction {
            field: Some(AppModelField::Board),
            action: Action::Load(ActionLoad::CatalogsWithExtra(
                stremio_core::models::catalogs_with_extra::Selected {
                    r#type: None,
                    extra: vec![],
                },
            )),
        });
        rt.dispatch(RuntimeAction {
            field: Some(AppModelField::LocalSearch),
            action: Action::Load(ActionLoad::LocalSearch),
        });
        rt.dispatch(RuntimeAction {
            field: None,
            action: Action::Load(ActionLoad::LibraryWithFilters(
                stremio_core::models::library_with_filters::Selected {
                    request: LibraryRequest {
                        r#type: None,
                        sort: Sort::LastWatched,
                        page:
                            stremio_core::models::library_with_filters::LibraryRequestPage::default(
                            ),
                    },
                },
            )),
        });
        rt.dispatch(RuntimeAction {
            field: None,
            action: Action::Load(ActionLoad::InstalledAddonsWithFilters(
                stremio_core::models::installed_addons_with_filters::Selected {
                    request: InstalledAddonsRequest { r#type: None },
                },
            )),
        });
    });
}

/// Synchronizes a single tab view immediately from the current runtime model snapshot.
#[expect(
    clippy::too_many_lines,
    reason = "this exhaustive tab projection keeps related frontend state updates in one ordered dispatch"
)]
pub fn sync_tab_from_model(
    tab: Tab,
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: &NavigationController,
    ui: &UiHandle,
    ui_state: &AppUiState,
) {
    if navigation.active_tab_index() != tab.index() {
        return;
    }

    match tab {
        Tab::Board => {
            models::board::sync_from_runtime(runtime, ui, ui_state);
        }
        Tab::Discover | Tab::Movies | Tab::Shows | Tab::Anime | Tab::Kids => {
            models::discover::clear_sync_state();
            if let Some(discover) = runtime.model().ok().map(|model| model.discover.clone()) {
                let (has_next_page, maybe_view) = models::discover::build_sync(
                    &discover,
                    runtime,
                    navigation,
                    ui,
                    ui_state.logical_width(),
                );
                if let Some(view) = maybe_view {
                    ui.emit(UiEvent::DiscoverSynced(view));
                } else {
                    ui.emit(UiEvent::DiscoverHasNextPage(has_next_page));
                }
            }
        }
        Tab::Library => {
            models::library::clear_sync_state();
            let continue_watching_mode = ui_state.continue_watching_mode();
            let snapshot = runtime
                .model()
                .ok()
                .map(|model| (model.library.clone(), model.continue_watching.clone()));
            if let Some((library, continue_watching_library)) = snapshot {
                let logical_width = ui_state.logical_width();
                if continue_watching_mode {
                    let ((has_next_page, authenticated), maybe_view) = models::library::build_sync(
                        &continue_watching_library,
                        runtime,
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
                } else {
                    let ((has_next_page, authenticated), maybe_view) = models::library::build_sync(
                        &library,
                        runtime,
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
            }
        }
        Tab::Addons => {
            let snapshot = runtime.model().ok().map(|model| {
                (
                    model.remote_addons.clone(),
                    model.ctx.profile.addons.clone(),
                )
            });
            if let Some((remote_addons, installed_addons)) = snapshot
                && let Some((has_next_page, items)) = models::addons::build_sync(
                    &remote_addons,
                    &installed_addons,
                    &ui_state.addons_search_query(),
                )
            {
                ui.emit(UiEvent::AddonsSynced {
                    has_next_page,
                    items,
                });
            }
        }
        Tab::Calendar => {
            if let Some(calendar) = runtime.model().ok().map(|model| model.calendar.clone())
                && let Some(view) = models::calendar::build_sync(&calendar)
            {
                ui.emit(UiEvent::CalendarSynced(view));
            }
        }
        Tab::Settings => {
            let snapshot = runtime.model().ok().map(|model| {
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
            if let Some((settings, user_id, trakt, server_urls, streaming_settings)) = snapshot {
                models::settings::sync(
                    ui,
                    &settings,
                    &user_id,
                    trakt,
                    &server_urls,
                    streaming_settings.as_ref(),
                );
            }
        }
        Tab::Downloads => {}
    }
}

#[tracing::instrument]
pub async fn load_startup_storage() -> StartupStorage {
    let (
        profile_result,
        library_recent_result,
        library_result,
        streams_result,
        content_settings_result,
        stream_presets_result,
        server_urls_result,
        legacy_server_urls_result,
        notifications_result,
        search_history_result,
        dismissed_events_result,
    ) = tokio::join!(
        DesktopEnv::get_storage::<stremio_core::types::profile::Profile>(PROFILE_STORAGE_KEY),
        DesktopEnv::get_storage::<stremio_core::types::library::LibraryBucket>(
            LIBRARY_RECENT_STORAGE_KEY
        ),
        DesktopEnv::get_storage::<stremio_core::types::library::LibraryBucket>(LIBRARY_STORAGE_KEY),
        DesktopEnv::get_storage::<stremio_core::types::streams::StreamsBucket>(STREAMS_STORAGE_KEY),
        DesktopEnv::get_storage::<stremio_core::types::content_settings::ContentSettingsBucket>(
            CONTENT_SETTINGS_STORAGE_KEY
        ),
        DesktopEnv::get_storage::<stremio_core::types::stream_presets::StreamPresetsBucket>(
            STREAM_PRESETS_STORAGE_KEY
        ),
        DesktopEnv::get_storage::<stremio_core::types::server_urls::ServerUrlsBucket>(
            STREAMING_SERVER_URLS_STORAGE_KEY
        ),
        DesktopEnv::get_storage::<stremio_core::types::server_urls::ServerUrlsBucket>(
            "server_urls"
        ),
        DesktopEnv::get_storage::<stremio_core::types::notifications::NotificationsBucket>(
            NOTIFICATIONS_STORAGE_KEY
        ),
        DesktopEnv::get_storage::<stremio_core::types::search_history::SearchHistoryBucket>(
            SEARCH_HISTORY_STORAGE_KEY
        ),
        DesktopEnv::get_storage::<stremio_core::types::events::DismissedEventsBucket>(
            DISMISSED_EVENTS_STORAGE_KEY
        ),
    );

    let profile = storage_value(PROFILE_STORAGE_KEY, profile_result).unwrap_or_default();
    let mut library = stremio_core::types::library::LibraryBucket::new(profile.uid(), vec![]);
    if let Some(recent_bucket) = storage_value(LIBRARY_RECENT_STORAGE_KEY, library_recent_result) {
        library.merge_bucket(recent_bucket);
    }
    if let Some(other_bucket) = storage_value(LIBRARY_STORAGE_KEY, library_result) {
        library.merge_bucket(other_bucket);
    }
    let streams_bucket = storage_value(STREAMS_STORAGE_KEY, streams_result)
        .unwrap_or_else(|| stremio_core::types::streams::StreamsBucket::new(profile.uid()));
    let content_settings = storage_value(CONTENT_SETTINGS_STORAGE_KEY, content_settings_result)
        .unwrap_or_else(|| {
            stremio_core::types::content_settings::ContentSettingsBucket::new(profile.uid())
        });
    let stream_presets = storage_value(STREAM_PRESETS_STORAGE_KEY, stream_presets_result)
        .unwrap_or_else(|| {
            stremio_core::types::stream_presets::StreamPresetsBucket::new(profile.uid())
        });
    let server_urls = storage_value(STREAMING_SERVER_URLS_STORAGE_KEY, server_urls_result)
        .or_else(|| storage_value("server_urls", legacy_server_urls_result))
        .unwrap_or_else(|| {
            stremio_core::types::server_urls::ServerUrlsBucket::new::<DesktopEnv>(profile.uid())
        });
    let notifications = storage_value(NOTIFICATIONS_STORAGE_KEY, notifications_result)
        .unwrap_or_else(|| {
            stremio_core::types::notifications::NotificationsBucket::new::<DesktopEnv>(
                profile.uid(),
                vec![],
            )
        });
    let search_history = storage_value(SEARCH_HISTORY_STORAGE_KEY, search_history_result)
        .unwrap_or_else(|| {
            stremio_core::types::search_history::SearchHistoryBucket::new(profile.uid())
        });
    let dismissed_events = storage_value(DISMISSED_EVENTS_STORAGE_KEY, dismissed_events_result)
        .unwrap_or_else(|| stremio_core::types::events::DismissedEventsBucket::new(profile.uid()));

    tracing::info!(
        addons_count = profile.addons.len(),
        library_items_count = library.items.len(),
        notifications_count = notifications.items.len(),
        search_history_count = search_history.items.len(),
        "startup storage hydrated"
    );

    StartupStorage {
        profile,
        library,
        streams_bucket,
        content_settings,
        stream_presets,
        server_urls,
        notifications,
        search_history,
        dismissed_events,
    }
}

fn storage_value<T>(
    key: &str,
    result: Result<Option<T>, stremio_core::runtime::EnvError>,
) -> Option<T> {
    match result {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(%error, key, "startup storage bucket could not be read");
            None
        }
    }
}

async fn select_startup_profile(
    ui: &UiHandle,
    all_profiles: Vec<profiles::LocalProfile>,
    active_profile: profiles::ProfileId,
    mut selection_rx: tokio::sync::mpsc::UnboundedReceiver<(String, String)>,
) -> anyhow::Result<profiles::ProfileId> {
    let initial_preflight = preflight_profile(&active_profile).await;
    let items = profile_items(&all_profiles);
    ui.emit(UiEvent::LocalProfilesUpdated {
        profiles: items,
        selected_id: Some(active_profile.as_str().to_owned()),
    });
    if all_profiles.len() <= 1 && initial_preflight.is_ok() {
        return Ok(active_profile);
    }

    ui.emit(UiEvent::ProfilePickerState {
        open: true,
        error: initial_preflight
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default(),
    });

    let limiter = profiles::PinAttemptLimiter::default();
    while let Some((profile_id, pin)) = selection_rx.recv().await {
        let Some(profile) = all_profiles
            .iter()
            .find(|profile| profile.id.as_str() == profile_id)
        else {
            ui.emit(UiEvent::ProfilePickerState {
                open: true,
                error: "That profile no longer exists".to_owned(),
            });
            continue;
        };
        if profile.has_pin
            && let Err(error) = profiles::verify_pin(&profile.id, &pin, &limiter).await
        {
            ui.emit(UiEvent::ProfilePickerState {
                open: true,
                error: error.to_string(),
            });
            continue;
        }
        match preflight_profile(&profile.id).await {
            Ok(()) => {
                profiles::set_active_profile(&profile.id)
                    .await
                    .context("could not persist the active local profile")?;
                ui.emit(UiEvent::ProfilePickerState {
                    open: false,
                    error: String::new(),
                });
                return Ok(profile.id.clone());
            }
            Err(error) => {
                core_env::set_active_profile_scope(active_profile.as_str());
                ui.emit(UiEvent::ProfilePickerState {
                    open: true,
                    error: format!("{error}. Retry or select another profile."),
                });
            }
        }
    }
    Err(anyhow::anyhow!(
        "profile picker closed before a profile was selected"
    ))
}

async fn preflight_profile(profile_id: &profiles::ProfileId) -> anyhow::Result<()> {
    core_env::set_active_profile_scope(profile_id.as_str());
    DesktopEnv::get_storage::<stremio_core::types::profile::Profile>(PROFILE_STORAGE_KEY)
        .await
        .map(|_| ())
        .map_err(|error| anyhow::anyhow!(error.to_string()))
}

fn profile_items(profiles: &[profiles::LocalProfile]) -> Vec<ProfileItemView> {
    profiles
        .iter()
        .map(|profile| ProfileItemView {
            id: profile.id.as_str().to_owned(),
            name: profile.name.clone(),
            avatar: profile.avatar.clone().unwrap_or_default(),
            role: match profile.role {
                profiles::ProfileRole::Owner => "Owner",
                profiles::ProfileRole::Standard => "Standard",
                profiles::ProfileRole::Kids => "Kids",
            }
            .to_owned(),
            has_pin: profile.has_pin,
        })
        .collect()
}

async fn refresh_profile_projection(ui: &UiHandle, status: Option<String>) {
    let selected_id = profiles::active_profile_id()
        .await
        .ok()
        .map(|id| id.as_str().to_owned());
    match profiles::list_profiles().await {
        Ok(list) => {
            ui.emit(UiEvent::LocalProfilesUpdated {
                profiles: profile_items(&list),
                selected_id,
            });
            ui.emit(UiEvent::ProfileManagerError(status.unwrap_or_default()));
        }
        Err(error) => ui.emit(UiEvent::ProfileManagerError(error.to_string())),
    }
}

async fn refresh_integration_projection(
    ui: &UiHandle,
    profile: &profiles::ProfileId,
    status: Option<String>,
) {
    match integrations::configured_integration_names(profile.as_str()).await {
        Ok(names) => ui.emit(UiEvent::ConfiguredIntegrationsUpdated {
            names,
            status: status.unwrap_or_default(),
        }),
        Err(error) => ui.emit(UiEvent::IntegrationsStatus(error.to_string())),
    }
}

async fn load_profile_customization(ui: &UiHandle, profile: &profiles::ProfileId) {
    let preset = profiles::setting(profile, "home-layout-preset")
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| "Side Rail".to_owned());
    let manifest = profiles::setting(profile, "theme-manifest-v1")
        .await
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_str::<customization::ThemeManifestV1>(&value).ok())
        .filter(|manifest| manifest.validate().is_ok());

    if let Some(manifest) = manifest {
        ui.emit(UiEvent::ThemeAppearance(ThemeAppearanceUpdate::Manifest(
            Box::new(manifest),
        )));
    } else {
        ui.emit(UiEvent::ThemeAppearance(ThemeAppearanceUpdate::Config(
            Box::new(config::load_config()),
        )));
        ui.emit(UiEvent::HomeLayoutPreset(preset));
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "restore_ready is forwarded unchanged to the matching UI event field"
)]
fn emit_operations_status(ui: &UiHandle, message: String, restore_ready: bool) {
    ui.emit(UiEvent::OperationsStatus {
        message,
        restore_ready,
    });
}

fn layout_preset(value: &str) -> customization::HomeLayoutPreset {
    match value {
        "Top Bar" => customization::HomeLayoutPreset::TopBar,
        "Minimal" => customization::HomeLayoutPreset::Minimal,
        "Classic Home" => customization::HomeLayoutPreset::Classic,
        _ => customization::HomeLayoutPreset::SideRail,
    }
}

fn metadata_provider_kind(name: &str) -> Option<media_integrations::ProviderKind> {
    match name {
        "TMDB" => Some(media_integrations::ProviderKind::Tmdb),
        "OMDb" => Some(media_integrations::ProviderKind::Omdb),
        "MDBList" => Some(media_integrations::ProviderKind::Mdblist),
        "Fanart.tv" => Some(media_integrations::ProviderKind::Fanart),
        "RPDB" => Some(media_integrations::ProviderKind::Rpdb),
        _ => None,
    }
}

fn format_debrid_status(status: debrid::AccountStatus) -> String {
    let account = status.username.unwrap_or_else(|| "account".to_owned());
    match status.expires_at {
        Some(expires) => format!("Connected {account} · expires {expires}"),
        None if status.premium => format!("Connected {account} · premium active"),
        None => format!("Connected {account}"),
    }
}

fn ranking_mode_name(mode: stream_ranking::RankingMode) -> &'static str {
    match mode {
        stream_ranking::RankingMode::Smart => "Smart",
        stream_ranking::RankingMode::Quality => "Quality",
        stream_ranking::RankingMode::Smallest => "Smallest",
        stream_ranking::RankingMode::Seeders => "Seeders",
        stream_ranking::RankingMode::Original => "Original",
    }
}

fn persist_profile_setting(key: &'static str, value: &'static str) {
    tokio::spawn(async move {
        match profiles::active_profile_id().await {
            Ok(profile_id) => {
                if let Err(error) = profiles::set_setting(&profile_id, key, value).await {
                    tracing::warn!(%error, setting = key, "failed to save profile setting");
                }
            }
            Err(error) => {
                tracing::warn!(%error, setting = key, "active profile is unavailable");
            }
        }
    });
}

fn download_filename(title: &str, link: &str) -> String {
    let extension = url::Url::parse(link)
        .ok()
        .and_then(|url| {
            Path::new(url.path())
                .extension()
                .and_then(|extension| extension.to_str())
                .map(ToOwned::to_owned)
        })
        .filter(|extension| extension.len() <= 8)
        .unwrap_or_else(|| "mp4".to_owned());
    format!("{title}.{extension}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_torrent_extension_case_insensitively() {
        assert!(WindowController::is_torrent_file(Path::new(
            "movie.torrent"
        )));
        assert!(WindowController::is_torrent_file(Path::new("show.TORRENT")));
        assert!(!WindowController::is_torrent_file(Path::new("video.mp4")));
    }

    #[test]
    fn download_filename_preserves_short_extension_or_defaults_mp4() {
        assert_eq!(
            download_filename("Movie", "https://example.com/stream/video.mkv"),
            "Movie.mkv"
        );
        assert_eq!(
            download_filename("Movie", "https://example.com/stream"),
            "Movie.mp4"
        );
    }
}
