#include "AuthController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "ThemeHelper.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

using namespace Qt::StringLiterals;

namespace stremio::qt {

AuthController::AuthController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::authUpdated, this, &AuthController::handleAuthUpdated);
        connect(m_bridge, &BridgeClient::authLoadingChanged, this, &AuthController::handleAuthLoading);
        connect(m_bridge, &BridgeClient::authErrorReceived, this, &AuthController::handleAuthError);
        connect(m_bridge, &BridgeClient::guestLoginActivated, this, &AuthController::handleGuestLogin);
        connect(m_bridge, &BridgeClient::loggedOut, this, &AuthController::handleLoggedOut);
        connect(m_bridge, &BridgeClient::profileSwitchedCleanup, this, &AuthController::handleProfileSwitchedCleanup);
        m_bridge->replayAuthState();
    }
}

AuthController* AuthController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<AuthController>(qmlEngine, jsEngine);
}

bool AuthController::authReady() const {
    return m_authReady;
}

bool AuthController::authenticated() const {
    return m_authenticated;
}

bool AuthController::guest() const {
    return m_guest;
}

bool AuthController::loading() const {
    return m_loading;
}

QString AuthController::email() const {
    return m_email;
}

QString AuthController::avatarLetter() const {
    return m_avatarLetter;
}

QString AuthController::avatarSource() const {
    return m_avatarSource;
}

QString AuthController::errorMessage() const {
    return m_errorMessage;
}

void AuthController::submitLogin(const QString& email, const QString& password) {
    clearError();
    if (m_bridge.isNull()) {
        setErrorMessage(tr("Session bridge is unavailable"));
        return;
    }
    const QByteArray emailUtf8 = email.toUtf8();
    const QByteArray passwordUtf8 = password.toUtf8();
    if (!m_bridge->withActiveSession([&emailUtf8, &passwordUtf8](const auto& session) {
            session.auth_submit_login(toRustStr(emailUtf8), toRustStr(passwordUtf8));
        })) {
        setErrorMessage(tr("Application session is not active yet"));
    }
}

void AuthController::submitRegister(const QString& email, const QString& password, bool tosAccepted,
                                    bool privacyAccepted, bool marketingAccepted) {
    clearError();
    if (m_bridge.isNull()) {
        setErrorMessage(tr("Session bridge is unavailable"));
        return;
    }
    const QByteArray emailUtf8 = email.toUtf8();
    const QByteArray passwordUtf8 = password.toUtf8();
    if (!m_bridge->withActiveSession(
            [&emailUtf8, &passwordUtf8, tosAccepted, privacyAccepted, marketingAccepted](const auto& session) {
                session.auth_submit_register(toRustStr(emailUtf8), toRustStr(passwordUtf8), tosAccepted,
                                             privacyAccepted, marketingAccepted);
            })) {
        setErrorMessage(tr("Application session is not active yet"));
    }
}

void AuthController::facebookLogin() {
    clearError();
    if (m_bridge.isNull()) {
        setErrorMessage(tr("Session bridge is unavailable"));
        return;
    }
    if (!m_bridge->withActiveSession([](const auto& session) { session.auth_facebook_login(); })) {
        setErrorMessage(tr("Application session is not active yet"));
    }
}

void AuthController::appleLogin() {
    clearError();
    if (m_bridge.isNull()) {
        setErrorMessage(tr("Session bridge is unavailable"));
        return;
    }
    if (!m_bridge->withActiveSession([](const auto& session) { session.auth_apple_login(); })) {
        setErrorMessage(tr("Application session is not active yet"));
    }
}

void AuthController::cancelAuth() {
    if (m_bridge.isNull()) {
        handleAuthLoading(false);
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.auth_cancel(); });
}

void AuthController::requestPasswordReset(const QString& email) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray emailUtf8 = email.toUtf8();
    m_bridge->withActiveSession(
        [&emailUtf8](const auto& session) { session.auth_request_password_reset(toRustStr(emailUtf8)); });
}

void AuthController::logout() {
    if (m_bridge.isNull()) {
        handleLoggedOut();
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.auth_logout(); });
}

void AuthController::guestLogin() {
    clearError();
    if (m_bridge.isNull()) {
        setErrorMessage(tr("Session bridge is unavailable"));
        return;
    }
    if (!m_bridge->withActiveSession([](const auto& session) { session.auth_guest_login(); })) {
        setErrorMessage(tr("Application session is not active yet"));
    }
}

void AuthController::clearError() {
    setErrorMessage(QString {});
}

void AuthController::handleAuthUpdated(const AuthState& state) {
    m_authReady = true;
    m_authenticated = state.authenticated;
    m_guest = state.guest;
    m_email = state.email;
    m_avatarLetter = state.avatarLetter;

    if (!state.avatarImage.isNull()) {
        ++m_avatarRevision;
        m_avatarSource = u"image://stremio/avatar?v=%1"_s.arg(m_avatarRevision);
    } else if (!state.avatarUrl.isEmpty()) {
        m_avatarSource = encodeMediaImageUrl(state.avatarUrl);
    } else {
        m_avatarSource.clear();
    }

    if (state.authenticated) {
        m_loading = false;
        setErrorMessage(QString {});
        emit submissionCompleted();
        emit authLoadingChanged();
    }
    // Note: when !state.authenticated, preserve any pending errorMessage (e.g. code == 1 session expiry).
    emit authStateChanged();
}

void AuthController::handleAuthLoading(bool loading) {
    if (m_loading == loading) {
        return;
    }
    m_loading = loading;
    emit authLoadingChanged();
}

void AuthController::handleAuthError(const QString& error) {
    handleAuthLoading(false);
    setErrorMessage(error);
}

void AuthController::handleGuestLogin() {
    m_authReady = true;
    m_authenticated = false;
    m_guest = true;
    m_loading = false;
    m_email.clear();
    m_avatarLetter.clear();
    m_avatarSource.clear();
    setErrorMessage(QString {});
    emit submissionCompleted();
    emit authLoadingChanged();
    emit authStateChanged();
}

void AuthController::handleLoggedOut() {
    m_authReady = true;
    m_authenticated = false;
    m_guest = false;
    m_loading = false;
    m_email.clear();
    m_avatarLetter.clear();
    m_avatarSource.clear();
    emit submissionCompleted();
    emit authLoadingChanged();
    emit authStateChanged();
}

void AuthController::handleProfileSwitchedCleanup() {
    m_authenticated = false;
    m_guest = false;
    m_loading = false;
    m_email.clear();
    m_avatarLetter.clear();
    m_avatarSource.clear();
    setErrorMessage(QString {});
    emit submissionCompleted();
    emit authLoadingChanged();
    emit authStateChanged();
}

void AuthController::setErrorMessage(const QString& error) {
    if (m_errorMessage == error) {
        return;
    }
    m_errorMessage = error;
    emit authErrorChanged();
}

} // namespace stremio::qt
