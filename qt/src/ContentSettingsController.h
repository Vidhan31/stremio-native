#pragma once

#include "BridgeTypes.h"
#include "ContentSettingsModel.h"

#include <QObject>
#include <QPointer>
#include <QString>
#include <QVector>
#include <QtQml/qqmlregistration.h>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class ContentSettingsController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(bool canCustomize READ canCustomize NOTIFY stateChanged FINAL)
    Q_PROPERTY(bool authenticated READ authenticated NOTIFY stateChanged FINAL)
    Q_PROPERTY(QString targetProfileId READ targetProfileId NOTIFY stateChanged FINAL)
    Q_PROPERTY(QString targetProfileName READ targetProfileName NOTIFY stateChanged FINAL)
    Q_PROPERTY(QString activeGroup READ activeGroup NOTIFY activeGroupChanged FINAL)
    Q_PROPERTY(QString searchQuery READ searchQuery NOTIFY searchQueryChanged FINAL)
    Q_PROPERTY(stremio::qt::ContentSettingsModel* itemsModel READ itemsModel CONSTANT FINAL)
    Q_PROPERTY(int boardCount READ boardCount NOTIFY stateChanged FINAL)
    Q_PROPERTY(int boardVisibleCount READ boardVisibleCount NOTIFY stateChanged FINAL)
    Q_PROPERTY(int searchCount READ searchCount NOTIFY stateChanged FINAL)
    Q_PROPERTY(int searchVisibleCount READ searchVisibleCount NOTIFY stateChanged FINAL)
    Q_PROPERTY(int streamsCount READ streamsCount NOTIFY stateChanged FINAL)
    Q_PROPERTY(int streamsVisibleCount READ streamsVisibleCount NOTIFY stateChanged FINAL)
    Q_PROPERTY(QString syncError READ syncError NOTIFY syncErrorChanged FINAL)
    Q_PROPERTY(bool dialogOpen READ dialogOpen NOTIFY dialogOpenChanged FINAL)

public:
    explicit ContentSettingsController(BridgeClient* bridge, QObject* parent = nullptr);
    static ContentSettingsController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    bool canCustomize() const;
    bool authenticated() const;
    QString targetProfileId() const;
    QString targetProfileName() const;
    QString activeGroup() const;
    QString searchQuery() const;
    ContentSettingsModel* itemsModel() const;
    int boardCount() const;
    int boardVisibleCount() const;
    int searchCount() const;
    int searchVisibleCount() const;
    int streamsCount() const;
    int streamsVisibleCount() const;
    QString syncError() const;
    bool dialogOpen() const;

    Q_INVOKABLE void open();
    Q_INVOKABLE void openForGroup(const QString& group);
    Q_INVOKABLE void close();
    Q_INVOKABLE void setActiveGroup(const QString& group);
    Q_INVOKABLE void setSearchQuery(const QString& query);
    Q_INVOKABLE void moveItemUp(const QString& key);
    Q_INVOKABLE void moveItemDown(const QString& key);
    Q_INVOKABLE void moveItemTo(const QString& key, int targetPosition);
    Q_INVOKABLE void setItemVisible(const QString& key, bool visible);
    Q_INVOKABLE void setItemTitle(const QString& key, const QString& title);
    Q_INVOKABLE void resetItemTitle(const QString& key);
    Q_INVOKABLE void retrySync();
    Q_INVOKABLE void dismissSyncError();
    // Edits another profile's catalogs instead of the active profile's
    // (master account only; empty id returns to the active profile).
    Q_INVOKABLE void setTargetProfile(const QString& profileId);
    Q_INVOKABLE void clearTargetProfile();

signals:
    void stateChanged();
    void activeGroupChanged();
    void searchQueryChanged();
    void syncErrorChanged();
    void dialogOpenChanged();
    // Emitted whenever customization is opened, so an owning dialog can
    // bind its visibility regardless of which screen requested it.
    void openRequested(const QString& group);

private:
    void handleContentSettingsSynced(const ContentSettingsSyncState& state);
    void handleContentSettingsSyncError(const QString& message);
    void handleProfileSwitchedCleanup();
    void handleLoggedOut();
    void resetState();

    void refreshModelGroup();
    void dispatchMove(const QString& key, std::uint32_t targetPosition);
    const ContentSettingsItemEntry* findItem(const QString& key) const;
    int groupSize(const QString& group) const;
    static bool isValidGroup(const QString& group);

    QPointer<BridgeClient> m_bridge;
    ContentSettingsModel* m_itemsModel = nullptr;

    bool m_canCustomize = false;
    bool m_authenticated = false;
    QString m_targetProfileId;
    QString m_targetProfileName;
    QString m_activeGroup = QStringLiteral("Board");
    QString m_searchQuery;
    QString m_syncError;
    bool m_dialogOpen = false;
    int m_boardCount = 0;
    int m_boardVisibleCount = 0;
    int m_searchCount = 0;
    int m_searchVisibleCount = 0;
    int m_streamsCount = 0;
    int m_streamsVisibleCount = 0;
    QVector<ContentSettingsItemEntry> m_items;
};

} // namespace stremio::qt
