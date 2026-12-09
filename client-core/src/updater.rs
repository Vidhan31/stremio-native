use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use anyhow::{Context, Result, bail};
#[cfg(target_os = "windows")]
use self_update::backends::github::Update;
use self_update::{backends::github::ReleaseList, update::Release};
use tokio::task::JoinHandle;

use crate::ui::{
    UiEvent, UiHandle, UpdateActionKind, UpdateAvailableView, UpdateDialogStatus,
    UpdateSettingsState, UpdateSettingsView,
};

const REPOSITORY_OWNER: &str = "perpetus";
const REPOSITORY_NAME: &str = "stremio-native";
#[cfg(target_os = "windows")]
const WINDOWS_ASSET_IDENTIFIER: &str = "stremio-native";
#[cfg(target_os = "windows")]
const WINDOWS_INSTALLER_NAME: &str = "stremio-installer";

#[derive(Clone)]
struct AvailableUpdate {
    release: Release,
    can_install: bool,
}

#[derive(Clone, Copy)]
enum CheckKind {
    Automatic,
    Manual,
}

struct Updater {
    available: RwLock<Option<AvailableUpdate>>,
    busy: Arc<AtomicBool>,
    installer_request: InstallerRequest,
}

struct BusyGuard(Arc<AtomicBool>);

pub struct InstallerRequest(mpsc::SyncSender<PathBuf>);

pub struct InstallerLauncher(mpsc::Receiver<PathBuf>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct ScheduledCheckGuard(Mutex<Option<JoinHandle<()>>>);

impl ScheduledCheckGuard {
    fn abort(&self) {
        if let Some(handle) = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            handle.abort();
        }
    }
}

impl Drop for ScheduledCheckGuard {
    fn drop(&mut self) {
        self.abort();
    }
}

#[derive(Clone)]
pub struct UpdaterHandle {
    updater: Arc<Updater>,
    ui: UiHandle,
    scheduled_check: Arc<ScheduledCheckGuard>,
}

impl_opaque_debug!(InstallerRequest, InstallerLauncher, UpdaterHandle);

impl InstallerRequest {
    fn queue(&self, installer: PathBuf) -> Result<()> {
        self.0
            .try_send(installer)
            .context("failed to queue the staged installer for shutdown")
    }
}

impl InstallerLauncher {
    fn take_pending(self) -> Option<PathBuf> {
        self.0.try_recv().ok()
    }

    pub fn launch_pending(self) -> Result<()> {
        let Some(installer) = self.take_pending() else {
            return Ok(());
        };

        tracing::info!(
            path = %installer.display(),
            "launching staged application installer after shutdown"
        );
        launch_installer(&installer)
    }
}

impl UpdaterHandle {
    pub fn trigger_action(&self) {
        let updater = Arc::clone(&self.updater);
        let ui = self.ui.clone();
        tokio::spawn(async move {
            if let Some(update) = updater.available_update() {
                project_available_update(&ui, &update);
            } else {
                updater.check(&ui, CheckKind::Manual).await;
            }
        });
    }

    pub fn install(&self) {
        let updater = Arc::clone(&self.updater);
        let ui = self.ui.clone();
        tokio::spawn(async move {
            updater.install(&ui).await;
        });
    }

    pub fn dismiss(&self) {
        self.ui.emit(UiEvent::UpdateDialogClosed);
    }

    pub fn shutdown(&self) {
        self.scheduled_check.abort();
    }
}

pub fn installer_handoff() -> (InstallerRequest, InstallerLauncher) {
    let (sender, receiver) = mpsc::sync_channel(1);
    (InstallerRequest(sender), InstallerLauncher(receiver))
}

pub fn setup(ui: UiHandle, installer_request: InstallerRequest) -> UpdaterHandle {
    project_settings(
        &ui,
        UpdateSettingsState::Current,
        env!("CARGO_PKG_VERSION"),
        UpdateActionKind::CheckNow,
        true,
    );

    let updater = Arc::new(Updater {
        available: RwLock::new(None),
        busy: Arc::new(AtomicBool::new(false)),
        installer_request,
    });

    let scheduled_updater = Arc::clone(&updater);
    let scheduled_ui = ui.clone();
    let scheduled_check = tokio::spawn(async move {
        // Avoid adding network work to first paint and stream-server startup.
        tokio::time::sleep(Duration::from_secs(20)).await;
        scheduled_updater
            .check(&scheduled_ui, CheckKind::Automatic)
            .await;
    });

    UpdaterHandle {
        updater,
        ui,
        scheduled_check: Arc::new(ScheduledCheckGuard(Mutex::new(Some(scheduled_check)))),
    }
}

impl Updater {
    fn try_begin(&self) -> Option<BusyGuard> {
        self.busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| BusyGuard(Arc::clone(&self.busy)))
    }

    fn available_update(&self) -> Option<AvailableUpdate> {
        self.available
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn set_available(&self, update: Option<AvailableUpdate>) {
        *self
            .available
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = update;
    }

    async fn check(&self, ui: &UiHandle, kind: CheckKind) {
        let Some(_busy) = self.try_begin() else {
            return;
        };

        project_settings(
            ui,
            UpdateSettingsState::Checking,
            "",
            UpdateActionKind::Checking,
            false,
        );

        let result = tokio::task::spawn_blocking(fetch_latest_stable)
            .await
            .context("update-check task failed")
            .and_then(|result| result);

        match result {
            Ok(Some(update)) => {
                tracing::info!(
                    version = %update.release.version(),
                    can_install = update.can_install,
                    "GitHub application update is available"
                );
                self.set_available(Some(update.clone()));
                project_settings(
                    ui,
                    UpdateSettingsState::Available,
                    display_version(update.release.version()),
                    UpdateActionKind::ViewUpdate,
                    true,
                );
                project_available_update(ui, &update);
            }
            Ok(None) => {
                self.set_available(None);
                project_settings(
                    ui,
                    UpdateSettingsState::UpToDate,
                    env!("CARGO_PKG_VERSION"),
                    UpdateActionKind::CheckAgain,
                    true,
                );
            }
            Err(error) => {
                tracing::warn!(%error, "GitHub application update check failed");
                let state = match kind {
                    CheckKind::Automatic => UpdateSettingsState::Current,
                    CheckKind::Manual => UpdateSettingsState::Failed,
                };
                project_settings(
                    ui,
                    state,
                    env!("CARGO_PKG_VERSION"),
                    UpdateActionKind::CheckAgain,
                    true,
                );
            }
        }
    }

    async fn install(&self, ui: &UiHandle) {
        let Some(_busy) = self.try_begin() else {
            return;
        };
        let Some(update) = self.available_update() else {
            return;
        };

        if !update.can_install {
            let version = update.release.version().to_owned();
            let result = tokio::task::spawn_blocking(move || {
                open::that(release_page_url(&version))
                    .context("failed to open the GitHub release page")
            })
            .await
            .context("release-page task failed")
            .and_then(|result| result);
            if let Err(error) = result {
                tracing::warn!(%error, "failed to open GitHub release page");
                project_install_error(ui, UpdateDialogStatus::OpenReleaseFailed);
            } else {
                close_update_dialog(ui);
            }
            return;
        }

        project_installing(ui, update.release.version());
        let version = update.release.version().to_owned();
        let result = tokio::task::spawn_blocking(move || stage_installer(&version))
            .await
            .context("updater task failed")
            .and_then(|result| result)
            .and_then(|installer| self.installer_request.queue(installer));

        match result {
            Ok(()) => {
                tracing::info!(
                    version = %update.release.version(),
                    "application installer staged; shutting down before launch"
                );
                ui.quit();
            }
            Err(error) => {
                tracing::error!(%error, "application update failed");
                project_install_error(ui, UpdateDialogStatus::InstallFailed);
            }
        }
    }
}

fn fetch_latest_stable() -> Result<Option<AvailableUpdate>> {
    let releases = ReleaseList::configure()
        .repo_owner(REPOSITORY_OWNER)
        .repo_name(REPOSITORY_NAME)
        .build()
        .context("invalid GitHub release configuration")?
        .fetch()
        .context("failed to fetch GitHub releases")?;

    let release = latest_stable_release(releases, env!("CARGO_PKG_VERSION"));

    Ok(release.map(|release| AvailableUpdate {
        can_install: has_native_installer(&release),
        release,
    }))
}

fn latest_stable_release(
    releases: impl IntoIterator<Item = Release>,
    current_version: &str,
) -> Option<Release> {
    releases
        .into_iter()
        .filter(|release| {
            is_stable(release.version())
                && self_update::version::bump_is_greater(current_version, release.version())
                    .unwrap_or(false)
        })
        .reduce(|latest, candidate| {
            if self_update::version::bump_is_greater(latest.version(), candidate.version())
                .unwrap_or(false)
            {
                candidate
            } else {
                latest
            }
        })
}

fn is_stable(version: &str) -> bool {
    !version.trim().trim_start_matches(['v', 'V']).contains('-')
}

#[cfg(target_os = "windows")]
fn has_native_installer(release: &Release) -> bool {
    release
        .asset_for(self_update::get_target(), Some(WINDOWS_ASSET_IDENTIFIER))
        .is_some()
}

#[cfg(not(target_os = "windows"))]
fn has_native_installer(_release: &Release) -> bool {
    false
}

#[cfg(target_os = "windows")]
fn stage_installer(version: &str) -> Result<PathBuf> {
    let update_dir = crate::paths::get().updates().join(display_version(version));
    std::fs::create_dir_all(&update_dir)
        .with_context(|| format!("failed to create {}", update_dir.display()))?;
    let installer = update_dir.join("stremio-installer.exe");
    if installer.exists() {
        std::fs::remove_file(&installer)
            .with_context(|| format!("failed to remove stale {}", installer.display()))?;
    }
    let release_tag = canonical_release_tag(version);

    let status = Update::configure()
        .repo_owner(REPOSITORY_OWNER)
        .repo_name(REPOSITORY_NAME)
        .target(self_update::get_target())
        .identifier(WINDOWS_ASSET_IDENTIFIER)
        .target_version_tag(&release_tag)
        .current_version(env!("CARGO_PKG_VERSION"))
        .bin_name(WINDOWS_INSTALLER_NAME)
        .bin_path_in_archive("stremio-installer.exe")
        .bin_install_path(&installer)
        .show_download_progress(false)
        .show_output(false)
        .no_confirm(true)
        .build()
        .context("invalid GitHub updater configuration")?
        .update()
        .context("self_update failed to stage the installer")?;

    if !status.updated() && !installer.is_file() {
        bail!("self_update did not stage the installer");
    }

    Ok(installer)
}

#[cfg(target_os = "windows")]
fn launch_installer(installer: &std::path::Path) -> Result<()> {
    std::process::Command::new(installer)
        .args([
            "/SP-",
            "/SILENT",
            "/SUPPRESSMSGBOXES",
            "/CLOSEAPPLICATIONS",
            "/RESTARTAPPLICATIONS",
            "/LOG",
        ])
        .spawn()
        .with_context(|| format!("failed to launch {}", installer.display()))?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn stage_installer(_version: &str) -> Result<PathBuf> {
    bail!("automatic installation is not available on this platform")
}

#[cfg(not(target_os = "windows"))]
fn launch_installer(_installer: &std::path::Path) -> Result<()> {
    bail!("automatic installation is not available on this platform")
}

fn display_version(version: &str) -> &str {
    version.trim().trim_start_matches(['v', 'V'])
}

fn canonical_release_tag(version: &str) -> String {
    format!("v{}", display_version(version))
}

fn release_page_url(version: &str) -> String {
    let tag = canonical_release_tag(version);
    format!(
        "https://github.com/{REPOSITORY_OWNER}/{REPOSITORY_NAME}/releases/tag/{}",
        percent_encoding::utf8_percent_encode(&tag, percent_encoding::NON_ALPHANUMERIC)
    )
}

fn release_notes_text(release: &Release) -> String {
    let notes = release
        .body()
        .map(str::trim)
        .filter(|notes| !notes.is_empty())
        .unwrap_or("This update includes fixes and improvements.");

    let mut chars = notes.chars();
    let shortened = chars.by_ref().take(6_000).collect::<String>();
    if chars.next().is_some() {
        format!("{shortened}\n\n…")
    } else {
        shortened
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "enabled is forwarded directly to the frontend update-settings view"
)]
fn project_settings(
    ui: &UiHandle,
    state: UpdateSettingsState,
    version: &str,
    action: UpdateActionKind,
    enabled: bool,
) {
    ui.emit(UiEvent::UpdateSettingsChanged(UpdateSettingsView {
        state,
        version: version.to_owned(),
        action,
        enabled,
    }));
}

fn project_available_update(ui: &UiHandle, update: &AvailableUpdate) {
    ui.emit(UiEvent::UpdateDialogAvailable(UpdateAvailableView {
        version: display_version(update.release.version()).to_owned(),
        notes_markdown: release_notes_text(&update.release),
        can_install: update.can_install,
    }));
}

fn project_installing(ui: &UiHandle, version: &str) {
    ui.emit(UiEvent::UpdateDialogInstalling {
        version: display_version(version).to_owned(),
    });
}

fn project_install_error(ui: &UiHandle, status: UpdateDialogStatus) {
    ui.emit(UiEvent::UpdateDialogError(status));
}

fn close_update_dialog(ui: &UiHandle) {
    ui.emit(UiEvent::UpdateDialogClosed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_release_filter_rejects_prereleases() {
        assert!(is_stable("v1.2.3"));
        assert!(!is_stable("v1.2.3-beta.1"));
    }

    #[test]
    fn latest_stable_release_is_selected_independently_of_api_order() {
        let releases = ["1.1.0", "1.3.0-beta.1", "1.2.0"]
            .into_iter()
            .map(|version| {
                Release::builder()
                    .version(version)
                    .build()
                    .expect("test release has a valid version")
            });

        let release = latest_stable_release(releases, "1.0.0").expect("new release");
        assert_eq!(release.version(), "1.2.0");
    }

    #[test]
    fn release_urls_and_api_lookups_use_the_versioned_tag() {
        assert_eq!(canonical_release_tag("1.2.3"), "v1.2.3");
        assert_eq!(canonical_release_tag("v1.2.3"), "v1.2.3");
        assert!(release_page_url("1.2.3").ends_with("/v1%2E2%2E3"));
    }

    #[test]
    fn updater_targets_the_published_repository() {
        assert_eq!(REPOSITORY_OWNER, "perpetus");
        assert_eq!(REPOSITORY_NAME, "stremio-native");
    }

    #[test]
    fn release_notes_are_bounded() {
        let release = Release::builder()
            .version("1.0.0")
            .body("x".repeat(7_000))
            .build()
            .expect("test release with body");
        assert!(release_notes_text(&release).chars().count() < 6_010);
    }

    #[test]
    fn installer_handoff_preserves_the_staged_path() {
        let (request, launcher) = installer_handoff();
        request
            .queue(PathBuf::from("stremio-installer.exe"))
            .unwrap();

        assert_eq!(
            launcher.take_pending(),
            Some(PathBuf::from("stremio-installer.exe"))
        );
    }
}
