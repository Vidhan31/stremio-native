#pragma once

#include <QObject>
#include <QString>
#include <QVariantList>
#include <QtQml/qqmlregistration.h>

#include <cstddef>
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
    Q_PROPERTY(bool profilePickerOpen READ profilePickerOpen NOTIFY profilePickerChanged)
    Q_PROPERTY(QString profilePickerError READ profilePickerError NOTIFY profilePickerChanged)
    Q_PROPERTY(QVariantList localProfiles READ localProfiles NOTIFY localProfilesChanged)
    Q_PROPERTY(QString selectedProfileId READ selectedProfileId NOTIFY localProfilesChanged)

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
    bool profilePickerOpen() const;
    QString profilePickerError() const;
    QVariantList localProfiles() const;
    QString selectedProfileId() const;

    Q_INVOKABLE QString ping(const QString& message);
    Q_INVOKABLE void startSession();
    Q_INVOKABLE void selectProfile(const QString& profileId, const QString& pin);
    Q_INVOKABLE void shutdownSession();

signals:
    void lastPongChanged();
    void loadingChanged();
    void sessionStateChanged();
    void profilePickerChanged();
    void localProfilesChanged();

private:
    void handleRustLoading(std::size_t receiver, bool loading);
    void handleRustSessionStarted(std::size_t receiver, bool ok, const QString& error);
    void handleRustLocalProfilesUpdated(std::size_t receiver, const QVariantList& profiles, const QString& selectedId);
    void handleRustProfilePickerState(std::size_t receiver, bool open, const QString& error);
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
    bool m_profilePickerOpen = false;
    QString m_profilePickerError;
    QVariantList m_localProfiles;
    QString m_selectedProfileId;

    friend struct CallbackAccess;
};

} // namespace stremio::qt
