use std::sync::{Arc, Mutex, OnceLock};

use core_env::DesktopEnv;
use stremio_core::{
    models::calendar::{Calendar, YearMonthDate},
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionLoad},
    },
    types::{addon::Descriptor, library::LibraryBucket},
};

use crate::{
    app_model::{AppModel, AppModelField},
    models::{Fingerprint, SyncFingerprint, sync_fingerprint_changed},
    navigation::NavigationController,
    ui::{
        CalendarCellView, CalendarMediaItemView, CalendarRowView, CalendarSyncView, UiEvent,
        UiHandle,
    },
};

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

static LAST_SYNC_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();
static LAST_SOURCE_STATE: OnceLock<Mutex<Option<SyncFingerprint>>> = OnceLock::new();

pub fn clear_sync_state() {
    *LAST_SYNC_STATE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    *LAST_SOURCE_STATE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

fn month_name(month: u32) -> &'static str {
    month
        .checked_sub(1)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| MONTH_NAMES.get(index))
        .copied()
        .unwrap_or("")
}

fn dispatch_calendar(
    runtime: &Arc<Runtime<DesktopEnv, AppModel>>,
    selected: Option<YearMonthDate>,
) -> bool {
    let Some((source, current_selection)) = runtime.model().ok().map(|model| {
        (
            source_fingerprint(&model.ctx.library, &model.ctx.profile.addons),
            model.calendar.selected.clone(),
        )
    }) else {
        return false;
    };
    let source_changed = {
        let cache = LAST_SOURCE_STATE.get_or_init(|| Mutex::new(None));
        let mut previous = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed = previous.as_ref().is_none_or(|previous| previous != &source);
        *previous = Some(source);
        changed
    };
    let selection_changed = selected
        .as_ref()
        .is_some_and(|selected| current_selection.as_ref() != Some(selected));
    if current_selection.is_some() && !source_changed && !selection_changed {
        return false;
    }

    if source_changed {
        runtime.dispatch(RuntimeAction {
            field: Some(AppModelField::Calendar),
            action: Action::Unload,
        });
    }
    runtime.dispatch(RuntimeAction {
        field: Some(AppModelField::Calendar),
        action: Action::Load(ActionLoad::Calendar(selected)),
    });
    true
}

pub fn ensure_loaded(runtime: &Arc<Runtime<DesktopEnv, AppModel>>) -> bool {
    let selected = runtime
        .model()
        .ok()
        .and_then(|model| model.calendar.selected.clone());
    dispatch_calendar(runtime, selected)
}

#[derive(Clone)]
pub struct CalendarController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    navigation: NavigationController,
    ui: UiHandle,
}

impl_opaque_debug!(CalendarController);

impl CalendarController {
    #[must_use]
    pub fn new(
        runtime: Arc<Runtime<DesktopEnv, AppModel>>,
        navigation: NavigationController,
        ui: UiHandle,
    ) -> Self {
        Self {
            runtime,
            navigation,
            ui,
        }
    }

    pub fn previous(&self) {
        let selected = self
            .runtime
            .model()
            .ok()
            .map(|model| model.calendar.selectable.prev.clone());
        if let Some(selected) = selected {
            self.ui.emit(UiEvent::CalendarLoading(true));
            if !dispatch_calendar(&self.runtime, Some(selected)) {
                self.ui.emit(UiEvent::CalendarLoading(false));
            }
        }
    }

    pub fn next(&self) {
        let selected = self
            .runtime
            .model()
            .ok()
            .map(|model| model.calendar.selectable.next.clone());
        if let Some(selected) = selected {
            self.ui.emit(UiEvent::CalendarLoading(true));
            if !dispatch_calendar(&self.runtime, Some(selected)) {
                self.ui.emit(UiEvent::CalendarLoading(false));
            }
        }
    }

    pub fn select_item(&self, id: String, media_type: String, video_id: String) {
        let video_id = (!video_id.is_empty()).then_some(video_id);
        crate::models::details::open_details_route(&self.ui, &self.runtime, &self.navigation, &id);
        crate::models::details::load_meta_details_for_video(
            &self.runtime,
            id,
            Some(media_type),
            video_id,
        );
    }
}

#[tracing::instrument(skip_all)]
pub fn build_sync(calendar: &Calendar) -> Option<CalendarSyncView> {
    if !sync_fingerprint_changed(&LAST_SYNC_STATE, state_fingerprint(calendar)) {
        return None;
    }

    let Some(selected) = calendar.selected.as_ref() else {
        return Some(CalendarSyncView {
            selected_year: 0,
            selected_month: String::new(),
            previous_month: String::new(),
            next_month: String::new(),
            rows: Vec::new(),
        });
    };

    let offset =
        usize::try_from(calendar.month_info.first_weekday).expect("calendar weekday fits in usize");
    let day_count =
        usize::try_from(calendar.month_info.days).expect("calendar day count fits in usize");
    let cell_count = (offset + day_count).div_ceil(7) * 7;
    let mut cells = Vec::with_capacity(cell_count);

    for _ in 0..offset {
        cells.push(CalendarCellView {
            blank: true,
            day: 0,
            today: false,
            items: Vec::new(),
        });
    }

    for day in &calendar.items {
        let media = day
            .items
            .iter()
            .map(|content| CalendarMediaItemView {
                meta_id: content.meta_item.preview.id.clone(),
                media_type: content.meta_item.preview.r#type.clone(),
                video_id: content.video.id.clone(),
                title: content.meta_item.preview.name.clone(),
                poster_url: content
                    .meta_item
                    .preview
                    .poster
                    .as_ref()
                    .map(url::Url::to_string)
                    .unwrap_or_default(),
                poster: crate::image_cache::get_poster_image(
                    content.meta_item.preview.poster.as_ref(),
                ),
            })
            .collect();

        cells.push(CalendarCellView {
            blank: false,
            day: i32::try_from(day.date.day).unwrap_or_default(),
            today: calendar.month_info.today == Some(day.date.day),
            items: media,
        });
    }

    while cells.len() < cell_count {
        cells.push(CalendarCellView {
            blank: true,
            day: 0,
            today: false,
            items: Vec::new(),
        });
    }

    let rows = cells
        .chunks(7)
        .map(|chunk| CalendarRowView {
            cells: chunk.to_vec(),
        })
        .collect();

    Some(CalendarSyncView {
        selected_year: selected.year,
        selected_month: month_name(selected.month).to_owned(),
        previous_month: month_name(calendar.selectable.prev.month).to_owned(),
        next_month: month_name(calendar.selectable.next.month).to_owned(),
        rows,
    })
}

pub fn state_fingerprint(calendar: &Calendar) -> SyncFingerprint {
    let mut fingerprint = Fingerprint::new();
    if let Some(selected) = &calendar.selected {
        fingerprint.bool(true);
        fingerprint.i64(i64::from(selected.year));
        fingerprint.u64(u64::from(selected.month));
    } else {
        fingerprint.bool(false);
    }
    fingerprint.i64(i64::from(calendar.selectable.prev.year));
    fingerprint.u64(u64::from(calendar.selectable.prev.month));
    fingerprint.i64(i64::from(calendar.selectable.next.year));
    fingerprint.u64(u64::from(calendar.selectable.next.month));
    fingerprint.u64(u64::from(calendar.month_info.first_weekday));
    fingerprint.u64(u64::from(calendar.month_info.days));
    fingerprint.u64(u64::from(calendar.month_info.today.unwrap_or_default()));
    for day in &calendar.items {
        fingerprint.i64(i64::from(day.date.year));
        fingerprint.u64(u64::from(day.date.month));
        fingerprint.u64(u64::from(day.date.day));
        for content in &day.items {
            let preview = &content.meta_item.preview;
            fingerprint.str(&preview.id);
            fingerprint.str(&preview.r#type);
            fingerprint.str(&content.video.id);
            fingerprint.str(&preview.name);
            fingerprint.optional_str(preview.poster.as_ref().map(url::Url::as_str));
        }
    }
    fingerprint.finish()
}

pub fn source_fingerprint(library: &LibraryBucket, addons: &[Descriptor]) -> SyncFingerprint {
    let mut relevant_items = library
        .items
        .values()
        .filter(|item| !item.removed && !item.temp)
        .collect::<Vec<_>>();
    relevant_items.sort_unstable_by(|left, right| {
        right
            .mtime
            .cmp(&left.mtime)
            .then_with(|| left.id.cmp(&right.id))
    });
    relevant_items.truncate(stremio_core::constants::CALENDAR_ITEMS_COUNT);
    relevant_items.sort_unstable_by(|left, right| left.id.cmp(&right.id));

    let mut fingerprint = Fingerprint::new();
    for item in relevant_items {
        fingerprint.str(&item.id);
        fingerprint.str(&item.r#type);
    }
    fingerprint.bytes(&crate::models::profile_addons_fingerprint(addons));
    for addon in addons {
        for catalog in &addon.manifest.catalogs {
            for extra in catalog.extra.iter() {
                fingerprint.str(&extra.name);
                fingerprint.bool(extra.is_required);
                for option in &extra.options {
                    fingerprint.str(option);
                }
            }
        }
    }
    fingerprint.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_cleanup_invalidates_identical_calendar_sync() {
        let calendar_fingerprint = [1; 32];
        let source_fingerprint = [2; 32];

        clear_sync_state();
        assert!(sync_fingerprint_changed(
            &LAST_SYNC_STATE,
            calendar_fingerprint
        ));
        assert!(sync_fingerprint_changed(
            &LAST_SOURCE_STATE,
            source_fingerprint
        ));
        assert!(!sync_fingerprint_changed(
            &LAST_SYNC_STATE,
            calendar_fingerprint
        ));
        assert!(!sync_fingerprint_changed(
            &LAST_SOURCE_STATE,
            source_fingerprint
        ));

        clear_sync_state();
        assert!(sync_fingerprint_changed(
            &LAST_SYNC_STATE,
            calendar_fingerprint
        ));
        assert!(sync_fingerprint_changed(
            &LAST_SOURCE_STATE,
            source_fingerprint
        ));
    }
}
