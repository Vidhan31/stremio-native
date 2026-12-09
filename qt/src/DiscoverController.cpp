#include "DiscoverController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

namespace stremio::qt {

DiscoverController::DiscoverController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_extraOptionsModel(new DiscoverFilterModel(this))
    , m_itemsModel(new MediaCardListModel(this)) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::discoverSynced, this, &DiscoverController::handleDiscoverSynced);
        connect(m_bridge, &BridgeClient::discoverHasNextPageChanged, this,
                &DiscoverController::handleHasNextPageChanged);
        connect(m_bridge, &BridgeClient::discoverResetScroll, this, &DiscoverController::handleResetScroll);
        connect(m_bridge, &BridgeClient::profileSwitchedCleanup, this,
                &DiscoverController::handleProfileSwitchedCleanup);
        m_bridge->replayDiscoverState();
    }
}

DiscoverController* DiscoverController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<DiscoverController>(qmlEngine, jsEngine);
}

bool DiscoverController::loading() const {
    return m_loading;
}

bool DiscoverController::loadingNextPage() const {
    return m_loadingNextPage;
}

QString DiscoverController::errorMessage() const {
    return m_errorMessage;
}

bool DiscoverController::hasNextPage() const {
    return m_hasNextPage;
}

bool DiscoverController::supportsSearch() const {
    return m_supportsSearch;
}

QString DiscoverController::activeSearch() const {
    return m_activeSearch;
}

QStringList DiscoverController::types() const {
    return m_types;
}

QString DiscoverController::activeType() const {
    return m_activeType;
}

QStringList DiscoverController::catalogs() const {
    return m_catalogs;
}

QString DiscoverController::activeCatalog() const {
    return m_activeCatalog;
}

int DiscoverController::activeCatalogIndex() const {
    return m_activeCatalogIndex;
}

QStringList DiscoverController::genres() const {
    return m_genres;
}

QString DiscoverController::activeGenre() const {
    return m_activeGenre;
}

bool DiscoverController::selectedAddonInstalled() const {
    return m_selectedAddonInstalled;
}

QString DiscoverController::selectedAddonName() const {
    return m_selectedAddonName;
}

QString DiscoverController::posterShape() const {
    return m_posterShape;
}

int DiscoverController::columnCount() const {
    return m_columnCount;
}

DiscoverFilterModel* DiscoverController::extraOptionsModel() const {
    return m_extraOptionsModel;
}

MediaCardListModel* DiscoverController::itemsModel() const {
    return m_itemsModel;
}

void DiscoverController::loadNextPage() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.discover_load_next_page(); });
}

void DiscoverController::setType(const QString& rType) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = rType.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.discover_type_changed(toRustStr(utf8)); });
}

void DiscoverController::setCatalog(const QString& catName) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = catName.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.discover_catalog_changed(toRustStr(utf8)); });
}

void DiscoverController::setCatalogAt(int index) {
    if (m_bridge.isNull() || index < 0) {
        return;
    }
    const auto idx = static_cast<std::size_t>(index);
    m_bridge->withActiveSession([idx](const auto& session) { session.discover_catalog_changed_at(idx); });
}

void DiscoverController::setGenre(const QString& genre) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = genre.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.discover_genre_changed(toRustStr(utf8)); });
}

void DiscoverController::setExtra(const QString& name, const QString& value) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray nameUtf8 = name.toUtf8();
    const QByteArray valUtf8 = value.toUtf8();
    m_bridge->withActiveSession([&nameUtf8, &valUtf8](const auto& session) {
        session.discover_extra_changed(toRustStr(nameUtf8), toRustStr(valUtf8));
    });
}

void DiscoverController::setSearch(const QString& query) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = query.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.discover_search_changed(toRustStr(utf8)); });
}

void DiscoverController::installSelectedAddon() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.discover_install_selected_addon(); });
}

void DiscoverController::selectItem(const QString& mediaId, const QString& mediaType, const QString& videoId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    const QByteArray typeUtf8 = mediaType.toUtf8();
    const QByteArray vidUtf8 = videoId.toUtf8();
    m_bridge->withActiveSession([&idUtf8, &typeUtf8, &vidUtf8](const auto& session) {
        session.discover_select_item(toRustStr(idUtf8), toRustStr(typeUtf8), toRustStr(vidUtf8));
    });
}

void DiscoverController::activateItem(const QString& mediaId, const QString& mediaType, const QString& videoId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    const QByteArray typeUtf8 = mediaType.toUtf8();
    const QByteArray vidUtf8 = videoId.toUtf8();
    m_bridge->withActiveSession([&idUtf8, &typeUtf8, &vidUtf8](const auto& session) {
        session.discover_activate_item(toRustStr(idUtf8), toRustStr(typeUtf8), toRustStr(vidUtf8));
    });
}

void DiscoverController::playPreview() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.discover_play_preview(); });
}

void DiscoverController::toggleLibraryPreview(const QString& mediaId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    m_bridge->withActiveSession(
        [&idUtf8](const auto& session) { session.discover_toggle_library_preview(toRustStr(idUtf8)); });
}

void DiscoverController::handleDiscoverSynced(const DiscoverSyncState& state) {
    m_loading = state.loading;
    m_loadingNextPage = state.loadingNextPage;
    m_errorMessage = state.errorMessage;
    m_hasNextPage = state.hasNextPage;
    m_supportsSearch = state.supportsSearch;
    m_activeSearch = state.activeSearch;
    m_types = state.types;
    m_activeType = state.activeType;
    m_catalogs = state.catalogs;
    m_activeCatalog = state.activeCatalog;
    m_activeCatalogIndex = state.activeCatalogIndex;
    m_genres = state.genres;
    m_activeGenre = state.activeGenre;
    m_selectedAddonInstalled = state.selectedAddonInstalled;
    m_selectedAddonName = state.selectedAddonName;
    m_posterShape = state.posterShape.isEmpty() ? QStringLiteral("poster") : state.posterShape;
    m_columnCount = qMax(1, state.columnCount);
    m_extraOptionsModel->setOptions(state.extraOptions);
    m_itemsModel->setCards(state.items);
    emit discoverChanged();
}

void DiscoverController::handleHasNextPageChanged(bool hasNextPage) {
    if (m_hasNextPage == hasNextPage) {
        return;
    }
    m_hasNextPage = hasNextPage;
    emit discoverChanged();
}

void DiscoverController::handleResetScroll() {
    emit resetScrollRequested();
}

void DiscoverController::handleProfileSwitchedCleanup() {
    m_loading = false;
    m_loadingNextPage = false;
    m_errorMessage.clear();
    m_hasNextPage = false;
    m_supportsSearch = false;
    m_activeSearch.clear();
    m_types.clear();
    m_activeType.clear();
    m_catalogs.clear();
    m_activeCatalog.clear();
    m_activeCatalogIndex = -1;
    m_genres.clear();
    m_activeGenre.clear();
    m_selectedAddonInstalled = true;
    m_selectedAddonName.clear();
    m_posterShape = QStringLiteral("poster");
    m_extraOptionsModel->clear();
    m_itemsModel->clear();
    emit discoverChanged();
}

} // namespace stremio::qt
