#include "AddonsController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "ThemeHelper.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

namespace stremio::qt {

namespace {

bool matchesTypeFilter(const AddonItemEntry& item, const QString& activeType) {
    if (activeType.isEmpty() || activeType == QStringLiteral("All")) {
        return true;
    }
    if (activeType == QStringLiteral("Movie")) {
        return item.supportsMovie;
    }
    if (activeType == QStringLiteral("Series")) {
        return item.supportsSeries;
    }
    if (activeType == QStringLiteral("TV Channel")) {
        return item.supportsTv;
    }
    if (activeType == QStringLiteral("Anime")) {
        return item.supportsAnime;
    }
    if (activeType == QStringLiteral("Other")) {
        return !item.supportsMovie && !item.supportsSeries && !item.supportsTv && !item.supportsAnime;
    }
    return item.typesLabel.contains(activeType, Qt::CaseInsensitive);
}

} // namespace

AddonsController::AddonsController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_itemsModel(new AddonListModel(this)) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::addonsSynced, this, &AddonsController::handleAddonsSynced);
        connect(m_bridge, &BridgeClient::addonDetailsSynced, this, &AddonsController::handleAddonDetailsSynced);
        connect(m_bridge, &BridgeClient::openAddonDetailsRequested, this,
                &AddonsController::handleOpenAddonDetailsRequested);
        connect(m_bridge, &BridgeClient::communityAddonsLoading, this, &AddonsController::handleCommunityAddonsLoading);
        connect(m_bridge, &BridgeClient::communityAddonsLoaded, this, &AddonsController::handleCommunityAddonsLoaded);
        connect(m_bridge, &BridgeClient::communityAddonsUnavailable, this,
                &AddonsController::handleCommunityAddonsUnavailable);
        connect(m_bridge, &BridgeClient::communityAdultUnlocked, this, &AddonsController::handleCommunityAdultUnlocked);
        connect(m_bridge, &BridgeClient::profileSwitchedCleanup, this, &AddonsController::handleProfileSwitchedCleanup);
        connect(m_bridge, &BridgeClient::loggedOut, this, &AddonsController::handleLoggedOut);
        connect(m_bridge, &BridgeClient::addonPermissionsUpdated, this,
                &AddonsController::handleAddonPermissionsUpdated);
        m_bridge->replayAddonsState();
    }
}

AddonsController* AddonsController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<AddonsController>(qmlEngine, jsEngine);
}

QStringList AddonsController::sources() const {
    static const QStringList kSources = {
        QStringLiteral("Installed"),
        QStringLiteral("Official"),
        QStringLiteral("Community"),
    };
    return kSources;
}

QString AddonsController::activeSource() const {
    return m_activeSource;
}

QStringList AddonsController::types() const {
    static const QStringList kTypes = {
        QStringLiteral("All"),        QStringLiteral("Movie"), QStringLiteral("Series"),
        QStringLiteral("TV Channel"), QStringLiteral("Anime"), QStringLiteral("Other"),
    };
    return kTypes;
}

QString AddonsController::activeType() const {
    return m_activeType;
}

QStringList AddonsController::communitySortOptions() const {
    static const QStringList kSortOptions = {
        QStringLiteral("Rising"),
        QStringLiteral("Stars"),
        QStringLiteral("Newest"),
    };
    return kSortOptions;
}

QString AddonsController::activeCommunitySort() const {
    return m_activeCommunitySort;
}

QString AddonsController::searchQuery() const {
    return m_searchQuery;
}

bool AddonsController::hasNextPage() const {
    if (m_activeSource == QStringLiteral("Official")) {
        return m_officialHasNextPage;
    }
    if (m_activeSource == QStringLiteral("Community")) {
        return m_communityHasNextPage;
    }
    return false;
}

bool AddonsController::canReorder() const {
    return canMutateAddons() && m_activeSource == QStringLiteral("Installed") &&
           m_activeType == QStringLiteral("All") && m_searchQuery.trimmed().isEmpty();
}

bool AddonsController::addonsLocked() const {
    return m_addonsLocked;
}

bool AddonsController::canManageAddons() const {
    return m_canManageAddons;
}

bool AddonsController::canMutateAddons() const {
    return !m_addonsLocked && m_canManageAddons;
}

bool AddonsController::communityLoading() const {
    return m_communityLoading;
}

bool AddonsController::communityAvailable() const {
    return m_communityAvailable;
}

QString AddonsController::communityError() const {
    return m_communityError;
}

bool AddonsController::communityAdultUnlocked() const {
    return m_communityAdultUnlocked;
}

AddonListModel* AddonsController::itemsModel() const {
    return m_itemsModel;
}

bool AddonsController::detailsOpen() const {
    return m_detailsOpen;
}

bool AddonsController::addMode() const {
    return m_addMode;
}

bool AddonsController::detailsLoading() const {
    return m_detailsState.loading;
}

QString AddonsController::detailsError() const {
    return m_detailsState.error;
}

bool AddonsController::detailsHasAddon() const {
    return m_detailsState.hasAddon;
}

QString AddonsController::detailsName() const {
    return m_detailsState.addon.name;
}

QString AddonsController::detailsVersion() const {
    return m_detailsState.addon.version;
}

QString AddonsController::detailsDescription() const {
    return m_detailsState.addon.description;
}

QString AddonsController::detailsLogoSource() const {
    return encodeMediaImageUrl(m_detailsState.addon.logoUrl);
}

QString AddonsController::detailsTypesLabel() const {
    return m_detailsState.addon.typesLabel;
}

QString AddonsController::detailsTransportUrl() const {
    return m_detailsState.addon.transportUrl;
}

QString AddonsController::detailsConfigurationUrl() const {
    return m_detailsState.addon.configurationUrl;
}

bool AddonsController::detailsIsInstalled() const {
    if (!m_detailsState.hasAddon) {
        return false;
    }
    return m_detailsState.addon.isInstalled || m_installedTransportUrls.contains(m_detailsState.addon.transportUrl);
}

bool AddonsController::detailsConfigurable() const {
    return m_detailsState.configurable;
}

bool AddonsController::detailsConfigurationRequired() const {
    return m_detailsState.configurationRequired;
}

bool AddonsController::detailsOfficial() const {
    return m_detailsState.addon.official;
}

bool AddonsController::detailsProtectedAddon() const {
    return m_detailsState.addon.protectedAddon;
}

void AddonsController::setSource(const QString& source) {
    if (m_activeSource == source || !sources().contains(source)) {
        return;
    }
    m_activeSource = source;
    emit filtersChanged();
    if (m_activeSource == QStringLiteral("Community")) {
        triggerCommunityFetch();
    }
    rebuildVisibleItems();
}

void AddonsController::setType(const QString& typeLabel) {
    if (m_activeType == typeLabel || !types().contains(typeLabel)) {
        return;
    }
    m_activeType = typeLabel;
    emit filtersChanged();
    if (m_activeSource == QStringLiteral("Community")) {
        triggerCommunityFetch();
    } else {
        rebuildVisibleItems();
    }
}

void AddonsController::setCommunitySort(const QString& sortLabel) {
    if (m_activeCommunitySort == sortLabel || !communitySortOptions().contains(sortLabel)) {
        return;
    }
    m_activeCommunitySort = sortLabel;
    emit filtersChanged();
    if (m_activeSource == QStringLiteral("Community")) {
        triggerCommunityFetch();
    }
}

void AddonsController::setSearch(const QString& query) {
    if (m_searchQuery == query) {
        return;
    }
    m_searchQuery = query;
    emit searchQueryChanged();

    if (!m_bridge.isNull()) {
        const QByteArray queryUtf8 = m_searchQuery.toUtf8();
        m_bridge->withActiveSession([&queryUtf8](const auto& session) {
            session.addons_search_changed(rust::Str(queryUtf8.constData(), static_cast<size_t>(queryUtf8.size())));
        });
    }

    if (m_activeSource == QStringLiteral("Community")) {
        triggerCommunityFetch();
    } else {
        rebuildVisibleItems();
    }
}

void AddonsController::loadNextPage() {
    if (m_bridge.isNull()) {
        return;
    }
    if (m_activeSource == QStringLiteral("Official") && m_officialHasNextPage) {
        m_bridge->withActiveSession([](const auto& session) { session.addons_load_next_page(); });
    } else if (m_activeSource == QStringLiteral("Community") && m_communityHasNextPage && !m_communityLoading &&
               !m_communityRequestPending && !m_communityAppendPending && m_communityFetchedOnce &&
               m_communityFetchedFilters == communityFilterValues()) {
        const int nextPage = m_communityPage + 1;
        const QByteArray typeUtf8 = communityTypeParam(m_activeType).toUtf8();
        const QByteArray sortUtf8 = communitySortParam(m_activeCommunitySort).toUtf8();
        const QByteArray queryUtf8 = m_searchQuery.trimmed().toUtf8();
        const bool dispatched =
            m_bridge->withActiveSession([&typeUtf8, &sortUtf8, &queryUtf8, nextPage](const auto& session) {
                session.addons_community_load_next(
                    rust::Str(typeUtf8.constData(), static_cast<size_t>(typeUtf8.size())),
                    rust::Str(sortUtf8.constData(), static_cast<size_t>(sortUtf8.size())), rust::Str("", 0),
                    rust::Str(queryUtf8.constData(), static_cast<size_t>(queryUtf8.size())), nextPage);
            });
        if (dispatched) {
            m_communityRequestedPage = nextPage;
            m_communityAppendPending = true;
        }
    }
}

void AddonsController::installAddon(const QString& manifestUrl) {
    if (m_bridge.isNull() || manifestUrl.trimmed().isEmpty()) {
        return;
    }
    const QByteArray urlUtf8 = manifestUrl.trimmed().toUtf8();
    m_bridge->withActiveSession([&urlUtf8](const auto& session) {
        session.addons_install(rust::Str(urlUtf8.constData(), static_cast<size_t>(urlUtf8.size())));
    });
}

void AddonsController::uninstallAddon(const QString& transportUrl) {
    if (m_bridge.isNull() || transportUrl.trimmed().isEmpty()) {
        return;
    }
    const QByteArray urlUtf8 = transportUrl.trimmed().toUtf8();
    m_bridge->withActiveSession([&urlUtf8](const auto& session) {
        session.addons_uninstall(rust::Str(urlUtf8.constData(), static_cast<size_t>(urlUtf8.size())));
    });
}

void AddonsController::moveAddonUp(int index) {
    if (index > 0) {
        reorderAddon(index, index - 1);
    }
}

void AddonsController::moveAddonDown(int index) {
    if (index >= 0 && index + 1 < m_itemsModel->count()) {
        reorderAddon(index, index + 1);
    }
}

void AddonsController::reorderAddon(int from, int to) {
    if (m_bridge.isNull() || !canReorder() || from == to) {
        return;
    }
    m_bridge->withActiveSession([from, to](const auto& session) { session.addons_reorder(from, to); });
}

void AddonsController::configureAddon(const QString& configurationUrl) {
    if (m_bridge.isNull() || configurationUrl.trimmed().isEmpty()) {
        return;
    }
    const QByteArray urlUtf8 = configurationUrl.trimmed().toUtf8();
    m_bridge->withActiveSession([&urlUtf8](const auto& session) {
        session.addons_configure(rust::Str(urlUtf8.constData(), static_cast<size_t>(urlUtf8.size())));
    });
}

bool AddonsController::shareAddon(const QString& transportUrl) {
    return !m_bridge.isNull() && m_bridge->copyTextToClipboard(transportUrl.trimmed());
}

void AddonsController::shareSocial(const QString& platform, const QString& transportUrl) {
    if (m_bridge.isNull() || platform.trimmed().isEmpty() || transportUrl.trimmed().isEmpty()) {
        return;
    }
    const QByteArray platformUtf8 = platform.trimmed().toUtf8();
    const QByteArray urlUtf8 = transportUrl.trimmed().toUtf8();
    m_bridge->withActiveSession([&platformUtf8, &urlUtf8](const auto& session) {
        session.addons_share_social(rust::Str(platformUtf8.constData(), static_cast<size_t>(platformUtf8.size())),
                                    rust::Str(urlUtf8.constData(), static_cast<size_t>(urlUtf8.size())));
    });
}

void AddonsController::openAddAddonModal() {
    m_addMode = true;
    m_detailsOpen = true;
    m_detailsState = AddonDetailsSyncState {};
    emit detailsChanged();
}

void AddonsController::previewManifestUrl(const QString& manifestUrl) {
    if (m_bridge.isNull() || manifestUrl.trimmed().isEmpty()) {
        return;
    }
    m_addMode = true;
    m_detailsOpen = true;
    m_detailsState = AddonDetailsSyncState {
        .loading = true,
        .error = QString(),
        .hasAddon = false,
        .addon = AddonItemEntry {},
        .configurable = false,
        .configurationRequired = false,
    };
    emit detailsChanged();

    const QByteArray urlUtf8 = manifestUrl.trimmed().toUtf8();
    m_bridge->withActiveSession([&urlUtf8](const auto& session) {
        session.addons_open_details(rust::Str(urlUtf8.constData(), static_cast<size_t>(urlUtf8.size())));
    });
}

void AddonsController::openDetails(const QString& transportUrl) {
    if (m_bridge.isNull() || transportUrl.trimmed().isEmpty()) {
        return;
    }
    m_addMode = false;
    m_detailsOpen = true;
    emit detailsChanged();

    const QByteArray urlUtf8 = transportUrl.trimmed().toUtf8();
    m_bridge->withActiveSession([&urlUtf8](const auto& session) {
        session.addons_open_details(rust::Str(urlUtf8.constData(), static_cast<size_t>(urlUtf8.size())));
    });
}

void AddonsController::closeDetails() {
    if (!m_detailsOpen) {
        return;
    }
    const bool hadLoadedDetails = m_detailsState.hasAddon || m_detailsState.loading || !m_detailsState.error.isEmpty();
    m_detailsOpen = false;
    m_addMode = false;
    m_detailsState = AddonDetailsSyncState {};
    emit detailsChanged();

    if (hadLoadedDetails && !m_bridge.isNull()) {
        m_bridge->withActiveSession([](const auto& session) { session.addons_close_details(); });
    }
}

void AddonsController::unlockCommunityAdult(const QString& pin) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray pinUtf8 = pin.toUtf8();
    const QByteArray typeUtf8 = communityTypeParam(m_activeType).toUtf8();
    const QByteArray sortUtf8 = communitySortParam(m_activeCommunitySort).toUtf8();
    const QByteArray queryUtf8 = m_searchQuery.trimmed().toUtf8();
    m_bridge->withActiveSession([&pinUtf8, &typeUtf8, &sortUtf8, &queryUtf8](const auto& session) {
        session.addons_community_unlock_adult(rust::Str(pinUtf8.constData(), static_cast<size_t>(pinUtf8.size())),
                                              rust::Str(typeUtf8.constData(), static_cast<size_t>(typeUtf8.size())),
                                              rust::Str(sortUtf8.constData(), static_cast<size_t>(sortUtf8.size())),
                                              rust::Str("", 0),
                                              rust::Str(queryUtf8.constData(), static_cast<size_t>(queryUtf8.size())));
    });
}

void AddonsController::openCommunityDirectory() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.addons_community_open_directory(); });
}

void AddonsController::handleAddonsSynced(const AddonsSyncState& state) {
    m_syncedItems = state.items;
    m_officialHasNextPage = state.hasNextPage;

    m_installedTransportUrls.clear();
    for (const auto& item : m_syncedItems) {
        if (item.isInstalled) {
            m_installedTransportUrls.insert(item.transportUrl);
        }
    }

    rebuildVisibleItems();
    if (m_detailsOpen) {
        emit detailsChanged();
    }
}

void AddonsController::handleAddonDetailsSynced(const AddonDetailsSyncState& state) {
    m_detailsState = state;
    emit detailsChanged();
}

void AddonsController::handleOpenAddonDetailsRequested(const QString& transportUrl) {
    openDetails(transportUrl);
}

void AddonsController::handleCommunityAddonsLoading() {
    m_communityLoading = true;
    m_communityAvailable = true;
    m_communityError.clear();
    emit communityStateChanged();
}

void AddonsController::handleCommunityAddonsLoaded(const QVector<AddonItemEntry>& items, bool hasNextPage, bool append,
                                                   std::uint64_t revision) {
    if (!stremio::bridge::community_addons_revision_is_current(revision)) {
        // Superseded by a newer request; its completion settles the
        // pending flags.
        return;
    }
    if (m_communityRequestedFilters != communityFilterValues()) {
        // The view moved on (source/query changed) while this request
        // was in flight, but no newer community request superseded it:
        // settle its pending flags here or pagination stays blocked
        // for the rest of the session. Its rows belong to the old
        // view, so they are not applied.
        if (append) {
            m_communityAppendPending = false;
        } else {
            m_communityRequestPending = false;
            m_communityLoading = false;
        }
        emit communityStateChanged();
        return;
    }
    m_communityFetchedOnce = true;
    m_communityFetchedFilters = communityFilterValues();
    m_communityLoading = false;
    m_communityRequestPending = false;
    if (append) {
        m_communityPage = m_communityRequestedPage;
        m_communityAppendPending = false;
    } else {
        m_communityPage = 1;
        m_communityAppendPending = false;
    }
    m_communityAvailable = true;
    m_communityError.clear();
    m_communityHasNextPage = hasNextPage;
    if (append) {
        m_communityItems.append(items);
    } else {
        m_communityItems = items;
    }
    emit communityStateChanged();
    if (m_activeSource == QStringLiteral("Community")) {
        rebuildVisibleItems();
    }
}

void AddonsController::handleCommunityAddonsUnavailable(const QString& message, std::uint64_t revision) {
    if (!stremio::bridge::community_addons_revision_is_current(revision)) {
        return;
    }
    if (m_communityRequestedFilters != communityFilterValues()) {
        // Same settlement as the loaded path: the in-flight request is
        // done, only its view is stale.
        m_communityLoading = false;
        m_communityRequestPending = false;
        m_communityAppendPending = false;
        emit communityStateChanged();
        return;
    }
    const bool failedAppend = m_communityAppendPending;
    m_communityLoading = false;
    m_communityRequestPending = false;
    m_communityAppendPending = false;
    if (!failedAppend) {
        m_communityFetchedOnce = false;
    }
    m_communityAvailable = false;
    m_communityError = message;
    emit communityStateChanged();
}

void AddonsController::handleCommunityAdultUnlocked() {
    m_communityAdultUnlocked = true;
    m_communityRequestedFilters = communityFilterValues();
    m_communityRequestedPage = 1;
    m_communityRequestPending = true;
    m_communityAppendPending = false;
    m_communityLoading = true;
    emit communityStateChanged();
}

void AddonsController::handleAddonPermissionsUpdated(bool addonsLocked, bool canManageAddons) {
    if (m_addonsLocked == addonsLocked && m_canManageAddons == canManageAddons) {
        return;
    }
    m_addonsLocked = addonsLocked;
    m_canManageAddons = canManageAddons;
    emit addonsChanged();
}

void AddonsController::handleProfileSwitchedCleanup() {
    m_syncedItems.clear();
    m_installedTransportUrls.clear();
    m_officialHasNextPage = false;

    m_communityItems.clear();
    m_communityHasNextPage = false;
    m_communityLoading = false;
    m_communityAvailable = true;
    m_communityError.clear();
    m_communityAdultUnlocked = false;
    m_communityPage = 1;
    m_communityRequestedPage = 1;
    m_communityFetchedOnce = false;
    m_communityRequestPending = false;
    m_communityAppendPending = false;
    m_communityFetchedFilters.clear();
    m_communityRequestedFilters.clear();

    m_activeSource = QStringLiteral("Installed");

    m_detailsOpen = false;
    m_addMode = false;
    m_detailsState = AddonDetailsSyncState {};

    m_itemsModel->clear();
    emit filtersChanged();
    emit communityStateChanged();
    emit detailsChanged();
    emit addonsChanged();
}

void AddonsController::handleLoggedOut() {
    // The session that unlocked adult listings has ended: drop its
    // items, pending fetches, and visibility flag so the next user
    // does not inherit them.
    m_communityItems.clear();
    m_communityHasNextPage = false;
    m_communityLoading = false;
    m_communityAvailable = true;
    m_communityError.clear();
    m_communityAdultUnlocked = false;
    m_communityPage = 1;
    m_communityRequestedPage = 1;
    m_communityFetchedOnce = false;
    m_communityRequestPending = false;
    m_communityAppendPending = false;
    m_communityFetchedFilters.clear();
    m_communityRequestedFilters.clear();
    emit communityStateChanged();
    if (m_activeSource == QStringLiteral("Community")) {
        rebuildVisibleItems();
    }
}

void AddonsController::rebuildVisibleItems() {
    QVector<AddonItemEntry> filtered;
    if (m_activeSource == QStringLiteral("Community")) {
        filtered.reserve(m_communityItems.size());
        for (AddonItemEntry item : m_communityItems) {
            item.isInstalled = item.isInstalled || m_installedTransportUrls.contains(item.transportUrl);
            if (matchesTypeFilter(item, m_activeType)) {
                filtered.append(std::move(item));
            }
        }
    } else if (m_activeSource == QStringLiteral("Official")) {
        filtered.reserve(m_syncedItems.size());
        for (const auto& item : m_syncedItems) {
            if ((!item.isInstalled || item.official) && matchesTypeFilter(item, m_activeType)) {
                filtered.append(item);
            }
        }
    } else {
        filtered.reserve(m_syncedItems.size());
        for (const auto& item : m_syncedItems) {
            if (item.isInstalled && matchesTypeFilter(item, m_activeType)) {
                filtered.append(item);
            }
        }
    }

    m_itemsModel->setItems(filtered);
    emit addonsChanged();
}

void AddonsController::triggerCommunityFetch() {
    if (m_bridge.isNull()) {
        return;
    }
    const QStringList filters = communityFilterValues();
    if ((m_communityRequestPending && m_communityRequestedFilters == filters) ||
        (!m_communityRequestPending && m_communityFetchedOnce && m_communityFetchedFilters == filters)) {
        return;
    }
    m_communityRequestedPage = 1;
    m_communityAppendPending = false;
    const QByteArray typeUtf8 = communityTypeParam(m_activeType).toUtf8();
    const QByteArray sortUtf8 = communitySortParam(m_activeCommunitySort).toUtf8();
    const QByteArray queryUtf8 = m_searchQuery.trimmed().toUtf8();
    const bool dispatched = m_bridge->withActiveSession([&typeUtf8, &sortUtf8, &queryUtf8](const auto& session) {
        session.addons_community_filters_changed(
            rust::Str(typeUtf8.constData(), static_cast<size_t>(typeUtf8.size())),
            rust::Str(sortUtf8.constData(), static_cast<size_t>(sortUtf8.size())), rust::Str("", 0),
            rust::Str(queryUtf8.constData(), static_cast<size_t>(queryUtf8.size())));
    });
    if (dispatched) {
        m_communityRequestedFilters = filters;
        m_communityRequestPending = true;
    }
}

QStringList AddonsController::communityFilterValues() const {
    return {
        communityTypeParam(m_activeType),
        communitySortParam(m_activeCommunitySort),
        m_searchQuery.trimmed(),
        m_communityAdultUnlocked ? QStringLiteral("unlocked") : QStringLiteral("locked"),
    };
}

QString AddonsController::communityTypeParam(const QString& typeLabel) {
    if (typeLabel == QStringLiteral("Movie")) {
        return QStringLiteral("movie");
    }
    if (typeLabel == QStringLiteral("Series")) {
        return QStringLiteral("series");
    }
    if (typeLabel == QStringLiteral("TV Channel")) {
        return QStringLiteral("tv");
    }
    if (typeLabel == QStringLiteral("Anime")) {
        return QStringLiteral("anime");
    }
    if (typeLabel == QStringLiteral("Other")) {
        return QStringLiteral("other");
    }
    return QString();
}

QString AddonsController::communitySortParam(const QString& sortLabel) {
    if (sortLabel == QStringLiteral("Stars")) {
        return QStringLiteral("stars");
    }
    if (sortLabel == QStringLiteral("Newest")) {
        return QStringLiteral("newest");
    }
    return QStringLiteral("rising");
}

} // namespace stremio::qt
