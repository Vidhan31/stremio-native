#include "ProfilePickerController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

#include <utility>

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
    m_selectedProfileId = state.activeProfileId;
    m_selectedProfileName.clear();
    m_activeProfileGravatar.clear();
    for (const auto& entry : state.profiles) {
        if (entry.id == m_selectedProfileId) {
            m_selectedProfileName = entry.name;
            m_activeProfileGravatar = entry.gravatar;
            break;
        }
    }
    emit profilesChanged();
    // A snapshot can arrive for many reasons; it settles the spinner
    // but must not retire a pending manager operation. Only the
    // operation's own completion (or error) clears that below.
    setLoading(false);
}

void ProfilePickerController::handleLoggedOut() {
    const bool wasOpen = m_open;
    const bool hadError = !m_errorMessage.isEmpty();
    m_open = false;
    m_errorMessage.clear();
    clearPendingManagerOperation();
    setLoading(false);
    if (wasOpen || hadError) {
        emit stateChanged();
    }
}

void ProfilePickerController::handlePickerState(bool open, const QString& error) {
    if (m_open == open && m_errorMessage == error) {
        return;
    }
    m_open = open;
    m_errorMessage = error;
    emit stateChanged();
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
