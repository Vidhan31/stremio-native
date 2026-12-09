use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use core_env::DesktopEnv;
use serde::Deserialize;
use stremio_core::{
    runtime::{
        Runtime, RuntimeAction,
        msg::{Action, ActionCtx},
    },
    types::{api::AuthRequest, profile::GDPRConsent},
};
use tokio::time::{Duration, sleep};

use crate::{
    app_model::AppModel,
    ui::{UiEvent, UiHandle},
    ui_state::AppUiState,
};

const STREMIO_URL: &str = "https://www.strem.io";
const MAX_SOCIAL_LOGIN_TRIES: usize = 25;

#[must_use]
pub fn is_valid_email(value: &str) -> bool {
    let value = value.trim();
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && !value.chars().any(char::is_whitespace)
}

#[derive(Deserialize)]
struct FacebookLoginResponse {
    user: FacebookLoginUser,
}

#[derive(Deserialize)]
struct FacebookLoginUser {
    email: String,
    #[serde(rename = "fbLoginToken")]
    login_token: String,
}

#[derive(Deserialize)]
struct AppleLoginResponse {
    user: AppleLoginUser,
}

#[derive(Deserialize)]
struct AppleLoginUser {
    token: String,
    sub: String,
    email: String,
    #[serde(default)]
    name: String,
}

/// Snapshot of the active profile's authentication state and avatar URL.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AuthSnapshot {
    /// Whether the active profile has an authenticated Stremio account.
    pub authenticated: bool,
    /// Authenticated user email address, or empty when signed out.
    pub email: String,
    /// Uppercase fallback avatar letter derived from the email address.
    pub avatar_letter: String,
    /// Profile avatar URL when configured.
    pub avatar_url: Option<String>,
}

/// UI-agnostic controller for Stremio account login, registration, OAuth, and guest mode.
#[derive(Clone)]
pub struct AuthController {
    runtime: Arc<Runtime<DesktopEnv, AppModel>>,
    ui: UiHandle,
    ui_state: Arc<AppUiState>,
    social_login_generation: Arc<AtomicUsize>,
    http_client: reqwest::Client,
}

impl_opaque_debug!(AuthController);

impl AuthController {
    #[must_use]
    pub fn new(
        runtime: Arc<Runtime<DesktopEnv, AppModel>>,
        ui: UiHandle,
        ui_state: Arc<AppUiState>,
    ) -> Self {
        Self {
            runtime,
            ui,
            ui_state,
            social_login_generation: Arc::new(AtomicUsize::new(0)),
            http_client: reqwest::Client::new(),
        }
    }

    /// Reads the current authentication state and cached avatar image for initial UI sync.
    #[must_use]
    pub fn current_snapshot(&self) -> (AuthSnapshot, Option<crate::ui::RgbaImage>) {
        let (email, avatar_url) = self
            .runtime
            .model()
            .ok()
            .and_then(|model| {
                model
                    .ctx
                    .profile
                    .auth
                    .as_ref()
                    .map(|auth| (auth.user.email.clone(), auth.user.avatar.clone()))
            })
            .unwrap_or_default();
        let authenticated = !email.is_empty();
        let avatar_letter = email
            .chars()
            .next()
            .map(|ch| ch.to_uppercase().to_string())
            .unwrap_or_default();
        let avatar_image = avatar_url
            .as_deref()
            .and_then(|raw| url::Url::parse(raw).ok())
            .and_then(|parsed| crate::image_cache::get_poster_image(Some(&parsed)));
        (
            AuthSnapshot {
                authenticated,
                email,
                avatar_letter,
                avatar_url,
            },
            avatar_image,
        )
    }

    pub fn submit_login(&self, email: &str, password: &str) {
        let email = email.trim();
        if !is_valid_email(email) {
            self.ui.emit(UiEvent::AuthError(
                "Please enter a valid email address".to_owned(),
            ));
            return;
        }
        if password.is_empty() {
            self.ui
                .emit(UiEvent::AuthError("Please enter your password".to_owned()));
            return;
        }
        let request = AuthRequest::Login {
            email: email.to_owned(),
            password: password.to_owned(),
            facebook: false,
        };
        if !self.ui_state.begin_auth(request.clone()) {
            self.ui.emit(UiEvent::AuthError(
                "A sign-in is already in progress or still finishing. Please wait before trying again."
                    .to_owned(),
            ));
            return;
        }
        self.ui_state.set_guest_mode(false);
        self.ui.emit(UiEvent::AuthLoading(true));
        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            rt.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::Authenticate(request)),
            });
        });
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "these values are independent consent checkboxes in the registration form"
    )]
    pub fn submit_register(
        &self,
        email: &str,
        password: &str,
        tos: bool,
        privacy: bool,
        marketing: bool,
    ) {
        let email = email.trim();
        if !is_valid_email(email) {
            self.ui.emit(UiEvent::AuthError(
                "Please enter a valid email address".to_owned(),
            ));
            return;
        }
        if password.is_empty() {
            self.ui.emit(UiEvent::AuthError(
                "Please enter a valid password".to_owned(),
            ));
            return;
        }
        if !tos {
            self.ui.emit(UiEvent::AuthError(
                "You must accept the Terms and Conditions".to_owned(),
            ));
            return;
        }
        if !privacy {
            self.ui.emit(UiEvent::AuthError(
                "You must accept the Privacy Policy".to_owned(),
            ));
            return;
        }
        let request = AuthRequest::Register {
            email: email.to_owned(),
            password: password.to_owned(),
            gdpr_consent: GDPRConsent {
                tos,
                privacy,
                marketing,
                from: Some("desktop".to_owned()),
            },
        };
        if !self.ui_state.begin_auth(request.clone()) {
            self.ui.emit(UiEvent::AuthError(
                "A sign-in is already in progress or still finishing. Please wait before trying again."
                    .to_owned(),
            ));
            return;
        }
        self.ui_state.set_guest_mode(false);
        self.ui.emit(UiEvent::AuthLoading(true));
        let rt = Arc::clone(&self.runtime);
        tokio::spawn(async move {
            rt.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::Authenticate(request)),
            });
        });
    }

    pub fn facebook_login(&self) {
        let attempt = self.social_login_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let state = uuid::Uuid::new_v4().simple().to_string();
        let login_url = format!("{STREMIO_URL}/login-fb/{state}");

        self.ui_state.set_guest_mode(false);
        let _ = self.ui_state.cancel_auth_attempt();
        self.ui.emit(UiEvent::AuthLoading(true));

        if let Err(error) = open::that(&login_url) {
            self.ui.emit(UiEvent::AuthError(format!(
                "Could not open Facebook login: {error}"
            )));
            return;
        }

        let runtime = Arc::clone(&self.runtime);
        let ui = self.ui.clone();
        let ui_state = Arc::clone(&self.ui_state);
        let http_client = self.http_client.clone();
        let social_login_generation = Arc::clone(&self.social_login_generation);
        tokio::spawn(async move {
            let credentials_url = format!("{STREMIO_URL}/login-fb-get-acc/{state}");
            for _ in 0..MAX_SOCIAL_LOGIN_TRIES {
                sleep(Duration::from_secs(1)).await;
                if social_login_generation.load(Ordering::SeqCst) != attempt {
                    return;
                }

                let response = match http_client.get(&credentials_url).send().await {
                    Ok(response) if response.status().is_success() => response,
                    _ => continue,
                };
                let Ok(response) = response.json::<FacebookLoginResponse>().await else {
                    continue;
                };

                if social_login_generation
                    .compare_exchange(attempt, attempt + 1, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return;
                }
                let request = AuthRequest::Login {
                    email: response.user.email,
                    password: response.user.login_token,
                    facebook: true,
                };
                if !ui_state.begin_auth(request.clone()) {
                    ui.emit(UiEvent::AuthError(
                        "A sign-in is already in progress or still finishing. Please wait before trying again."
                            .to_owned(),
                    ));
                    return;
                }
                runtime.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::Authenticate(request)),
                });
                return;
            }

            if social_login_generation.load(Ordering::SeqCst) == attempt {
                ui.emit(UiEvent::AuthError(
                    "Failed to authenticate with Facebook. Please try again.".to_owned(),
                ));
            }
        });
    }

    pub fn apple_login(&self) {
        let attempt = self.social_login_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let state = uuid::Uuid::new_v4().simple().to_string();
        let login_url = format!("{STREMIO_URL}/login-apple/{state}");

        self.ui_state.set_guest_mode(false);
        let _ = self.ui_state.cancel_auth_attempt();
        self.ui.emit(UiEvent::AuthLoading(true));

        if let Err(error) = open::that(&login_url) {
            self.ui.emit(UiEvent::AuthError(format!(
                "Could not open Apple login: {error}"
            )));
            return;
        }

        let runtime = Arc::clone(&self.runtime);
        let ui = self.ui.clone();
        let ui_state = Arc::clone(&self.ui_state);
        let http_client = self.http_client.clone();
        let social_login_generation = Arc::clone(&self.social_login_generation);
        tokio::spawn(async move {
            let credentials_url = format!("{STREMIO_URL}/login-apple-get-acc/{state}");
            for _ in 0..MAX_SOCIAL_LOGIN_TRIES {
                sleep(Duration::from_secs(2)).await;
                if social_login_generation.load(Ordering::SeqCst) != attempt {
                    return;
                }

                let response = match http_client.get(&credentials_url).send().await {
                    Ok(response) if response.status().is_success() => response,
                    _ => continue,
                };
                let Ok(response) = response.json::<AppleLoginResponse>().await else {
                    continue;
                };

                if social_login_generation
                    .compare_exchange(attempt, attempt + 1, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return;
                }
                let request = AuthRequest::Apple {
                    token: response.user.token,
                    sub: response.user.sub,
                    email: response.user.email,
                    name: response.user.name,
                };
                if !ui_state.begin_auth(request.clone()) {
                    ui.emit(UiEvent::AuthError(
                        "A sign-in is already in progress or still finishing. Please wait before trying again."
                            .to_owned(),
                    ));
                    return;
                }
                runtime.dispatch(RuntimeAction {
                    field: None,
                    action: Action::Ctx(ActionCtx::Authenticate(request)),
                });
                return;
            }

            if social_login_generation.load(Ordering::SeqCst) == attempt {
                ui.emit(UiEvent::AuthError(
                    "Failed to authenticate with Apple. Please try again.".to_owned(),
                ));
            }
        });
    }

    pub fn cancel_auth(&self) {
        self.social_login_generation.fetch_add(1, Ordering::SeqCst);
        let _ = self.ui_state.cancel_auth_attempt();
        self.ui.emit(UiEvent::AuthLoading(false));
        self.ui.emit(UiEvent::Loading(false));
    }

    pub fn request_password_reset(email: &str) {
        let email = email.trim();
        if !is_valid_email(email) {
            tracing::warn!(%email, "ignored password reset for an invalid email address");
            return;
        }
        let mut reset_url = match url::Url::parse(&format!("{STREMIO_URL}/reset-password/")) {
            Ok(url) => url,
            Err(error) => {
                tracing::error!(%error, "invalid Stremio password-reset base URL");
                return;
            }
        };
        if let Ok(mut path) = reset_url.path_segments_mut() {
            path.push(email);
        }
        if let Err(error) = open::that(reset_url.as_str()) {
            tracing::warn!(%error, "could not open the password-reset URL");
        }
    }

    pub fn logout(&self) {
        let rt = Arc::clone(&self.runtime);
        let ui = self.ui.clone();
        self.social_login_generation.fetch_add(1, Ordering::SeqCst);
        // The cancelled attempt's barrier stays held until the event loop
        // processes core's logout confirmation, so an identical retry
        // cannot be dispatched (and have its result discarded by core)
        // before the logout that invalidated the cancelled attempt. Core
        // does not abort the attempt's future on logout, so while an
        // attempt is still running the logout itself is deferred until
        // the attempt settles observably; dispatching it now would let
        // the old attempt's late result complete an identical retry.
        // Atomic cancel+register: a completion settling between a
        // separate cancel and registration would strand the deferred
        // flag and skip this logout entirely.
        let deferred = self.ui_state.cancel_auth_attempt_and_defer_logout();
        self.ui_state.set_guest_mode(false);
        if deferred {
            self.ui.emit(UiEvent::LoggedOut);
            return;
        }
        if self
            .ui_state
            .take_logout_dispatched_on_auth_settle(self.ui_state.profile_generation())
        {
            // The attempt settled successfully in the meantime and
            // its handler already dispatched the logout for the
            // currently selected account. A logout dispatched for
            // an earlier generation (e.g. while a cancelled login
            // settled, before another saved profile was installed)
            // never satisfies this sign-out.
            self.ui.emit(UiEvent::LoggedOut);
            return;
        }
        tokio::spawn(async move {
            rt.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::Logout),
            });
            ui.emit(UiEvent::LoggedOut);
        });
    }

    pub fn guest_login(&self) {
        self.social_login_generation.fetch_add(1, Ordering::SeqCst);
        let _ = self.ui_state.cancel_auth_attempt();
        self.ui_state.set_guest_mode(true);
        self.ui.emit(UiEvent::GuestLogin);
    }

    pub fn delete_account(&self, password: &str) {
        if password.is_empty() {
            self.ui.emit(UiEvent::CoreError(
                "Please enter your password to delete your account".to_owned(),
            ));
            return;
        }
        self.ui.emit(UiEvent::Loading(true));
        let rt = Arc::clone(&self.runtime);
        let password = password.to_owned();
        tokio::spawn(async move {
            rt.dispatch(RuntimeAction {
                field: None,
                action: Action::Ctx(ActionCtx::DeleteAccount(
                    stremio_core::types::profile::Password(password),
                )),
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use core_env::DesktopEnv;
    use stremio_core::{
        models::{ctx::Ctx, streaming_server::StreamingServer},
        runtime::Runtime,
        types::{
            content_settings::ContentSettingsBucket, events::DismissedEventsBucket,
            library::LibraryBucket, notifications::NotificationsBucket, profile::Profile,
            search_history::SearchHistoryBucket, server_urls::ServerUrlsBucket,
            stream_presets::StreamPresetsBucket, streams::StreamsBucket,
        },
    };

    use super::{AuthController, is_valid_email};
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

    struct AuthControllerFixture {
        controller: AuthController,
        events: Arc<Mutex<Vec<UiEvent>>>,
        ui_state: Arc<AppUiState>,
        _receiver: futures::channel::mpsc::Receiver<
            stremio_core::runtime::RuntimeEvent<DesktopEnv, AppModel>,
        >,
    }

    fn make_controller() -> AuthControllerFixture {
        let profile = Profile::default();
        let uid = profile.uid();
        let (streaming_server, _) = StreamingServer::new::<DesktopEnv>(&profile);
        let model = AppModel {
            ctx: Ctx::new(
                profile,
                LibraryBucket::new(uid.clone(), vec![]),
                StreamsBucket::new(uid.clone()),
                ContentSettingsBucket::new(uid.clone()),
                StreamPresetsBucket::new(uid.clone()),
                ServerUrlsBucket::new::<DesktopEnv>(uid.clone()),
                NotificationsBucket::new::<DesktopEnv>(uid.clone(), vec![]),
                SearchHistoryBucket::new(uid.clone()),
                DismissedEventsBucket::new(uid),
            ),
            auth_link: stremio_core::models::link::Link::default(),
            data_export: stremio_core::models::data_export::DataExport::default(),
            continue_watching_preview:
                stremio_core::models::continue_watching_preview::ContinueWatchingPreview::default(),
            board: stremio_core::models::catalogs_with_extra::CatalogsWithExtra::default(),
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
        let (runtime, receiver) = Runtime::<DesktopEnv, _>::new(model, vec![], 16);
        let events = Arc::new(Mutex::new(Vec::new()));
        let ui = UiHandle::new(RecordingSink(Arc::clone(&events)));
        let ui_state = Arc::new(AppUiState::new());
        let controller = AuthController::new(Arc::new(runtime), ui, Arc::clone(&ui_state));
        AuthControllerFixture {
            controller,
            events,
            ui_state,
            _receiver: receiver,
        }
    }

    #[test]
    fn validates_email_shape_before_authentication() {
        assert!(is_valid_email("viewer@example.com"));
        assert!(is_valid_email("viewer@localhost"));
        assert!(!is_valid_email("viewer"));
        assert!(!is_valid_email("@example.com"));
        assert!(!is_valid_email("viewer @example.com"));
    }

    #[test]
    fn rejects_invalid_login_and_register_inputs_via_auth_error() {
        let AuthControllerFixture {
            controller, events, ..
        } = make_controller();
        controller.submit_login("invalid-email", "secret");
        controller.submit_login("viewer@example.com", "");
        controller.submit_register("viewer@example.com", "secret", false, true, false);
        controller.submit_register("viewer@example.com", "secret", true, false, false);

        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(recorded.len(), 4);
        assert!(
            recorded
                .iter()
                .all(|event| matches!(event, UiEvent::AuthError(_)))
        );
    }

    #[test]
    fn cancel_and_guest_update_guest_state() {
        let AuthControllerFixture {
            controller,
            events,
            ui_state,
            ..
        } = make_controller();
        controller.cancel_auth();

        controller.guest_login();
        assert!(ui_state.guest_mode());

        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(matches!(recorded[0], UiEvent::AuthLoading(false)));
        assert!(matches!(recorded[1], UiEvent::Loading(false)));
        assert!(matches!(recorded[2], UiEvent::GuestLogin));
    }

    #[tokio::test]
    async fn pending_auth_is_bound_to_the_submitted_credentials() {
        use stremio_core::types::api::AuthRequest;

        let AuthControllerFixture {
            controller,
            ui_state,
            ..
        } = make_controller();
        controller.submit_login("viewer@example.com", "secret");

        let matching = AuthRequest::Login {
            email: "viewer@example.com".to_owned(),
            password: "secret".to_owned(),
            facebook: false,
        };
        assert_eq!(
            ui_state.take_auth_completion(&matching),
            crate::ui_state::AuthCompletion::Active
        );
        assert_eq!(
            ui_state.take_auth_completion(&matching),
            crate::ui_state::AuthCompletion::Stale
        );
    }

    #[tokio::test]
    async fn cancel_auth_invalidates_pending_completion() {
        use stremio_core::types::api::AuthRequest;

        let AuthControllerFixture {
            controller,
            ui_state,
            ..
        } = make_controller();
        controller.submit_login("viewer@example.com", "secret");
        controller.cancel_auth();

        let matching = AuthRequest::Login {
            email: "viewer@example.com".to_owned(),
            password: "secret".to_owned(),
            facebook: false,
        };
        assert_eq!(
            ui_state.take_auth_completion(&matching),
            crate::ui_state::AuthCompletion::Cancelled
        );
    }

    #[tokio::test]
    async fn logout_releases_cancelled_auth_for_a_later_sign_in() {
        use stremio_core::types::api::AuthRequest;

        let AuthControllerFixture {
            controller,
            events,
            ui_state,
            _receiver,
        } = make_controller();
        controller.submit_login("viewer@example.com", "secret");
        controller.logout();

        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            loop {
                if events
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .any(|event| matches!(event, UiEvent::LoggedOut))
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("logout action should finish");

        let matching = AuthRequest::Login {
            email: "viewer@example.com".to_owned(),
            password: "secret".to_owned(),
            facebook: false,
        };
        // Dispatching the logout alone does not release the barrier; the
        // event loop retires the cancelled attempt on core's logout
        // confirmation (simulated here), after which a retry may begin.
        assert!(ui_state.has_cancelled_auth());
        assert!(!ui_state.begin_auth(matching.clone()));
        ui_state.retire_cancelled_auth();
        assert!(!ui_state.has_cancelled_auth());
        assert!(ui_state.begin_auth(matching));
    }

    #[test]
    fn delete_account_rejects_empty_password() {
        let AuthControllerFixture {
            controller, events, ..
        } = make_controller();
        controller.delete_account("");

        let recorded = events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(recorded.len(), 1);
        assert!(matches!(recorded[0], UiEvent::CoreError(_)));
    }
}
