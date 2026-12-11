#pragma once

#include "BridgeTypes.h"
#include "ProfileListModel.h"

#include <QElapsedTimer>
#include <QObject>
#include <QPointer>
#include <QString>
#include <QTimer>
#include <QtQml/qqmlregistration.h>

class QEvent;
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
    Q_PROPERTY(QString managerMessage READ managerMessage NOTIFY managerMessageChanged FINAL)
    Q_PROPERTY(bool managerIsSuccess READ managerIsSuccess NOTIFY managerMessageChanged FINAL)
    Q_PROPERTY(bool managerIsWarning READ managerIsWarning NOTIFY managerMessageChanged FINAL)
    Q_PROPERTY(quint64 managerMessageOperationId READ managerMessageOperationId NOTIFY managerMessageChanged FINAL)
    Q_PROPERTY(quint64 lastSubmittedOperationId READ lastSubmittedOperationId NOTIFY managerOperationChanged FINAL)
    Q_PROPERTY(quint64 completedOperationId READ completedOperationId NOTIFY managerOperationChanged FINAL)
    Q_PROPERTY(QString selectedProfileId READ selectedProfileId NOTIFY profilesChanged FINAL)
    Q_PROPERTY(QString selectedProfileName READ selectedProfileName NOTIFY profilesChanged FINAL)
    Q_PROPERTY(QString activeProfileName READ activeProfileName NOTIFY profilesChanged FINAL)
    Q_PROPERTY(QString activeProfileGravatar READ activeProfileGravatar NOTIFY profilesChanged FINAL)
    Q_PROPERTY(bool loading READ loading NOTIFY stateChanged FINAL)
    Q_PROPERTY(bool isMasterAccount READ isMasterAccount NOTIFY profilesChanged FINAL)
    Q_PROPERTY(bool canManageProfiles READ canManageProfiles NOTIFY profilesChanged FINAL)
    Q_PROPERTY(quint32 maxProfiles READ maxProfiles NOTIFY profilesChanged FINAL)
    Q_PROPERTY(QString activeProfileId READ activeProfileId NOTIFY profilesChanged FINAL)
    Q_PROPERTY(bool addonsLocked READ addonsLocked NOTIFY profilesChanged FINAL)
    Q_PROPERTY(bool canManageAddons READ canManageAddons NOTIFY profilesChanged FINAL)
    Q_PROPERTY(bool locked READ locked NOTIFY stateChanged FINAL)
    Q_PROPERTY(quint32 profileLockTimeoutMs READ profileLockTimeoutMs NOTIFY profilesChanged FINAL)
    Q_PROPERTY(bool canEditProfileLockTimeout READ canEditProfileLockTimeout NOTIFY profilesChanged FINAL)
    Q_PROPERTY(bool idleLockEligible READ idleLockEligible NOTIFY profilesChanged FINAL)
    Q_PROPERTY(bool canLockProfile READ canLockProfile NOTIFY profilesChanged FINAL)
    Q_PROPERTY(QStringList autoLockLabels READ autoLockLabels NOTIFY profilesChanged FINAL)
    Q_PROPERTY(stremio::qt::ProfileListModel* profiles READ profiles CONSTANT FINAL)

public:
    explicit ProfilePickerController(BridgeClient* bridge, QObject* parent = nullptr);
    ~ProfilePickerController() override;
    static ProfilePickerController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    bool open() const;
    QString errorMessage() const;
    QString managerMessage() const;
    bool managerIsSuccess() const;
    bool managerIsWarning() const;
    quint64 managerMessageOperationId() const;
    quint64 lastSubmittedOperationId() const;
    quint64 completedOperationId() const;
    QString selectedProfileId() const;
    QString selectedProfileName() const;
    QString activeProfileName() const;
    QString activeProfileGravatar() const;
    bool loading() const;
    bool isMasterAccount() const;
    bool canManageProfiles() const;
    quint32 maxProfiles() const;
    QString activeProfileId() const;
    bool addonsLocked() const;
    bool canManageAddons() const;
    bool locked() const;
    quint32 profileLockTimeoutMs() const;
    bool canEditProfileLockTimeout() const;
    bool idleLockEligible() const;
    bool canLockProfile() const;
    QStringList autoLockLabels() const;
    ProfileListModel* profiles() const;

    Q_INVOKABLE void openPicker();
    Q_INVOKABLE void closePicker();
    Q_INVOKABLE void selectProfile(const QString& profileId, const QString& pin);
    Q_INVOKABLE void selectProfileForEdit(const QString& profileId);
    Q_INVOKABLE void createProfile(const QString& name, bool cloneAddons, const QString& pin, bool canManageAddons,
                                   int avatar, const QString& gravatarHash);
    Q_INVOKABLE void updateProfile(const QString& profileId, const QString& name, const QString& pin, bool removePin,
                                   bool canManageAddons, int avatar, const QString& gravatarHash);
    Q_INVOKABLE void deleteProfile(const QString& profileId);
    Q_INVOKABLE void clearError();
    Q_INVOKABLE void clearManagerMessage();
    Q_INVOKABLE void setProfileLockTimeoutMs(quint32 timeoutMs);
    Q_INVOKABLE void lockProfile();
    Q_INVOKABLE void setPlaybackActive(bool active);
    // Forwards activity held back by the throttle timer, if any. No-op
    // while locked so the expired timestamp survives shutdown unchanged.
    Q_INVOKABLE void flushPendingActivity();
    // Runs one idle-expiry evaluation (timer tick / wake path). Returns
    // true when the idle window had expired and a lock was requested.
    Q_INVOKABLE bool evaluateIdleLock();

signals:
    void stateChanged();
    void profilesChanged();
    void managerMessageChanged();
    void managerOperationChanged();
    void managerOperationCompleted(quint64 operationId);

private:
    quint64 beginManagerOperation();
    void clearPendingManagerOperation();
    void setLoading(bool loading);
    bool eventFilter(QObject* watched, QEvent* event) override;
    void noteUserActivity();
    void forwardActivityIfDue(qint64 nowMs, bool force);
    void handleProfilesUpdated(const CloudProfilesState& state);
    void handleLoggedOut();
    void handlePickerState(bool open, bool locked, const QString& error);
    void handleManagerMessage(const QString& message);
    void handleManagerCompleted();

    QPointer<BridgeClient> m_bridge;
    ProfileListModel* m_profilesModel = nullptr;
    QString m_selectedProfileId;
    QString m_selectedProfileName;
    QString m_activeProfileGravatar;
    bool m_isMasterAccount = false;
    bool m_canManageProfiles = false;
    quint32 m_maxProfiles = 0;
    bool m_addonsLocked = false;
    bool m_canManageAddons = true;
    bool m_open = false;
    bool m_loading = false;
    QString m_errorMessage;
    QString m_managerMessage;
    bool m_managerIsSuccess = false;
    bool m_managerIsWarning = false;
    quint64 m_nextManagerOperationId = 0;
    quint64 m_pendingManagerOperationId = 0;
    quint64 m_managerMessageOperationId = 0;
    quint64 m_lastSubmittedOperationId = 0;
    quint64 m_completedManagerOperationId = 0;
    bool m_locked = false;
    quint32 m_profileLockTimeoutMs = 0;
    bool m_canEditProfileLockTimeout = false;
    bool m_idleLockEligible = false;
    int m_profileCount = 0;
    bool m_anyProfileHasPin = false;
    bool m_playbackActive = false;
    QStringList m_autoLockLabels;
    QElapsedTimer m_idleTimer;
    QElapsedTimer m_mouseMoveTimer;
    QTimer m_expiryTimer;
    QTimer m_activityForwardTimer;
    qint64 m_lastActivityEpochMs = 0;
    qint64 m_lastForwardedActivityMs = 0;
};

} // namespace stremio::qt
