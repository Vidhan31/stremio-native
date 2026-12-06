#include "ProfilePickerController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

namespace stremio::qt {

ProfilePickerController::ProfilePickerController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_profilesModel(new ProfileListModel(this)) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::localProfilesUpdated, this, &ProfilePickerController::handleProfilesUpdated);
        connect(m_bridge, &BridgeClient::profilePickerStateUpdated, this, &ProfilePickerController::handlePickerState);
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

QString ProfilePickerController::selectedProfileId() const {
    return m_selectedProfileId;
}

ProfileListModel* ProfilePickerController::profiles() const {
    return m_profilesModel;
}

void ProfilePickerController::selectProfile(const QString& profileId, const QString& pin) {
    if (m_bridge.isNull()) {
        return;
    }
    if (!m_errorMessage.isEmpty()) {
        m_errorMessage.clear();
        emit stateChanged();
    }
    const QByteArray idUtf8 = profileId.toUtf8();
    const QByteArray pinUtf8 = pin.toUtf8();
    m_bridge->withSession(
        [&idUtf8, &pinUtf8](const auto& session) { session.select_profile(toRustStr(idUtf8), toRustStr(pinUtf8)); });
}

void ProfilePickerController::clearError() {
    if (!m_errorMessage.isEmpty()) {
        m_errorMessage.clear();
        emit stateChanged();
    }
}

void ProfilePickerController::handleProfilesUpdated(const QVector<ProfileEntry>& profiles, const QString& selectedId) {
    m_profilesModel->setProfiles(profiles);
    m_selectedProfileId = selectedId;
    emit profilesChanged();
}

void ProfilePickerController::handlePickerState(bool open, const QString& error) {
    if (m_open == open && m_errorMessage == error) {
        return;
    }
    m_open = open;
    m_errorMessage = error;
    emit stateChanged();
}

} // namespace stremio::qt
