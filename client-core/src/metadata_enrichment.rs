use std::fmt::Write as _;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};

use futures::{StreamExt, stream::FuturesUnordered};
use media_integrations::ProviderKind;

use crate::ui::{UiEvent, UiHandle};

static LAST_REQUEST: OnceLock<Mutex<Option<(String, String)>>> = OnceLock::new();
static CURRENT_ENRICHMENT_ID: OnceLock<Mutex<String>> = OnceLock::new();
static REQUEST_TOKEN: AtomicU64 = AtomicU64::new(0);

#[must_use]
pub fn is_token_current(token: u64) -> bool {
    REQUEST_TOKEN.load(Ordering::Acquire) == token
}

#[expect(
    clippy::too_many_lines,
    reason = "the request pipeline coordinates provider fan-out, stale-request cancellation, and one UI result"
)]
pub fn request(ui: UiHandle, external_id: String) {
    let token = REQUEST_TOKEN.fetch_add(1, Ordering::AcqRel) + 1;
    let id_changed = {
        let mut current = CURRENT_ENRICHMENT_ID
            .get_or_init(|| Mutex::new(String::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed = *current != external_id;
        external_id.clone_into(&mut *current);
        changed
    };
    if id_changed && let Some(last) = LAST_REQUEST.get() {
        *last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    tokio::spawn(async move {
        if !is_token_current(token) {
            return;
        }
        let scope_id = match crate::profile_scope::active_scope().await {
            Ok(scope_id) => scope_id,
            Err(error) => {
                tracing::warn!(%error, "could not read the active profile identity for metadata enrichment");
                return;
            }
        };
        if !is_token_current(token) {
            return;
        }
        let request_key = (scope_id.clone(), external_id.clone());
        {
            let mut last = LAST_REQUEST
                .get_or_init(|| Mutex::new(None))
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if last.as_ref() == Some(&request_key) {
                return;
            }
            *last = Some(request_key);
        }
        ui.emit(UiEvent::EnrichmentStarted {
            external_id: external_id.clone(),
            token,
        });
        let Ok(providers) = crate::integrations::enabled_metadata_providers(&scope_id).await else {
            return;
        };
        let region = crate::config::load_config().region;
        let mut pending = FuturesUnordered::new();
        for provider in providers.into_iter().filter(|provider| {
            if external_id.starts_with("tt") {
                !matches!(provider.kind(), ProviderKind::Kitsu | ProviderKind::AniZip)
            } else {
                true
            }
        }) {
            let id = external_id.clone();
            let region = region.clone();
            pending.push(async move {
                let kind = provider.kind();
                let enriched = provider.enrich(&id).await;
                let watch = match &enriched {
                    Ok(meta) if kind == ProviderKind::Tmdb => {
                        let watch_id = meta
                            .external_ids
                            .get("tmdb")
                            .map_or(id.as_str(), String::as_str);
                        provider
                            .watch_providers(watch_id, &region)
                            .await
                            .unwrap_or_default()
                    }
                    _ => Vec::new(),
                };
                (kind, enriched, watch)
            });
        }
        let mut parts = Vec::<String>::new();
        let mut attribution_url = String::new();
        let mut watch_names = Vec::<String>::new();
        while let Some((kind, enriched, watch)) = pending.next().await {
            let Ok(enriched) = enriched else {
                tracing::debug!(
                    provider = kind.display_name(),
                    "optional metadata provider unavailable"
                );
                continue;
            };
            let mut part = kind.display_name().to_owned();
            if let Some(rating) = enriched.rating {
                write!(&mut part, " ★ {rating:.1}").expect("writing to a String cannot fail");
            }
            if let Some(attribution) = enriched.attribution {
                if attribution_url.is_empty() {
                    attribution_url = attribution.url;
                }
                write!(&mut part, " · {}", attribution.label)
                    .expect("writing to a String cannot fail");
            }
            parts.push(part);
            for offer in watch {
                if !watch_names.contains(&offer.provider_name) {
                    watch_names.push(offer.provider_name);
                }
            }
            let mut summary = parts.join("  |  ");
            if !watch_names.is_empty() {
                write!(
                    &mut summary,
                    "  |  Where to watch ({}): {}",
                    region,
                    watch_names.join(", ")
                )
                .expect("writing to a String cannot fail");
            }
            project_if_current(&ui, &external_id, token, summary, attribution_url.clone());
        }
    });
}

pub fn clear() {
    REQUEST_TOKEN.fetch_add(1, Ordering::AcqRel);
    *LAST_REQUEST
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    *CURRENT_ENRICHMENT_ID
        .get_or_init(|| Mutex::new(String::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = String::new();
}

fn project_if_current(
    ui: &UiHandle,
    external_id: &str,
    token: u64,
    summary: String,
    attribution_url: String,
) {
    let is_current = is_token_current(token)
        && CURRENT_ENRICHMENT_ID
            .get_or_init(|| Mutex::new(String::new()))
            .lock()
            .is_ok_and(|current| current.as_str() == external_id);
    if is_current {
        ui.emit(UiEvent::EnrichmentUpdated {
            external_id: external_id.to_owned(),
            summary,
            attribution_url,
            token,
        });
    }
}
