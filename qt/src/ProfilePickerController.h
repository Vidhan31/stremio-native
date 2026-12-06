#pragma once

#include "BridgeTypes.h"
#include "ProfileListModel.h"

#include <QObject>
#include <QPointer>
#include <QString>
#include <QtQml/qqmlregistration.h>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class ProfilePickerController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(bool open READ open NOTIFY stateChanged FINAL)
    Q_PROPERTY(QString errorMessage READ errorMessage NOTIFY stateChanged FINAL)
    Q_PROPERTY(QString selectedProfileId READ selectedProfileId NOTIFY profilesChanged FINAL)
    Q_PROPERTY(stremio::qt::ProfileListModel* profiles READ profiles CONSTANT FINAL)

public:
    explicit ProfilePickerController(BridgeClient* bridge, QObject* parent = nullptr);
    static ProfilePickerController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    bool open() const;
    QString errorMessage() const;
    QString selectedProfileId() const;
    ProfileListModel* profiles() const;

    Q_INVOKABLE void selectProfile(const QString& profileId, const QString& pin);
    Q_INVOKABLE void clearError();

signals:
    void stateChanged();
    void profilesChanged();

private:
    void handleProfilesUpdated(const QVector<ProfileEntry>& profiles, const QString& selectedId);
    void handlePickerState(bool open, const QString& error);

    QPointer<BridgeClient> m_bridge;
    ProfileListModel* m_profilesModel = nullptr;
    QString m_selectedProfileId;
    bool m_open = false;
    QString m_errorMessage;
};

} // namespace stremio::qt
