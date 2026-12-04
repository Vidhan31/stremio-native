//! Thin Slint callback wiring delegating all application actions to [`AppSession`].

use std::{path::PathBuf, sync::Arc};

use client_core::{
    app_session::AppSession,
    community_addons::CommunityAddonsController,
    downloads, image_cache,
    models::{
        addons::AddonsController, auth::AuthController, board::BoardController, events, onboarding,
    },
};
use slint::ComponentHandle;

use crate::{MainWindow, slint_ui};

pub fn install(ui: &MainWindow, session: &AppSession) {
    install_shell(ui, session);
    install_auth(ui, session);
    install_board(ui, session);
    install_calendar(ui, session);
    install_discover(ui, session);
    install_library(ui, session);
    install_search(ui, session);
    install_addons(ui, session);
    install_details(ui, session);
    install_settings(ui, session);
    install_player(ui, session);
    install_downloads(ui, session);
    install_profiles(ui, session);
    install_integrations(ui, session);
    install_operations(ui, session);
}

fn install_shell(ui: &MainWindow, session: &AppSession) {
    let ui_weak = ui.as_weak();

    ui.on_request_poster(|url| image_cache::request_image(url.as_str()));

    let streams = session.streams.clone();
    ui.on_open_external_url(move |url| streams.open_external_url(url.as_str()));

    let streams = session.streams.clone();
    ui.on_play_url_magnet_from_clipboard(move || streams.play_url_magnet_from_clipboard());

    let streams = session.streams.clone();
    ui.on_tab_changed(move |tab| streams.tab_changed(tab));

    let streams = session.streams.clone();
    ui.on_navigation_back(move || streams.navigation_back());

    let streams = session.streams.clone();
    ui.on_navigation_forward(move || streams.navigation_forward());

    ui.on_toggle_fullscreen({
        let ui_weak = ui_weak.clone();
        move || {
            if let Some(ui) = ui_weak.upgrade() {
                let fs = !ui.window().is_fullscreen();
                ui.window().set_fullscreen(fs);
                ui.set_is_fullscreen(fs);
            }
        }
    });

    let rt = Arc::clone(&session.runtime);
    ui.on_event_dismiss(move |event_id| events::dismiss(&rt, event_id.as_str()));

    let rt = Arc::clone(&session.runtime);
    let ui_handle = session.ui.clone();
    let ui_state = Arc::clone(&session.ui_state);
    ui.on_event_action(move |event_id, url| {
        events::trigger_action(&rt, &ui_handle, &ui_state, event_id.as_str(), url.as_str());
    });

    ui.on_onboarding_completed(onboarding::complete_onboarding);

    let hover = session.hover_preview.clone();
    ui.on_hover_preview_requested(move |meta_id, media_type| {
        hover.requested(meta_id.as_str(), media_type.as_str());
    });

    let hover = session.hover_preview.clone();
    ui.on_hover_preview_dismissed(move || hover.dismissed());

    let hover = session.hover_preview.clone();
    ui.on_hover_preview_toggle_muted(move || hover.toggle_muted());

    let hover = session.hover_preview.clone();
    ui.on_hover_preview_play(move || hover.play());

    let hover = session.hover_preview.clone();
    ui.on_hover_preview_toggle_library(move || hover.toggle_library());

    #[cfg(feature = "plugins")]
    {
        let sender = session.plugin_sender();
        ui.on_plugin_run_action(move |action_id| {
            if let Some(sender) = sender.as_ref() {
                let _ = sender.try_send(client_core::plugins::LuaEvent::RunAction(
                    action_id.to_string(),
                ));
            }
        });
    }
    #[cfg(not(feature = "plugins"))]
    ui.on_plugin_run_action(|_| {});
}

fn install_auth(ui: &MainWindow, session: &AppSession) {
    let auth = session.auth.clone();
    ui.on_submit_login(move |email, password| {
        auth.submit_login(email.as_str(), password.as_str());
    });

    let auth = session.auth.clone();
    ui.on_submit_register(move |email, password, tos, privacy, marketing| {
        auth.submit_register(email.as_str(), password.as_str(), tos, privacy, marketing);
    });

    let auth = session.auth.clone();
    ui.on_facebook_login(move || auth.facebook_login());

    let auth = session.auth.clone();
    ui.on_apple_login(move || auth.apple_login());

    let auth = session.auth.clone();
    ui.on_cancel_auth(move || auth.cancel_auth());

    ui.on_request_password_reset(|email| {
        AuthController::request_password_reset(email.as_str());
    });

    let auth = session.auth.clone();
    ui.on_logout(move || auth.logout());

    let auth = session.auth.clone();
    ui.on_guest_login(move || auth.guest_login());
}

fn install_board(ui: &MainWindow, session: &AppSession) {
    let ui_weak = ui.as_weak();

    let board = session.board.clone();
    ui.on_board_catalog_visible(move |index| board.catalog_visible(index));

    let board = session.board.clone();
    ui.on_board_item_selected(move |id, media_type, video_id| {
        board.select_item(id.to_string(), media_type.to_string(), video_id.to_string());
    });

    let board = session.board.clone();
    ui.on_remove_continue_watching(move |id| board.remove_continue_watching(id.to_string()));

    let board = session.board.clone();
    ui.on_board_see_all_continue_watching(move || board.see_all_continue_watching());

    let board = session.board.clone();
    ui.on_board_see_all_clicked(move |index| board.see_all_catalog(index));

    let board = session.board.clone();
    ui.on_board_play_clicked(move |id| board.play_item(id.to_string()));

    ui.on_board_dismiss_server_warning({
        let ui_weak = ui_weak.clone();
        move || {
            BoardController::dismiss_server_warning();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_board_show_server_warning(false);
            }
        }
    });

    let board = session.board.clone();
    ui.on_board_reload_server({
        let ui_weak = ui_weak.clone();
        move || {
            board.dismiss_server_warning_for_months(1);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_board_show_server_warning(false);
            }
        }
    });

    let board = session.board.clone();
    ui.on_board_open_server_settings({
        move || {
            board.dismiss_server_warning_for_months(600);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_board_show_server_warning(false);
            }
        }
    });
}

fn install_calendar(ui: &MainWindow, session: &AppSession) {
    let cal = session.calendar.clone();
    ui.on_calendar_previous(move || cal.previous());

    let cal = session.calendar.clone();
    ui.on_calendar_next(move || cal.next());

    let cal = session.calendar.clone();
    ui.on_calendar_item_selected(move |id, media_type, video_id| {
        cal.select_item(id.to_string(), media_type.to_string(), video_id.to_string());
    });
}

fn install_discover(ui: &MainWindow, session: &AppSession) {
    let discover = session.discover.clone();
    ui.on_discover_load_next_page(move || discover.load_next_page());

    let discover = session.discover.clone();
    ui.on_discover_type_changed(move |r_type| discover.type_changed(r_type.as_str()));

    let discover = session.discover.clone();
    ui.on_discover_catalog_changed(move |cat| discover.catalog_changed(cat.as_str()));

    let discover = session.discover.clone();
    ui.on_discover_genre_changed(move |genre| discover.genre_changed(genre.as_str()));

    let discover = session.discover.clone();
    ui.on_discover_extra_changed(move |name, value| {
        discover.extra_changed(name.as_str(), value.as_str());
    });

    let search = session.search.clone();
    let ui_weak = ui.as_weak();
    ui.on_discover_metadata_filter_selected(move |value| {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_search_query(value.clone());
        }
        search.submit_search(value.as_str());
    });

    let discover = session.discover.clone();
    ui.on_discover_install_selected_addon(move || discover.install_selected_addon());

    let discover = session.discover.clone();
    ui.on_discover_search_changed(move |query| discover.search_changed(query.as_str()));

    let discover = session.discover.clone();
    ui.on_discover_item_selected(move |id, media_type, video_id| {
        discover.select_item(id.to_string(), media_type.to_string(), video_id.to_string());
    });

    let discover = session.discover.clone();
    ui.on_discover_item_activated(move |id, media_type, video_id| {
        discover.activate_item(id.to_string(), media_type.to_string(), video_id.to_string());
    });

    let discover = session.discover.clone();
    ui.on_play_preview(move || discover.play_preview());

    let discover = session.discover.clone();
    ui.on_toggle_library_preview(move || discover.toggle_library_preview());
}

fn install_library(ui: &MainWindow, session: &AppSession) {
    let lib = session.library.clone();
    ui.on_library_load_next_page(move || lib.load_next_page());

    let lib = session.library.clone();
    ui.on_library_type_changed(move |label| lib.type_changed(label.as_str()));

    let lib = session.library.clone();
    ui.on_library_sort_changed(move |label| lib.sort_changed(label.as_str()));

    let lib = session.library.clone();
    ui.on_library_search_changed(move |query| lib.search_changed(query.as_str()));

    let lib = session.library.clone();
    ui.on_library_item_selected(move |id, media_type, video_id| {
        lib.select_item(id.to_string(), media_type.to_string(), video_id.to_string());
    });

    let lib = session.library.clone();
    ui.on_library_remove_item(move |id| lib.remove_item(id.to_string()));

    let lib = session.library.clone();
    ui.on_library_watched_changed(move |id, watched| lib.set_watched(id.to_string(), watched));

    let lib = session.library.clone();
    ui.on_library_dismiss_item(move |id| lib.dismiss_item(id.to_string()));

    let lib = session.library.clone();
    ui.on_library_play_item(move |id| lib.play_item(id.as_str()));

    let local = session.local_library.clone();
    ui.on_library_local_add_root(move |path| local.add_root(PathBuf::from(path.as_str())));

    let local = session.local_library.clone();
    ui.on_library_local_rescan(move || local.rescan());

    let local = session.local_library.clone();
    ui.on_library_local_play(move |id| local.play_item(id.to_string()));
}

fn install_search(ui: &MainWindow, session: &AppSession) {
    let search = session.search.clone();
    ui.on_search_catalog_visible(move |index| search.catalog_visible(index));

    let search = session.search.clone();
    ui.on_global_search_edited(move |query| search.query_edited(query.as_str()));

    let search = session.search.clone();
    ui.on_global_search_submitted(move |query| search.submit_search(query.as_str()));

    let search = session.search.clone();
    ui.on_global_search_suggestion_selected(move |query| search.submit_search(query.as_str()));

    let search = session.search.clone();
    ui.on_search_item_selected(move |id, media_type, video_id| {
        search.open_item(id.to_string(), media_type.to_string(), video_id.to_string());
    });
}

fn install_addons(ui: &MainWindow, session: &AppSession) {
    let addons = session.addons.clone();
    ui.on_addons_load_next_page(move || addons.load_next_page());

    let addons = session.addons.clone();
    ui.on_install_addon(move |url| addons.install_addon(url.to_string()));

    let addons = session.addons.clone();
    ui.on_uninstall_addon(move |url| addons.uninstall_addon(url.to_string()));

    let addons = session.addons.clone();
    ui.on_reorder_addon(move |from, to| addons.reorder_addon(from, to));

    let addons = session.addons.clone();
    ui.on_open_addon_details(move |url| addons.open_details(url.as_str()));

    let addons = session.addons.clone();
    ui.on_close_addon_details(move || addons.close_details());

    ui.on_configure_addon(|url| AddonsController::configure_addon(url.as_str()));
    ui.on_share_addon(|url| AddonsController::share_addon(url.as_str()));
    ui.on_addon_share_social(|platform, url| {
        AddonsController::share_social(platform.as_str(), url.as_str());
    });

    let addons = session.addons.clone();
    ui.on_addons_search_changed(move |query| addons.search_changed(query.as_str()));

    let community = session.community_addons.clone();
    let ui_handle = session.ui.clone();
    ui.on_addons_community_filters_changed(move |media_type, sort, category, query| {
        community.filters_changed(
            &ui_handle,
            media_type.as_str(),
            sort.as_str(),
            category.as_str(),
            query.as_str(),
        );
    });

    let community = session.community_addons.clone();
    let ui_handle = session.ui.clone();
    ui.on_addons_community_load_next(move |media_type, sort, category, query, page| {
        community.load_next(
            &ui_handle,
            media_type.as_str(),
            sort.as_str(),
            category.as_str(),
            query.as_str(),
            page,
        );
    });

    let community = session.community_addons.clone();
    let ui_handle = session.ui.clone();
    ui.on_addons_community_unlock_adult(move |pin, media_type, sort, category, query| {
        community.unlock_adult(
            &ui_handle,
            pin.as_str(),
            media_type.as_str(),
            sort.as_str(),
            category.as_str(),
            query.as_str(),
        );
    });

    ui.on_addons_community_open_directory(CommunityAddonsController::open_directory);
}

fn install_details(ui: &MainWindow, session: &AppSession) {
    let details = session.details.clone();
    ui.on_details_toggle_library(move || details.toggle_library());

    let details = session.details.clone();
    ui.on_details_toggle_watched(move || details.toggle_watched());

    let details = session.details.clone();
    ui.on_details_notifications_changed(move |enabled| details.notifications_changed(enabled));

    let details = session.details.clone();
    ui.on_details_season_changed(move |season| details.season_changed(season));

    let details = session.details.clone();
    ui.on_details_season_step(move |direction| details.season_step(direction));

    let details = session.details.clone();
    ui.on_details_episode_changed(move |idx, video_id| {
        details.episode_changed(idx, video_id.to_string());
    });

    let details = session.details.clone();
    ui.on_details_manual_episode_selected(move |season, episode| {
        details.manual_episode_selected(season, episode);
    });

    let details = session.details.clone();
    ui.on_details_episode_search_changed(move |query| {
        details.episode_search_changed(query.as_str())
    });

    let details = session.details.clone();
    ui.on_details_toggle_episode_watched(move |video_id| {
        details.toggle_episode_watched(video_id.to_string());
    });

    let details = session.details.clone();
    ui.on_details_toggle_season_watched(move |season| details.toggle_season_watched(season));

    let details = session.details.clone();
    ui.on_details_share_copy(move |share_url| details.share_copy(share_url.as_str()));

    let details = session.details.clone();
    ui.on_details_share_social(move |platform, share_url| {
        details.share_social(platform.as_str(), share_url.as_str());
    });

    let streams = session.streams.clone();
    ui.on_details_ranking_mode_changed(move |mode| streams.ranking_mode_changed(mode.as_str()));

    let streams = session.streams.clone();
    ui.on_details_show_filtered_changed(move |show| streams.show_filtered_changed(show));

    let streams = session.streams.clone();
    ui.on_play_stream(move |selection_id| streams.play_stream(selection_id.as_str()));

    let streams = session.streams.clone();
    ui.on_details_copy_stream_link(move |selection_id| {
        streams.copy_stream_link(selection_id.as_str());
    });

    let streams = session.streams.clone();
    ui.on_details_copy_magnet_link(move |selection_id| {
        streams.copy_magnet_link(selection_id.as_str());
    });

    let streams = session.streams.clone();
    ui.on_details_copy_download_link(move |selection_id| {
        streams.download_stream(selection_id.as_str());
    });
}

fn install_settings(ui: &MainWindow, session: &AppSession) {
    let settings = session.settings.clone();
    ui.on_apply_cache_settings(move |val_gb| settings.apply_cache_settings(val_gb));

    let settings = session.settings.clone();
    ui.on_settings_change_interface_language(move |lang| {
        settings.change_interface_language(lang.as_str())
    });

    let settings = session.settings.clone();
    ui.on_settings_change_subtitles_language(move |lang| {
        settings.change_subtitles_language(lang.as_str())
    });

    let settings = session.settings.clone();
    ui.on_settings_change_torrent_profile(move |profile| {
        settings.change_torrent_profile(profile.as_str())
    });

    let settings = session.settings.clone();
    ui.on_settings_clear_search_history(move || settings.clear_search_history());

    let settings = session.settings.clone();
    ui.on_shutdown_server(move || settings.shutdown_server());

    let settings = session.settings.clone();
    ui.on_settings_change_hardware_acceleration(move |v| settings.change_hardware_acceleration(v));

    let settings = session.settings.clone();
    ui.on_settings_change_thumbnail_previews(move |v| settings.change_thumbnail_previews(v));

    let settings = session.settings.clone();
    ui.on_settings_export_data(move || settings.export_data());

    let settings = session.settings.clone();
    ui.on_settings_change_binge_watching(move |v| settings.change_binge_watching(v));

    let settings = session.settings.clone();
    ui.on_settings_change_discord_rpc_enabled(move |v| settings.change_discord_rpc_enabled(v));

    let settings = session.settings.clone();
    ui.on_settings_change_tidb_api_key(move |v| settings.change_tidb_api_key(v.as_str()));

    let settings = session.settings.clone();
    ui.on_settings_change_tidb_show_intro(move |v| settings.change_tidb_show_intro(v));

    let settings = session.settings.clone();
    ui.on_settings_change_tidb_show_recap(move |v| settings.change_tidb_show_recap(v));

    let settings = session.settings.clone();
    ui.on_settings_change_tidb_show_credits(move |v| settings.change_tidb_show_credits(v));

    let settings = session.settings.clone();
    ui.on_settings_change_tidb_show_preview(move |v| settings.change_tidb_show_preview(v));

    let settings = session.settings.clone();
    ui.on_settings_change_hide_spoilers(move |v| settings.change_hide_spoilers(v));

    let settings = session.settings.clone();
    ui.on_settings_change_gamepad_support(move |v| settings.change_gamepad_support(v));

    let settings = session.settings.clone();
    ui.on_settings_change_play_in_background(move |v| settings.change_play_in_background(v));

    let settings = session.settings.clone();
    ui.on_settings_change_subtitles_auto_select(move |v| settings.change_subtitles_auto_select(v));

    let settings = session.settings.clone();
    ui.on_settings_change_subtitles_font(move |v| settings.change_subtitles_font(v.as_str()));

    let settings = session.settings.clone();
    ui.on_settings_change_subtitles_size(move |v| settings.change_subtitles_size(v.as_str()));

    let settings = session.settings.clone();
    ui.on_settings_change_subtitles_bold(move |v| settings.change_subtitles_bold(v));

    let settings = session.settings.clone();
    ui.on_settings_change_subtitles_offset(move |v| settings.change_subtitles_offset(v.as_str()));

    let settings = session.settings.clone();
    ui.on_settings_change_seek_duration(move |v| settings.change_seek_duration(v.as_str()));

    let settings = session.settings.clone();
    ui.on_settings_change_seek_short_duration(move |v| {
        settings.change_seek_short_duration(v.as_str())
    });

    let settings = session.settings.clone();
    ui.on_settings_change_next_video_popup_duration(move |v| {
        settings.change_next_video_popup_duration(v.as_str());
    });

    let settings = session.settings.clone();
    ui.on_settings_change_external_player(move |v| settings.change_external_player(v.as_str()));

    let settings = session.settings.clone();
    ui.on_settings_change_audio_language(move |v| settings.change_audio_language(v.as_str()));

    let settings = session.settings.clone();
    ui.on_settings_change_spatial_audio_mode(move |v| {
        settings.change_spatial_audio_mode(v.as_str())
    });

    let settings = session.settings.clone();
    ui.on_settings_change_omniphony_string(move |k, v| {
        settings.change_omniphony_string(k.as_str(), v.as_str());
    });

    let settings = session.settings.clone();
    ui.on_settings_change_omniphony_number(move |k, v| {
        settings.change_omniphony_number(k.as_str(), v)
    });

    let settings = session.settings.clone();
    ui.on_settings_change_omniphony_bool(move |k, v| settings.change_omniphony_bool(k.as_str(), v));

    let settings = session.settings.clone();
    ui.on_settings_recenter_omniphony_head(move || settings.recenter_omniphony_head());

    let settings = session.settings.clone();
    ui.on_settings_change_ass_subtitles_styling(move |v| settings.change_ass_subtitles_styling(v));

    let settings = session.settings.clone();
    ui.on_settings_change_subtitles_text_color(move |c| {
        settings.change_subtitles_text_color(slint_ui::slint_to_rgba(c));
    });

    let settings = session.settings.clone();
    ui.on_settings_change_subtitles_background_color(move |c| {
        settings.change_subtitles_background_color(slint_ui::slint_to_rgba(c));
    });

    let settings = session.settings.clone();
    ui.on_settings_change_subtitles_outline_color(move |c| {
        settings.change_subtitles_outline_color(slint_ui::slint_to_rgba(c));
    });

    let settings = session.settings.clone();
    ui.on_settings_toggle_trakt(move || settings.toggle_trakt());

    let settings = session.settings.clone();
    ui.on_settings_add_streaming_server_url(move |v| settings.add_streaming_server_url(v.as_str()));

    let settings = session.settings.clone();
    ui.on_settings_delete_streaming_server_url(move |v| {
        settings.delete_streaming_server_url(v.as_str());
    });

    let settings = session.settings.clone();
    ui.on_settings_copy_remote_url(move |v| settings.copy_remote_url(v.as_str()));

    let settings = session.settings.clone();
    ui.on_settings_change_streaming_https_endpoint(move |v| {
        settings.change_streaming_https_endpoint(v.as_str());
    });

    let settings = session.settings.clone();
    ui.on_settings_change_streaming_transcode_profile(move |v| {
        settings.change_streaming_transcode_profile(v.as_str());
    });

    let settings = session.settings.clone();
    ui.on_settings_change_pause_on_minimize(move |v| settings.change_pause_on_minimize(v));

    let settings = session.settings.clone();
    ui.on_settings_change_quit_on_close(move |v| settings.change_quit_on_close(v));

    let settings = session.settings.clone();
    ui.on_settings_change_seeding_enabled(move |v| settings.change_seeding_enabled(v));

    let settings = session.settings.clone();
    ui.on_settings_change_dht_enabled(move |v| settings.change_dht_enabled(v));

    let settings = session.settings.clone();
    ui.on_settings_change_pex_enabled(move |v| settings.change_pex_enabled(v));

    let settings = session.settings.clone();
    ui.on_settings_change_lsd_enabled(move |v| settings.change_lsd_enabled(v));

    let settings = session.settings.clone();
    ui.on_settings_refresh_logs(move || settings.refresh_logs());

    let settings = session.settings.clone();
    ui.on_settings_open_logs_folder(move || settings.open_logs_folder());

    let updater = session.updater.clone();
    ui.on_settings_update_action(move || updater.trigger_action());

    let updater = session.updater.clone();
    ui.on_update_install(move || updater.install());

    let updater = session.updater.clone();
    ui.on_update_dismiss(move || updater.dismiss());
}

fn install_player(ui: &MainWindow, session: &AppSession) {
    let ui_weak = ui.as_weak();

    ui.on_player_toggle_pip({
        let ui_weak = ui_weak.clone();
        move || {
            if let Some(ui) = ui_weak.upgrade() {
                slint_ui::toggle_pip(&ui);
                ui.invoke_close_player_menus();
            }
        }
    });

    ui.on_player_toggle_fullscreen({
        let ui_weak = ui_weak.clone();
        move || {
            if let Some(ui) = ui_weak.upgrade() {
                slint_ui::exit_pip(&ui);
                let fs = !ui.window().is_fullscreen();
                ui.window().set_fullscreen(fs);
                ui.set_is_fullscreen(fs);
            }
        }
    });

    let Some(bridge) = session.playback_bridge() else {
        return;
    };

    let b = bridge.clone();
    ui.on_player_activity(move || b.activity());

    let b = bridge.clone();
    ui.on_player_toggle_pause(move || b.toggle_pause());

    let b = bridge.clone();
    ui.on_player_seek(move |progress| b.seek(progress));

    let b = bridge.clone();
    ui.on_player_seek_relative(move |seconds| b.seek_relative(seconds));

    let b = bridge.clone();
    ui.on_player_change_volume(move |vol| b.change_volume(vol));

    let b = bridge.clone();
    ui.on_player_toggle_mute(move || b.toggle_mute());

    let b = bridge.clone();
    ui.on_player_change_audio(move |idx| b.change_audio(idx));

    let b = bridge.clone();
    ui.on_player_change_subtitle(move |idx| b.change_subtitle(idx));

    let b = bridge.clone();
    ui.on_player_change_secondary_subtitle(move |idx| b.change_secondary_subtitle(idx));

    let b = bridge.clone();
    ui.on_player_change_subtitle_delay(move |s| b.change_subtitle_delay(s));

    let b = bridge.clone();
    ui.on_player_change_subtitle_size(move |p| b.change_subtitle_size(p));

    let b = bridge.clone();
    ui.on_player_change_subtitle_offset(move |p| b.change_subtitle_offset(p));

    let b = bridge.clone();
    ui.on_player_change_secondary_subtitle_size(move |p| b.change_secondary_subtitle_size(p));

    let b = bridge.clone();
    ui.on_player_change_secondary_subtitle_offset(move |p| b.change_secondary_subtitle_offset(p));

    let b = bridge.clone();
    ui.on_player_change_audio_delay(move |s| b.change_audio_delay(s));

    let b = bridge.clone();
    ui.on_player_change_speed(move |speed| b.change_speed(speed));

    let b = bridge.clone();
    ui.on_player_change_video_scale(move |mode| b.change_video_scale(mode));

    let b = bridge.clone();
    ui.on_player_change_shader_preset(move |idx| b.change_shader_preset(idx));

    let b = bridge.clone();
    ui.on_player_set_ab_loop_point(move |action| b.set_ab_loop_point(action));

    let b = bridge.clone();
    ui.on_player_set_sleep_timer(move |value| b.set_sleep_timer(value));

    let b = bridge.clone();
    ui.on_player_capture_frame({
        let ui_weak = ui_weak.clone();
        move || {
            let (title, video_id) = ui_weak
                .upgrade()
                .map(|ui| {
                    (
                        ui.get_player_title().to_string(),
                        ui.get_player_active_video_id().to_string(),
                    )
                })
                .unwrap_or_default();
            b.capture_frame(&title, &video_id);
        }
    });

    let b = bridge.clone();
    ui.on_player_reveal_last_capture(move || b.reveal_last_capture());

    let b = bridge.clone();
    ui.on_player_cycle_hdr_mode({
        let ui_weak = ui_weak.clone();
        move || {
            let mode = ui_weak
                .upgrade()
                .map(|ui| ui.get_player_hdr_mode())
                .unwrap_or(0);
            b.cycle_hdr_mode(mode);
        }
    });

    let b = bridge.clone();
    ui.on_player_retry_playback(move || b.retry_playback());

    let b = bridge.clone();
    let nav = session.navigation.clone();
    ui.on_player_choose_another_stream(move || b.choose_another_stream(&nav));

    let b = bridge.clone();
    let nav = session.navigation.clone();
    ui.on_player_return_to_details(move || b.return_to_details(&nav));

    let b = bridge.clone();
    ui.on_player_seek_hover(move |p| b.seek_hover(p));

    let b = bridge.clone();
    ui.on_player_seek_leave(move || b.seek_leave());

    let b = bridge.clone();
    ui.on_player_copy_stream_link(move || b.copy_stream_link());

    let b = bridge.clone();
    ui.on_player_copy_magnet_link(move || b.copy_magnet_link());

    let b = bridge.clone();
    ui.on_player_download_subs(move || b.download_subs());

    let b = bridge.clone();
    ui.on_player_download_video(move || b.download_video());

    let b = bridge.clone();
    ui.on_player_open_external_player(move || b.open_external_player());

    let b = bridge.clone();
    ui.on_player_refresh_cast_devices(move || b.refresh_cast_devices());

    let b = bridge.clone();
    ui.on_player_cast_device(move |device| b.cast_device(device.as_str()));

    let b = bridge.clone();
    ui.on_player_season_changed(move |season| b.season_changed(season));

    let b = bridge.clone();
    ui.on_player_season_step(move |dir| b.season_step(dir));

    let b = bridge.clone();
    ui.on_player_toggle_episode_watched(move |video_id| {
        b.toggle_episode_watched(video_id.as_str());
    });

    let b = bridge.clone();
    ui.on_player_mark_season_watched(move |season| b.mark_season_watched(season));

    let b = bridge.clone();
    let nav = session.navigation.clone();
    ui.on_player_next_episode(move || b.next_episode(&nav));

    let b = bridge.clone();
    let nav = session.navigation.clone();
    ui.on_player_play_saved_episode(move |video_id| {
        b.play_saved_episode(&nav, video_id.as_str());
    });

    let b = bridge.clone();
    let nav = session.navigation.clone();
    ui.on_player_play_episode(move |idx, video_id| {
        b.play_episode(&nav, idx, video_id.as_str());
    });

    let b = bridge.clone();
    let nav = session.navigation.clone();
    ui.on_player_close(move || {
        if let Some(ui) = ui_weak.upgrade() {
            slint_ui::exit_pip(&ui);
            if ui.window().is_fullscreen() {
                ui.window().set_fullscreen(false);
                ui.set_is_fullscreen(false);
            }
        }
        b.close(&nav);
    });

    let b = bridge;
    ui.on_player_skip_segment(move || b.skip_segment());
}

fn install_downloads(ui: &MainWindow, session: &AppSession) {
    let ui_handle = session.ui.clone();
    ui.on_downloads_refresh(move || {
        let ui_handle = ui_handle.clone();
        tokio::spawn(downloads::project_active_profile(ui_handle));
    });

    let dm = Arc::clone(&session.download_manager);
    let ui_handle = session.ui.clone();
    ui.on_downloads_pause(move |id| {
        downloads::pause_job(Arc::clone(&dm), ui_handle.clone(), id.to_string());
    });

    let dm = Arc::clone(&session.download_manager);
    let ui_handle = session.ui.clone();
    ui.on_downloads_resume(move |id| {
        downloads::resume_job(Arc::clone(&dm), ui_handle.clone(), id.to_string());
    });

    let dm = Arc::clone(&session.download_manager);
    let ui_handle = session.ui.clone();
    ui.on_downloads_cancel(move |id| {
        downloads::cancel_job(Arc::clone(&dm), ui_handle.clone(), id.to_string());
    });

    let ui_handle = session.ui.clone();
    ui.on_downloads_reveal(move |id| {
        downloads::reveal_job(ui_handle.clone(), id.to_string());
    });

    let ui_handle = session.ui.clone();
    ui.on_downloads_play(move |id| {
        downloads::play_completed_job(ui_handle.clone(), id.to_string());
    });
}

fn install_profiles(ui: &MainWindow, session: &AppSession) {
    let profiles = session.profiles.clone();
    ui.on_profile_picker_selected(move |profile_id, pin| {
        profiles.select_profile(profile_id.as_str(), pin.as_str());
    });

    let profiles = session.profiles.clone();
    ui.on_profile_manager_create(move |name, role, profile_pin, owner_pin| {
        profiles.create_profile(
            name.as_str(),
            role.as_str(),
            profile_pin.as_str(),
            owner_pin.as_str(),
        );
    });

    let profiles = session.profiles.clone();
    ui.on_profile_manager_delete(move |profile_id, owner_pin| {
        profiles.delete_profile(profile_id.as_str(), owner_pin.as_str());
    });
}

fn install_integrations(ui: &MainWindow, session: &AppSession) {
    let integrations = session.integrations.clone();
    ui.on_integration_configure(move |provider, secret, endpoint, chat_id| {
        integrations.configure(
            provider.as_str(),
            secret.as_str(),
            endpoint.as_str(),
            chat_id.as_str(),
        );
    });

    let integrations = session.integrations.clone();
    ui.on_integration_disconnect(move |provider| {
        integrations.disconnect(provider.as_str());
    });
}

fn install_operations(ui: &MainWindow, session: &AppSession) {
    let ops = session.operations.clone();
    ui.on_operations_create_backup(move |path, include_secrets, passphrase| {
        ops.create_backup(path.as_str(), include_secrets, passphrase.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_preview_restore(move |path, passphrase| {
        ops.preview_restore(path.as_str(), passphrase.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_apply_restore(move |path, passphrase| {
        ops.apply_restore(path.as_str(), passphrase.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_create_diagnostics(move |path| {
        ops.create_diagnostics(path.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_run_speed_test(move |endpoint| {
        ops.run_speed_test(endpoint.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_save_network(move |region, bandwidth| {
        ops.save_network(region.as_str(), bandwidth.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_apply_layout(move |preset| {
        ops.apply_layout(preset.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_import_theme(move |path| {
        ops.import_theme(path.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_export_theme(move |path| {
        ops.export_theme(path.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_import_player_layout(move |path| {
        ops.import_player_layout(path.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_export_player_layout(move |path| {
        ops.export_player_layout(path.as_str());
    });

    let ops = session.operations.clone();
    ui.on_operations_reset_customization(move || {
        ops.reset_customization();
    });
}
