#pragma once

#include <QObject>
#include <QString>
#include <QtQml/qqmlregistration.h>

#include <memory>

namespace stremio::qt {

class BridgeClient final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(QString bridgeVersion READ bridgeVersion CONSTANT)
    Q_PROPERTY(QString rustTarget READ rustTarget CONSTANT)
    Q_PROPERTY(QString greeting READ greeting CONSTANT)
    Q_PROPERTY(QString lastPong READ lastPong NOTIFY lastPongChanged)
    Q_PROPERTY(bool loading READ loading NOTIFY loadingChanged)
    Q_PROPERTY(bool loadingUiThreadVerified READ loadingUiThreadVerified NOTIFY loadingChanged)
    Q_PROPERTY(bool sessionReady READ sessionReady NOTIFY sessionStateChanged)
    Q_PROPERTY(bool sessionShutDown READ sessionShutDown NOTIFY sessionStateChanged)
    Q_PROPERTY(QString sessionStatus READ sessionStatus NOTIFY sessionStateChanged)
    Q_PROPERTY(QString sessionError READ sessionError NOTIFY sessionStateChanged)

public:
    explicit BridgeClient(QObject* parent = nullptr);
    ~BridgeClient() override;

    QString bridgeVersion() const;
    QString rustTarget() const;
    QString greeting() const;
    QString lastPong() const;
    bool loading() const;
    bool loadingUiThreadVerified() const;
    bool sessionReady() const;
    bool sessionShutDown() const;
    QString sessionStatus() const;
    QString sessionError() const;

    Q_INVOCABLE QString ping(const QString& message);
    Q_INVOCABLE void startSession();
    Q_INVOCABLE void shutdownSession();

signals:
    void lastPongChanged();
    void loadingChanged();
    void sessionStateChanged();

private:
    void handleRustLoading(bool loading);
    void handleRustSessionStarted(bool ok, const QString& error);
    void handleRustQuit();

    struct Impl;
    std::unique_ptr<Impl> m_impl;

    QString m_bridgeVersion;
    QString m_rustTarget;
    QString m_greeting;
    QString m_lastPong;
    bool m_loading = true;
    bool m_loadingUiThreadVerified = false;
    bool m_sessionReady = false;
    bool m_sessionShutDown = false;
    QString m_sessionStatus;
    QString m_sessionError;

    friend struct CallbackAccess;
};

} // namespace stremio::qt
