#pragma once

#include "BridgeTypes.h"
#include "MediaCardListModel.h"

#include <QObject>
#include <QPointer>
#include <QString>
#include <QStringList>
#include <QtQml/qqmlregistration.h>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class LibraryController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(bool hasNextPage READ hasNextPage NOTIFY libraryChanged FINAL)
    Q_PROPERTY(bool authenticated READ authenticated NOTIFY libraryChanged FINAL)
    Q_PROPERTY(bool continueWatchingMode READ continueWatchingMode NOTIFY libraryChanged FINAL)
    Q_PROPERTY(QStringList types READ types CONSTANT FINAL)
    Q_PROPERTY(QString activeType READ activeType NOTIFY libraryChanged FINAL)
    Q_PROPERTY(QStringList sortOptions READ sortOptions CONSTANT FINAL)
    Q_PROPERTY(QString activeSort READ activeSort NOTIFY libraryChanged FINAL)
    Q_PROPERTY(QString searchQuery READ searchQuery NOTIFY searchQueryChanged FINAL)
    Q_PROPERTY(int columnCount READ columnCount NOTIFY libraryChanged FINAL)
    Q_PROPERTY(stremio::qt::MediaCardListModel* itemsModel READ itemsModel CONSTANT FINAL)

public:
    explicit LibraryController(BridgeClient* bridge, QObject* parent = nullptr);
    static LibraryController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    bool hasNextPage() const;
    bool authenticated() const;
    bool continueWatchingMode() const;
    QStringList types() const;
    QString activeType() const;
    QStringList sortOptions() const;
    QString activeSort() const;
    QString searchQuery() const;
    int columnCount() const;
    MediaCardListModel* itemsModel() const;

    Q_INVOKABLE void loadNextPage();
    Q_INVOKABLE void setType(const QString& typeLabel);
    Q_INVOKABLE void setSort(const QString& sortLabel);
    Q_INVOKABLE void setSearch(const QString& query);
    Q_INVOKABLE void selectItem(const QString& mediaId, const QString& mediaType, const QString& videoId);
    Q_INVOKABLE void playItem(const QString& mediaId);
    Q_INVOKABLE void removeItem(const QString& mediaId);
    Q_INVOKABLE void setWatched(const QString& mediaId, bool isWatched);
    Q_INVOKABLE void dismissItem(const QString& mediaId);
    Q_INVOKABLE void exitContinueWatchingMode();

signals:
    void libraryChanged();
    void searchQueryChanged();
    void resetScrollRequested();

private:
    void handleLibrarySynced(const LibrarySyncState& state);
    void handleLibraryMetaUpdated(bool hasNextPage, bool authenticated);
    void handleContinueWatchingModeChanged(bool enabled);
    void handleResetScroll();
    void handleProfileSwitchedCleanup();

    QPointer<BridgeClient> m_bridge;
    MediaCardListModel* m_itemsModel = nullptr;
    bool m_hasNextPage = false;
    bool m_authenticated = false;
    bool m_continueWatchingMode = false;
    QString m_activeType = QStringLiteral("All");
    QString m_activeSort = QStringLiteral("Last Watched");
    QString m_searchQuery;
    int m_columnCount = 5;
};

} // namespace stremio::qt
