#pragma once

#include "AddonListModel.h"
#include "BridgeTypes.h"

#include <QObject>
#include <QPointer>
#include <QSet>
#include <QString>
#include <QStringList>
#include <QVector>
#include <QtQml/qqmlregistration.h>

#include <cstdint>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class AddonsController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(QStringList sources READ sources CONSTANT FINAL)
    Q_PROPERTY(QString activeSource READ activeSource NOTIFY filtersChanged FINAL)
    Q_PROPERTY(QStringList types READ types CONSTANT FINAL)
    Q_PROPERTY(QString activeType READ activeType NOTIFY filtersChanged FINAL)
    Q_PROPERTY(QStringList communitySortOptions READ communitySortOptions CONSTANT FINAL)
    Q_PROPERTY(QString activeCommunitySort READ activeCommunitySort NOTIFY filtersChanged FINAL)
    Q_PROPERTY(QString searchQuery READ searchQuery NOTIFY searchQueryChanged FINAL)
    Q_PROPERTY(bool hasNextPage READ hasNextPage NOTIFY addonsChanged FINAL)
    Q_PROPERTY(bool canReorder READ canReorder NOTIFY addonsChanged FINAL)
    Q_PROPERTY(bool addonsLocked READ addonsLocked NOTIFY addonsChanged FINAL)
    Q_PROPERTY(bool canManageAddons READ canManageAddons NOTIFY addonsChanged FINAL)
    Q_PROPERTY(bool canMutateAddons READ canMutateAddons NOTIFY addonsChanged FINAL)
    Q_PROPERTY(bool communityLoading READ communityLoading NOTIFY communityStateChanged FINAL)
    Q_PROPERTY(bool communityAvailable READ communityAvailable NOTIFY communityStateChanged FINAL)
    Q_PROPERTY(QString communityError READ communityError NOTIFY communityStateChanged FINAL)
    Q_PROPERTY(bool communityAdultUnlocked READ communityAdultUnlocked NOTIFY communityStateChanged FINAL)
    Q_PROPERTY(stremio::qt::AddonListModel* itemsModel READ itemsModel CONSTANT FINAL)

    Q_PROPERTY(bool detailsOpen READ detailsOpen NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool addMode READ addMode NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool detailsLoading READ detailsLoading NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString detailsError READ detailsError NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool detailsHasAddon READ detailsHasAddon NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString detailsName READ detailsName NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString detailsVersion READ detailsVersion NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString detailsDescription READ detailsDescription NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString detailsLogoSource READ detailsLogoSource NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString detailsTypesLabel READ detailsTypesLabel NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString detailsTransportUrl READ detailsTransportUrl NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString detailsConfigurationUrl READ detailsConfigurationUrl NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool detailsIsInstalled READ detailsIsInstalled NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool detailsConfigurable READ detailsConfigurable NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool detailsConfigurationRequired READ detailsConfigurationRequired NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool detailsOfficial READ detailsOfficial NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool detailsProtectedAddon READ detailsProtectedAddon NOTIFY detailsChanged FINAL)

public:
    explicit AddonsController(BridgeClient* bridge, QObject* parent = nullptr);
    static AddonsController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    QStringList sources() const;
    QString activeSource() const;
    QStringList types() const;
    QString activeType() const;
    QStringList communitySortOptions() const;
    QString activeCommunitySort() const;
    QString searchQuery() const;
    bool hasNextPage() const;
    bool canReorder() const;
    bool addonsLocked() const;
    bool canManageAddons() const;
    bool canMutateAddons() const;
    bool communityLoading() const;
    bool communityAvailable() const;
    QString communityError() const;
    bool communityAdultUnlocked() const;
    AddonListModel* itemsModel() const;

    bool detailsOpen() const;
    bool addMode() const;
    bool detailsLoading() const;
    QString detailsError() const;
    bool detailsHasAddon() const;
    QString detailsName() const;
    QString detailsVersion() const;
    QString detailsDescription() const;
    QString detailsLogoSource() const;
    QString detailsTypesLabel() const;
    QString detailsTransportUrl() const;
    QString detailsConfigurationUrl() const;
    bool detailsIsInstalled() const;
    bool detailsConfigurable() const;
    bool detailsConfigurationRequired() const;
    bool detailsOfficial() const;
    bool detailsProtectedAddon() const;

    Q_INVOKABLE void setSource(const QString& source);
    Q_INVOKABLE void setType(const QString& typeLabel);
    Q_INVOKABLE void setCommunitySort(const QString& sortLabel);
    Q_INVOKABLE void setSearch(const QString& query);
    Q_INVOKABLE void loadNextPage();
    Q_INVOKABLE void installAddon(const QString& manifestUrl);
    Q_INVOKABLE void uninstallAddon(const QString& transportUrl);
    Q_INVOKABLE void moveAddonUp(int index);
    Q_INVOKABLE void moveAddonDown(int index);
    Q_INVOKABLE void reorderAddon(int from, int to);
    Q_INVOKABLE void configureAddon(const QString& configurationUrl);
    Q_INVOKABLE bool shareAddon(const QString& transportUrl);
    Q_INVOKABLE void shareSocial(const QString& platform, const QString& transportUrl);
    Q_INVOKABLE void openAddAddonModal();
    Q_INVOKABLE void previewManifestUrl(const QString& manifestUrl);
    Q_INVOKABLE void openDetails(const QString& transportUrl);
    Q_INVOKABLE void closeDetails();
    Q_INVOKABLE void unlockCommunityAdult(const QString& pin);
    Q_INVOKABLE void openCommunityDirectory();

signals:
    void filtersChanged();
    void searchQueryChanged();
    void addonsChanged();
    void communityStateChanged();
    void detailsChanged();

private:
    void handleAddonsSynced(const AddonsSyncState& state);
    void handleAddonDetailsSynced(const AddonDetailsSyncState& state);
    void handleOpenAddonDetailsRequested(const QString& transportUrl);
    void handleCommunityAddonsLoading();
    void handleCommunityAddonsLoaded(const QVector<AddonItemEntry>& items, bool hasNextPage, bool append,
                                     std::uint64_t revision);
    void handleCommunityAddonsUnavailable(const QString& message, std::uint64_t revision);
    void handleCommunityAdultUnlocked();
    void handleProfileSwitchedCleanup();
    void handleLoggedOut();
    void handleAddonPermissionsUpdated(bool addonsLocked, bool canManageAddons);

    void rebuildVisibleItems();
    void triggerCommunityFetch();
    QStringList communityFilterValues() const;
    static QString communityTypeParam(const QString& typeLabel);
    static QString communitySortParam(const QString& sortLabel);

    QPointer<BridgeClient> m_bridge;
    AddonListModel* m_itemsModel = nullptr;

    QString m_activeSource = QStringLiteral("Installed");
    QString m_activeType = QStringLiteral("All");
    QString m_activeCommunitySort = QStringLiteral("Rising");
    QString m_searchQuery;

    bool m_addonsLocked = false;
    bool m_canManageAddons = true;

    QVector<AddonItemEntry> m_syncedItems;
    QSet<QString> m_installedTransportUrls;
    bool m_officialHasNextPage = false;

    QVector<AddonItemEntry> m_communityItems;
    bool m_communityHasNextPage = false;
    bool m_communityLoading = false;
    bool m_communityAvailable = true;
    QString m_communityError;
    bool m_communityAdultUnlocked = false;
    int m_communityPage = 1;
    int m_communityRequestedPage = 1;
    bool m_communityFetchedOnce = false;
    bool m_communityRequestPending = false;
    bool m_communityAppendPending = false;
    QStringList m_communityFetchedFilters;
    QStringList m_communityRequestedFilters;

    bool m_detailsOpen = false;
    bool m_addMode = false;
    AddonDetailsSyncState m_detailsState;
};

} // namespace stremio::qt
