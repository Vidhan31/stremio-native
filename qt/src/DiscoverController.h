#pragma once

#include "BridgeTypes.h"
#include "DiscoverFilterModel.h"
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

class DiscoverController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(bool loading READ loading NOTIFY discoverChanged FINAL)
    Q_PROPERTY(bool loadingNextPage READ loadingNextPage NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QString errorMessage READ errorMessage NOTIFY discoverChanged FINAL)
    Q_PROPERTY(bool hasNextPage READ hasNextPage NOTIFY discoverChanged FINAL)
    Q_PROPERTY(bool supportsSearch READ supportsSearch NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QString activeSearch READ activeSearch NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QStringList types READ types NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QString activeType READ activeType NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QStringList catalogs READ catalogs NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QString activeCatalog READ activeCatalog NOTIFY discoverChanged FINAL)
    Q_PROPERTY(int activeCatalogIndex READ activeCatalogIndex NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QStringList genres READ genres NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QString activeGenre READ activeGenre NOTIFY discoverChanged FINAL)
    Q_PROPERTY(bool selectedAddonInstalled READ selectedAddonInstalled NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QString selectedAddonName READ selectedAddonName NOTIFY discoverChanged FINAL)
    Q_PROPERTY(QString posterShape READ posterShape NOTIFY discoverChanged FINAL)
    Q_PROPERTY(int columnCount READ columnCount NOTIFY discoverChanged FINAL)
    Q_PROPERTY(stremio::qt::DiscoverFilterModel* extraOptionsModel READ extraOptionsModel CONSTANT FINAL)
    Q_PROPERTY(stremio::qt::MediaCardListModel* itemsModel READ itemsModel CONSTANT FINAL)

public:
    explicit DiscoverController(BridgeClient* bridge, QObject* parent = nullptr);
    static DiscoverController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    bool loading() const;
    bool loadingNextPage() const;
    QString errorMessage() const;
    bool hasNextPage() const;
    bool supportsSearch() const;
    QString activeSearch() const;
    QStringList types() const;
    QString activeType() const;
    QStringList catalogs() const;
    QString activeCatalog() const;
    int activeCatalogIndex() const;
    QStringList genres() const;
    QString activeGenre() const;
    bool selectedAddonInstalled() const;
    QString selectedAddonName() const;
    QString posterShape() const;
    int columnCount() const;
    DiscoverFilterModel* extraOptionsModel() const;
    MediaCardListModel* itemsModel() const;

    Q_INVOKABLE void loadNextPage();
    Q_INVOKABLE void setType(const QString& rType);
    Q_INVOKABLE void setCatalog(const QString& catName);
    Q_INVOKABLE void setCatalogAt(int index);
    Q_INVOKABLE void setGenre(const QString& genre);
    Q_INVOKABLE void setExtra(const QString& name, const QString& value);
    Q_INVOKABLE void setSearch(const QString& query);
    Q_INVOKABLE void installSelectedAddon();
    Q_INVOKABLE void selectItem(const QString& mediaId, const QString& mediaType, const QString& videoId);
    Q_INVOKABLE void activateItem(const QString& mediaId, const QString& mediaType, const QString& videoId);
    Q_INVOKABLE void playPreview();
    Q_INVOKABLE void toggleLibraryPreview(const QString& mediaId);

signals:
    void discoverChanged();
    void resetScrollRequested();

private:
    void handleDiscoverSynced(const DiscoverSyncState& state);
    void handleHasNextPageChanged(bool hasNextPage);
    void handleResetScroll();
    void handleProfileSwitchedCleanup();

    QPointer<BridgeClient> m_bridge;
    DiscoverFilterModel* m_extraOptionsModel = nullptr;
    MediaCardListModel* m_itemsModel = nullptr;
    bool m_loading = false;
    bool m_loadingNextPage = false;
    QString m_errorMessage;
    bool m_hasNextPage = false;
    bool m_supportsSearch = false;
    QString m_activeSearch;
    QStringList m_types;
    QString m_activeType;
    QStringList m_catalogs;
    QString m_activeCatalog;
    int m_activeCatalogIndex = -1;
    QStringList m_genres;
    QString m_activeGenre;
    bool m_selectedAddonInstalled = true;
    QString m_selectedAddonName;
    QString m_posterShape = QStringLiteral("poster");
    int m_columnCount = 5;
};

} // namespace stremio::qt
