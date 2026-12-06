#pragma once

#include "BridgeTypes.h"

#include <QObject>
#include <QPointer>
#include <QString>
#include <QtQml/qqmlregistration.h>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class AuthController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(bool authReady READ authReady NOTIFY authStateChanged FINAL)
    Q_PROPERTY(bool authenticated READ authenticated NOTIFY authStateChanged FINAL)
    Q_PROPERTY(bool guest READ guest NOTIFY authStateChanged FINAL)
    Q_PROPERTY(bool loading READ loading NOTIFY authLoadingChanged FINAL)
    Q_PROPERTY(QString email READ email NOTIFY authStateChanged FINAL)
    Q_PROPERTY(QString avatarLetter READ avatarLetter NOTIFY authStateChanged FINAL)
    Q_PROPERTY(QString avatarSource READ avatarSource NOTIFY authStateChanged FINAL)
    Q_PROPERTY(QString errorMessage READ errorMessage NOTIFY authErrorChanged FINAL)

public:
    explicit AuthController(BridgeClient* bridge, QObject* parent = nullptr);
    static AuthController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    bool authReady() const;
    bool authenticated() const;
    bool guest() const;
    bool loading() const;
    QString email() const;
    QString avatarLetter() const;
    QString avatarSource() const;
    QString errorMessage() const;

    Q_INVOKABLE void submitLogin(const QString& email, const QString& password);
    Q_INVOKABLE void submitRegister(const QString& email, const QString& password, bool tosAccepted,
                                    bool privacyAccepted, bool marketingAccepted);
    Q_INVOKABLE void facebookLogin();
    Q_INVOKABLE void appleLogin();
    Q_INVOKABLE void cancelAuth();
    Q_INVOKABLE void requestPasswordReset(const QString& email);
    Q_INVOKABLE void logout();
    Q_INVOKABLE void guestLogin();
    Q_INVOKABLE void clearError();

signals:
    void authStateChanged();
    void authLoadingChanged();
    void authErrorChanged();
    void submissionCompleted();

private:
    void handleAuthUpdated(const AuthState& state);
    void handleAuthLoading(bool loading);
    void handleAuthError(const QString& error);
    void handleGuestLogin();
    void handleLoggedOut();
    void handleProfileSwitchedCleanup();
    void setErrorMessage(const QString& error);

    QPointer<BridgeClient> m_bridge;
    bool m_authReady = false;
    bool m_authenticated = false;
    bool m_guest = false;
    bool m_loading = false;
    QString m_email;
    QString m_avatarLetter;
    QString m_avatarSource;
    QString m_errorMessage;
    int m_avatarRevision = 0;
};

} // namespace stremio::qt
