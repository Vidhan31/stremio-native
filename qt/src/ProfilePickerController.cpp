#include "ProfilePickerController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>
#include <QCoreApplication>
#include <QDateTime>
#include <QEvent>
#include <QGuiApplication>

#include <utility>

namespace {

constexpr qint64 kActivityForwardIntervalMs = 60'000;
constexpr qint64 kMouseMoveActivityIntervalMs = 1'000;
constexpr int kIdleCheckIntervalMs = 15'000;

} // namespace

namespace stremio::qt {

ProfilePickerController::ProfilePickerController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_profilesModel(new ProfileListModel(this)) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::cloudProfilesUpdated, this, &ProfilePickerController::handleProfilesUpdated);
        connect(m_bridge, &BridgeClient::profilePickerStateUpdated, this, &ProfilePickerController::handlePickerState);
        connect(m_bridge, &BridgeClient::profileManagerMessageReceived, this,
                &ProfilePickerController::handleManagerMessage);
        connect(m_bridge, &BridgeClient::profileManagerOperationCompleted, this,
                &ProfilePickerController::handleManagerCompleted);
        connect(m_bridge, &BridgeClient::loggedOut, this, &ProfilePickerController::handleLoggedOut);
        m_bridge->replayProfilesState();
    }
    m_idleTimer.start();
    m_mouseMoveTimer.start();
    m_expiryTimer.setInterval(kIdleCheckIntervalMs);
    connect(&m_expiryTimer, &QTimer::timeout, this, [this]() { evaluateIdleLock(); });
    m_expiryTimer.start();
    m_activityForwardTimer.setSingleShot(true);
    connect(&m_activityForwardTimer, &QTimer::timeout, this,
            [this]() { forwardActivityIfDue(m_lastActivityEpochMs, true); });
    if (QCoreApplication* app = QCoreApplication::instance()) {
        app->installEventFilter(this);
    }
}

ProfilePickerController::~ProfilePickerController() {
    if (QCoreApplication* app = QCoreApplication::instance()) {
        app->removeEventFilter(this);
    }
}

ProfilePickerController* ProfilePickerController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<ProfilePickerController>(qmlEngine, jsEngine);
}

bool ProfilePickerController::open() const {
    return m_open;
}

QString ProfilePickerController::errorMessage() const {
    return m_errorMessage;
}

QString ProfilePickerController::managerMessage() const {
    return m_managerMessage;
}

bool ProfilePickerController::managerIsSuccess() const {
    return m_managerIsSuccess;
}

bool ProfilePickerController::managerIsWarning() const {
    return m_managerIsWarning;
}

quint64 ProfilePickerController::managerMessageOperationId() const {
    return m_managerMessageOperationId;
}

quint64 ProfilePickerController::lastSubmittedOperationId() const {
    return m_lastSubmittedOperationId;
}

quint64 ProfilePickerController::completedOperationId() const {
    return m_completedManagerOperationId;
}

QString ProfilePickerController::selectedProfileId() const {
    return m_selectedProfileId;
}

QString ProfilePickerController::selectedProfileName() const {
    return m_selectedProfileName;
}

QString ProfilePickerController::activeProfileName() const {
    return m_selectedProfileName;
}

QString ProfilePickerController::activeProfileGravatar() const {
    return m_activeProfileGravatar;
}

bool ProfilePickerController::loading() const {
    return m_loading;
}

void ProfilePickerController::setLoading(bool loading) {
    if (m_loading == loading) {
        return;
    }
    m_loading = loading;
    emit stateChanged();
}

bool ProfilePickerController::isMasterAccount() const {
    return m_isMasterAccount;
}

bool ProfilePickerController::canManageProfiles() const {
    return m_canManageProfiles;
}

quint32 ProfilePickerController::maxProfiles() const {
    return m_maxProfiles;
}

QString ProfilePickerController::activeProfileId() const {
    return m_selectedProfileId;
}

bool ProfilePickerController::addonsLocked() const {
    return m_addonsLocked;
}

bool ProfilePickerController::canManageAddons() const {
    return m_canManageAddons;
}

bool ProfilePickerController::locked() const {
    return m_locked;
}

quint32 ProfilePickerController::profileLockTimeoutMs() const {
    return m_profileLockTimeoutMs;
}

bool ProfilePickerController::canEditProfileLockTimeout() const {
    return m_canEditProfileLockTimeout;
}

bool ProfilePickerController::idleLockEligible() const {
    return m_idleLockEligible;
}

bool ProfilePickerController::canLockProfile() const {
    return m_profileCount > 1 || m_anyProfileHasPin;
}

QStringList ProfilePickerController::autoLockLabels() const {
    return m_autoLockLabels;
}

ProfileListModel* ProfilePickerController::profiles() const {
    return m_profilesModel;
}

void ProfilePickerController::openPicker() {
    if (m_bridge.isNull()) {
        return;
    }
    clearError();
    clearManagerMessage();
    m_bridge->withActiveSession([](const auto& session) { session.open_profiles_manager(); });
}

void ProfilePickerController::closePicker() {
    if (m_locked) {
        return;
    }
    if (m_bridge.isNull()) {
        clearPendingManagerOperation();
        setLoading(false);
        if (m_open) {
            m_open = false;
            emit stateChanged();
        }
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.close_profiles_manager(); });
    // Closing the picker retires the Rust-side manager operation
    // claim (close_profiles_manager consumes it); clear the Qt
    // pending mutation ID to match. Completion handling while the
    // picker stays open is unchanged.
    clearPendingManagerOperation();
    setLoading(false);
}

void ProfilePickerController::selectProfile(const QString& profileId, const QString& pin) {
    if (m_bridge.isNull()) {
        return;
    }
    if (!m_errorMessage.isEmpty()) {
        m_errorMessage.clear();
        emit stateChanged();
    }
    setLoading(true);
    const QByteArray idUtf8 = profileId.toUtf8();
    const QByteArray pinUtf8 = pin.toUtf8();
    if (!m_bridge->withSession([&idUtf8, &pinUtf8](const auto& session) {
            session.select_profile(toRustStr(idUtf8), toRustStr(pinUtf8));
        })) {
        setLoading(false);
    }
}

void ProfilePickerController::selectProfileForEdit(const QString& profileId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = profileId.toUtf8();
    m_bridge->withSession([&idUtf8](const auto& session) { session.select_profile_for_edit(toRustStr(idUtf8)); });
}

void ProfilePickerController::createProfile(const QString& name, bool cloneAddons, const QString& pin,
                                            bool canManageAddons, int avatar, const QString& gravatarHash) {
    const quint64 operationId = beginManagerOperation();
    if (operationId == 0) {
        return;
    }
    clearManagerMessage();
    setLoading(true);
    const QByteArray nameUtf8 = name.toUtf8();
    const QByteArray pinUtf8 = pin.toUtf8();
    const QByteArray gravatarUtf8 = gravatarHash.toUtf8();
    if (!m_bridge->withActiveSession([&](const auto& session) {
            session.create_profile(toRustStr(nameUtf8), cloneAddons, toRustStr(pinUtf8), canManageAddons, avatar,
                                   toRustStr(gravatarUtf8));
        })) {
        clearPendingManagerOperation();
        setLoading(false);
    }
}

void ProfilePickerController::updateProfile(const QString& profileId, const QString& name, const QString& pin,
                                            bool removePin, bool canManageAddons, int avatar,
                                            const QString& gravatarHash) {
    const quint64 operationId = beginManagerOperation();
    if (operationId == 0) {
        return;
    }
    clearManagerMessage();
    setLoading(true);
    const QByteArray idUtf8 = profileId.toUtf8();
    const QByteArray nameUtf8 = name.toUtf8();
    const QByteArray pinUtf8 = pin.toUtf8();
    const QByteArray gravatarUtf8 = gravatarHash.toUtf8();
    if (!m_bridge->withActiveSession([&](const auto& session) {
            session.update_profile(toRustStr(idUtf8), toRustStr(nameUtf8), toRustStr(pinUtf8), removePin,
                                   canManageAddons, avatar, toRustStr(gravatarUtf8));
        })) {
        clearPendingManagerOperation();
        setLoading(false);
    }
}

void ProfilePickerController::deleteProfile(const QString& profileId) {
    const quint64 operationId = beginManagerOperation();
    if (operationId == 0) {
        return;
    }
    clearManagerMessage();
    setLoading(true);
    const QByteArray idUtf8 = profileId.toUtf8();
    if (!m_bridge->withActiveSession([&](const auto& session) { session.delete_profile(toRustStr(idUtf8)); })) {
        clearPendingManagerOperation();
        setLoading(false);
    }
}

void ProfilePickerController::clearError() {
    if (!m_errorMessage.isEmpty()) {
        m_errorMessage.clear();
        emit stateChanged();
    }
}

void ProfilePickerController::clearManagerMessage() {
    if (!m_managerMessage.isEmpty() || m_managerIsSuccess || m_managerIsWarning || m_managerMessageOperationId != 0) {
        m_managerMessage.clear();
        m_managerIsSuccess = false;
        m_managerIsWarning = false;
        m_managerMessageOperationId = 0;
        emit managerMessageChanged();
    }
}

void ProfilePickerController::setProfileLockTimeoutMs(quint32 timeoutMs) {
    if (m_locked || m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([timeoutMs](const auto& session) { session.set_profile_lock_timeout(timeoutMs); });
}

void ProfilePickerController::lockProfile() {
    if (m_locked || !canLockProfile() || m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.lock_profile(); });
}

void ProfilePickerController::setPlaybackActive(bool active) {
    m_playbackActive = active;
    if (active) {
        noteUserActivity();
    }
}

void ProfilePickerController::flushPendingActivity() {
    if (m_locked || m_lastActivityEpochMs <= m_lastForwardedActivityMs) {
        return;
    }
    forwardActivityIfDue(m_lastActivityEpochMs, true);
}

bool ProfilePickerController::evaluateIdleLock() {
    if (m_locked || m_open || !m_idleLockEligible || m_profileLockTimeoutMs == 0) {
        return false;
    }
    if (m_playbackActive) {
        // Watching never locks: playback counts as activity.
        noteUserActivity();
        return false;
    }
    const qint64 nowMs = QDateTime::currentMSecsSinceEpoch();
    const qint64 timeoutMs = m_profileLockTimeoutMs;
    const bool monotonicExpired = m_idleTimer.isValid() && m_idleTimer.elapsed() >= timeoutMs;
    const bool wallExpired = m_lastActivityEpochMs > 0 && nowMs - m_lastActivityEpochMs >= timeoutMs;
    if (!monotonicExpired && !wallExpired) {
        return false;
    }
    lockProfile();
    return true;
}

bool ProfilePickerController::eventFilter(QObject* watched, QEvent* event) {
    switch (event->type()) {
        case QEvent::KeyPress:
        case QEvent::MouseButtonPress:
        case QEvent::Wheel:
        case QEvent::TouchBegin:
        case QEvent::TabletPress:
            noteUserActivity();
            break;
        case QEvent::MouseMove:
            if (m_mouseMoveTimer.elapsed() >= kMouseMoveActivityIntervalMs) {
                m_mouseMoveTimer.restart();
                noteUserActivity();
            }
            break;
        case QEvent::ApplicationStateChange:
            if (QGuiApplication::applicationState() == Qt::ApplicationActive) {
                evaluateIdleLock();
            }
            break;
        case QEvent::WindowActivate:
            evaluateIdleLock();
            break;
        default:
            break;
    }
    return QObject::eventFilter(watched, event);
}

void ProfilePickerController::noteUserActivity() {
    if (m_locked) {
        return;
    }
    m_idleTimer.restart();
    m_lastActivityEpochMs = QDateTime::currentMSecsSinceEpoch();
    forwardActivityIfDue(m_lastActivityEpochMs, false);
}

void ProfilePickerController::forwardActivityIfDue(qint64 nowMs, bool force) {
    if (m_bridge.isNull() || m_locked) {
        return;
    }
    if (!force && m_lastForwardedActivityMs > 0 && nowMs - m_lastForwardedActivityMs < kActivityForwardIntervalMs) {
        // Throttled: arm one trailing timer for the rest of the interval
        // so the latest activity still reaches Rust instead of leaving
        // snapshots with a timestamp up to one interval stale. Further
        // throttled calls keep the armed deadline; the timeout forwards
        // whatever m_lastActivityEpochMs then holds.
        if (!m_activityForwardTimer.isActive()) {
            m_activityForwardTimer.start(kActivityForwardIntervalMs - (nowMs - m_lastForwardedActivityMs));
        }
        return;
    }
    m_activityForwardTimer.stop();
    m_lastForwardedActivityMs = nowMs;
    m_bridge->withActiveSession([nowMs, force](const auto& session) { session.record_profile_activity(nowMs, force); });
}

quint64 ProfilePickerController::beginManagerOperation() {
    if (m_bridge.isNull() || m_pendingManagerOperationId != 0) {
        m_lastSubmittedOperationId = 0;
        emit managerOperationChanged();
        return 0;
    }
    ++m_nextManagerOperationId;
    if (m_nextManagerOperationId == 0) {
        ++m_nextManagerOperationId;
    }
    m_pendingManagerOperationId = m_nextManagerOperationId;
    m_lastSubmittedOperationId = m_pendingManagerOperationId;
    emit managerOperationChanged();
    return m_pendingManagerOperationId;
}

void ProfilePickerController::clearPendingManagerOperation() {
    m_pendingManagerOperationId = 0;
    m_lastSubmittedOperationId = 0;
    emit managerOperationChanged();
}

void ProfilePickerController::handleProfilesUpdated(const CloudProfilesState& state) {
    m_profilesModel->setProfiles(state.profiles);
    m_isMasterAccount = state.isMasterAccount;
    m_canManageProfiles = state.canManageProfiles;
    m_maxProfiles = state.maxProfiles;
    m_addonsLocked = state.addonsLocked;
    m_canManageAddons = state.canManageAddons;
    m_profileLockTimeoutMs = state.profileLockTimeoutMs;
    m_canEditProfileLockTimeout = state.canEditProfileLockTimeout;
    m_idleLockEligible = state.idleLockEligible;
    m_profileCount = static_cast<int>(state.profiles.size());
    m_anyProfileHasPin = false;
    m_selectedProfileId = state.activeProfileId;
    m_selectedProfileName.clear();
    m_activeProfileGravatar.clear();
    for (const auto& entry : state.profiles) {
        m_anyProfileHasPin = m_anyProfileHasPin || entry.hasPin;
        if (entry.id == m_selectedProfileId) {
            m_selectedProfileName = entry.name;
            m_activeProfileGravatar = entry.gravatar;
        }
    }
    // Seed the idle clocks from the persisted timestamp (the wall-clock
    // delta also catches sleep/wake gaps the monotonic timer cannot).
    if (state.profileLockLastActivityMs > m_lastActivityEpochMs) {
        m_lastActivityEpochMs = state.profileLockLastActivityMs;
        m_idleTimer.restart();
    }
    // Preset labels plus a truthful custom entry when another device
    // stored a non-preset timeout. Built here so the QML combo model is
    // a plain QStringList property (keeps every binding AOT-compiled).
    m_autoLockLabels = {tr("Never"), tr("5 minutes"), tr("15 minutes"), tr("30 minutes"), tr("1 hour"), tr("4 hours")};
    if (m_profileLockTimeoutMs > 0 && m_profileLockTimeoutMs != 300'000 && m_profileLockTimeoutMs != 900'000 &&
        m_profileLockTimeoutMs != 1'800'000 && m_profileLockTimeoutMs != 3'600'000 &&
        m_profileLockTimeoutMs != 14'400'000) {
        const QString minutesText = m_profileLockTimeoutMs % 60'000 == 0
                                        ? QString::number(m_profileLockTimeoutMs / 60'000)
                                        : QString::number(m_profileLockTimeoutMs / 60'000.0, 'f', 1);
        m_autoLockLabels.append(tr("%1 min").arg(minutesText));
    }
    emit profilesChanged();
    // A snapshot can arrive for many reasons; it settles the spinner
    // but must not retire a pending manager operation. Only the
    // operation's own completion (or error) clears that below.
    setLoading(false);
}

void ProfilePickerController::handleLoggedOut() {
    const bool wasOpen = m_open;
    const bool wasLocked = m_locked;
    const bool hadError = !m_errorMessage.isEmpty();
    m_open = false;
    m_locked = false;
    m_errorMessage.clear();
    m_lastActivityEpochMs = 0;
    m_lastForwardedActivityMs = 0;
    m_activityForwardTimer.stop();
    m_playbackActive = false;
    m_idleTimer.restart();
    // Drop the signed-in account's profile state so canLockProfile()
    // and the selected-profile labels cannot report stale profiles
    // while signed out (a later snapshot is Rust-gated the same way).
    m_profilesModel->setProfiles({});
    m_profileCount = 0;
    m_anyProfileHasPin = false;
    m_selectedProfileId.clear();
    m_selectedProfileName.clear();
    m_activeProfileGravatar.clear();
    m_isMasterAccount = false;
    m_canManageProfiles = false;
    m_idleLockEligible = false;
    m_canEditProfileLockTimeout = false;
    clearPendingManagerOperation();
    setLoading(false);
    emit profilesChanged();
    if (wasOpen || wasLocked || hadError) {
        emit stateChanged();
    }
}

void ProfilePickerController::handlePickerState(bool open, bool locked, const QString& error) {
    const bool wasLocked = m_locked;
    if (m_open == open && m_locked == locked && m_errorMessage == error) {
        return;
    }
    m_open = open;
    m_locked = locked;
    m_errorMessage = error;
    if (!open) {
        setLoading(false);
    }
    emit stateChanged();
    if (wasLocked && !locked) {
        // Unlocking starts a fresh idle window.
        m_idleTimer.restart();
        m_lastActivityEpochMs = QDateTime::currentMSecsSinceEpoch();
        forwardActivityIfDue(m_lastActivityEpochMs, true);
    }
}

void ProfilePickerController::handleManagerCompleted() {
    // Terminal success acknowledgment for the submitted operation:
    // only now is its pending ID retired. The completed operation
    // is exposed to QML (property and signal) so the view resets
    // its form from this acknowledgment, not from an unrelated
    // profiles snapshot.
    const quint64 completedOperationId = m_pendingManagerOperationId;
    clearPendingManagerOperation();
    if (completedOperationId != 0) {
        m_completedManagerOperationId = completedOperationId;
        emit managerOperationChanged();
        emit managerOperationCompleted(completedOperationId);
    }
    setLoading(false);
}

void ProfilePickerController::handleManagerMessage(const QString& message) {
    if (!message.isEmpty()) {
        setLoading(false);
    }
    const bool isWarning = false;
    const bool isSuccess = false;
    const quint64 operationId = message.isEmpty() ? 0 : std::exchange(m_pendingManagerOperationId, 0);
    if (m_managerMessage == message && m_managerIsSuccess == isSuccess && m_managerIsWarning == isWarning &&
        m_managerMessageOperationId == operationId) {
        return;
    }
    m_managerMessage = message;
    m_managerIsSuccess = isSuccess;
    m_managerIsWarning = isWarning;
    m_managerMessageOperationId = operationId;
    emit managerMessageChanged();
}

} // namespace stremio::qt
