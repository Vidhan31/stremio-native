use std::sync::Arc;

use core_env::DesktopEnv;
use stremio_core::runtime::{
    Runtime, RuntimeAction,
    msg::{Action, ActionCtx},
};

use crate::{
    app_model::{AppModel, AppModelField},
    navigation::Tab,
    ui::{UiEvent, UiHandle},
    ui_state::AppUiState,
};

pub fn dismiss(runtime: &Runtime<DesktopEnv, AppModel>, event_id: &str) {
    if event_id.is_empty() {
        return;
    }
    runtime.dispatch(RuntimeAction {
        field: Some(AppModelField::Ctx),
        action: Action::Ctx(ActionCtx::DismissEvent(event_id.to_owned())),
    });
}

pub fn trigger_action(
    runtime: &Runtime<DesktopEnv, AppModel>,
    ui: &UiHandle,
    ui_state: &AppUiState,
    event_id: &str,
    url: &str,
) {
    dismiss(runtime, event_id);
    if !url.is_empty() && url == ui_state.event_modal_addon_manifest_url() {
        ui.emit(UiEvent::SelectTab(Tab::Addons));
        ui.emit(UiEvent::OpenAddonDetails(url.to_owned()));
    } else if !url.is_empty()
        && let Err(error) = open::that(url)
    {
        tracing::warn!(%error, %url, "failed to open event URL");
    }
}

pub fn fetch_events(runtime: &Arc<Runtime<DesktopEnv, AppModel>>) {
    runtime.dispatch(RuntimeAction {
        field: Some(AppModelField::Ctx),
        action: Action::Ctx(ActionCtx::GetEvents),
    });
}
