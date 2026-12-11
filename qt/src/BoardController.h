#pragma once

#include "BoardSectionModel.h"
#include "BridgeTypes.h"
#include "MediaCardListModel.h"

#include <QObject>
#include <QPointer>
#include <QString>
#include <QtQml/qqmlregistration.h>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class BoardController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(bool showServerWarning READ showServerWarning NOTIFY boardChanged FINAL)
    Q_PROPERTY(bool hasContinueWatching READ hasContinueWatching NOTIFY boardChanged FINAL)
    Q_PROPERTY(bool hasSections READ hasSections NOTIFY boardChanged FINAL)
    Q_PROPERTY(bool hasHiddenCatalogs READ hasHiddenCatalogs NOTIFY boardChanged FINAL)
    Q_PROPERTY(bool firstSyncComplete READ firstSyncComplete NOTIFY boardChanged FINAL)
    Q_PROPERTY(stremio::qt::MediaCardListModel* continueWatchingModel READ continueWatchingModel CONSTANT FINAL)
    Q_PROPERTY(stremio::qt::BoardSectionModel* sectionsModel READ sectionsModel CONSTANT FINAL)

public:
    explicit BoardController(BridgeClient* bridge, QObject* parent = nullptr);
    static BoardController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    bool showServerWarning() const;
    bool hasContinueWatching() const;
    bool hasSections() const;
    bool hasHiddenCatalogs() const;
    bool firstSyncComplete() const;
    MediaCardListModel* continueWatchingModel() const;
    BoardSectionModel* sectionsModel() const;

    Q_INVOKABLE void catalogVisible(int index);
    Q_INVOKABLE void selectItem(const QString& mediaId, const QString& mediaType, const QString& videoId);
    Q_INVOKABLE void playItem(const QString& mediaId);
    Q_INVOKABLE void removeContinueWatching(const QString& mediaId);
    Q_INVOKABLE void seeAllContinueWatching();
    Q_INVOKABLE void seeAllCatalog(int catalogIndex);
    Q_INVOKABLE void dismissServerWarning();
    Q_INVOKABLE void dismissServerWarningOnReload();
    Q_INVOKABLE void dismissServerWarningOnOpenSettings();

signals:
    void boardChanged();

private:
    void handleBoardSynced(const BoardSyncState& state);
    void handleContentSettingsSynced(const ContentSettingsSyncState& state);
    void handleProfileSwitchedCleanup();
    void handleLoggedOut();
    void resetContentSettingsCounts();

    QPointer<BridgeClient> m_bridge;
    MediaCardListModel* m_continueWatchingModel = nullptr;
    BoardSectionModel* m_sectionsModel = nullptr;
    bool m_showServerWarning = false;
    bool m_firstSyncComplete = false;
    int m_boardTotal = 0;
    int m_boardVisibleCount = 0;
};

} // namespace stremio::qt
