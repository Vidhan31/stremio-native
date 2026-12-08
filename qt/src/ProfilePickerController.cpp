#include "ProfilePickerController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>
#include <QRegularExpression>

namespace stremio::qt {

ProfilePickerController::ProfilePickerController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_profilesModel(new ProfileListModel(this)) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::localProfilesUpdated, this, &ProfilePickerController::handleProfilesUpdated);
        connect(m_bridge, &BridgeClient::profilePickerStateUpdated, this, &ProfilePickerController::handlePickerState);
        connect(m_bridge, &BridgeClient::profileManagerMessageReceived, this,
                &ProfilePickerController::handleManagerMessage);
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

QString ProfilePickerController::selectedProfileId() const {
    return m_selectedProfileId;
}

QString ProfilePickerController::selectedProfileName() const {
    return m_selectedProfileName;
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
    m_bridge->withActiveSession([](const auto& session) { session.open_profile_picker(); });
}

void ProfilePickerController::closePicker() {
    if (m_bridge.isNull()) {
        if (m_open) {
            m_open = false;
            emit stateChanged();
        }
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.close_profile_picker(); });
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

void ProfilePickerController::createProfile(const QString& name, const QString& role, const QString& profilePin,
                                            const QString& ownerPin) {
    if (m_bridge.isNull()) {
        return;
    }
    clearManagerMessage();
    const QByteArray nameUtf8 = name.toUtf8();
    const QByteArray roleUtf8 = role.toUtf8();
    const QByteArray pinUtf8 = profilePin.toUtf8();
    const QByteArray ownerPinUtf8 = ownerPin.toUtf8();
    m_bridge->withActiveSession([&](const auto& session) {
        session.create_profile(toRustStr(nameUtf8), toRustStr(roleUtf8), toRustStr(pinUtf8), toRustStr(ownerPinUtf8));
    });
}

void ProfilePickerController::updateProfile(const QString& profileId, const QString& name, const QString& role,
                                            const QString& newPin, bool clearPin, const QString& ownerPin) {
    if (m_bridge.isNull()) {
        return;
    }
    clearManagerMessage();
    static const QRegularExpression validPin(QStringLiteral("\\A[0-9]{4,12}\\z"));
    if (!clearPin && !newPin.isEmpty() && !validPin.match(newPin).hasMatch()) {
        m_managerMessage = tr("PIN must contain between 4 and 12 digits");
        m_managerIsSuccess = false;
        emit managerMessageChanged();
        return;
    }
    const QByteArray idUtf8 = profileId.toUtf8();
    const QByteArray nameUtf8 = name.toUtf8();
    const QByteArray roleUtf8 = role.toUtf8();
    const QByteArray pinUtf8 = newPin.toUtf8();
    const QByteArray ownerPinUtf8 = ownerPin.toUtf8();
    m_bridge->withActiveSession([&](const auto& session) {
        session.update_profile(toRustStr(idUtf8), toRustStr(nameUtf8), toRustStr(roleUtf8), toRustStr(pinUtf8),
                               clearPin, toRustStr(ownerPinUtf8));
    });
}

void ProfilePickerController::deleteProfile(const QString& profileId, const QString& ownerPin) {
    if (m_bridge.isNull()) {
        return;
    }
    clearManagerMessage();
    const QByteArray idUtf8 = profileId.toUtf8();
    const QByteArray ownerPinUtf8 = ownerPin.toUtf8();
    m_bridge->withActiveSession(
        [&](const auto& session) { session.delete_profile(toRustStr(idUtf8), toRustStr(ownerPinUtf8)); });
}

void ProfilePickerController::clearError() {
    if (!m_errorMessage.isEmpty()) {
        m_errorMessage.clear();
        emit stateChanged();
    }
}

void ProfilePickerController::clearManagerMessage() {
    if (!m_managerMessage.isEmpty() || m_managerIsSuccess || m_managerIsWarning) {
        m_managerMessage.clear();
        m_managerIsSuccess = false;
        m_managerIsWarning = false;
        emit managerMessageChanged();
    }
}

void ProfilePickerController::handleProfilesUpdated(const QVector<ProfileEntry>& profiles, const QString& selectedId) {
    m_profilesModel->setProfiles(profiles);
    if (!selectedId.isEmpty()) {
        m_selectedProfileId = selectedId;
    }
    m_selectedProfileName.clear();
    for (const auto& entry : profiles) {
        if (entry.id == m_selectedProfileId) {
            m_selectedProfileName = entry.name;
            break;
        }
    }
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

void ProfilePickerController::handleManagerMessage(const QString& message) {
    const bool isWarning = message.startsWith(QLatin1String("Profile deleted, but"));
    const bool isSuccess = message == QLatin1String("Profile created") || message == QLatin1String("Profile updated") ||
                           message.startsWith(QLatin1String("Profile deleted"));
    if (m_managerMessage == message && m_managerIsSuccess == isSuccess && m_managerIsWarning == isWarning) {
        return;
    }
    m_managerMessage = message;
    m_managerIsSuccess = isSuccess;
    m_managerIsWarning = isWarning;
    emit managerMessageChanged();
}

} // namespace stremio::qt
