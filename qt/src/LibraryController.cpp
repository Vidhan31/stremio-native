#include "LibraryController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

namespace stremio::qt {

LibraryController::LibraryController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_itemsModel(new MediaCardListModel(this)) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::librarySynced, this, &LibraryController::handleLibrarySynced);
        connect(m_bridge, &BridgeClient::libraryMetaUpdated, this, &LibraryController::handleLibraryMetaUpdated);
        connect(m_bridge, &BridgeClient::libraryContinueWatchingModeChanged, this,
                &LibraryController::handleContinueWatchingModeChanged);
        connect(m_bridge, &BridgeClient::libraryResetScroll, this, &LibraryController::handleResetScroll);
        connect(m_bridge, &BridgeClient::profileSwitchedCleanup, this,
                &LibraryController::handleProfileSwitchedCleanup);
        m_bridge->replayLibraryState();
    }
}

LibraryController* LibraryController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<LibraryController>(qmlEngine, jsEngine);
}

bool LibraryController::hasNextPage() const {
    return m_hasNextPage;
}

bool LibraryController::authenticated() const {
    return m_authenticated;
}

bool LibraryController::continueWatchingMode() const {
    return m_continueWatchingMode;
}

QStringList LibraryController::types() const {
    static const QStringList kTypes = {
        QStringLiteral("All"),
        QStringLiteral("Movies"),
        QStringLiteral("Series"),
        QStringLiteral("Others"),
    };
    return kTypes;
}

QString LibraryController::activeType() const {
    return m_activeType;
}

QStringList LibraryController::sortOptions() const {
    static const QStringList kSortOptions = {
        QStringLiteral("Last Watched"), QStringLiteral("A\u2013Z"), QStringLiteral("Z\u2013A"),
        QStringLiteral("Most Watched"), QStringLiteral("Watched"),  QStringLiteral("Not Watched"),
    };
    return kSortOptions;
}

QString LibraryController::activeSort() const {
    return m_activeSort;
}

QString LibraryController::searchQuery() const {
    return m_searchQuery;
}

int LibraryController::columnCount() const {
    return m_columnCount;
}

MediaCardListModel* LibraryController::itemsModel() const {
    return m_itemsModel;
}

void LibraryController::loadNextPage() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.library_load_next_page(); });
}

void LibraryController::setType(const QString& typeLabel) {
    if (m_bridge.isNull()) {
        return;
    }
    if (m_activeType != typeLabel) {
        m_activeType = typeLabel;
        emit libraryChanged();
    }
    const QByteArray utf8 = typeLabel.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.library_type_changed(toRustStr(utf8)); });
}

void LibraryController::setSort(const QString& sortLabel) {
    if (m_bridge.isNull()) {
        return;
    }
    if (m_activeSort != sortLabel) {
        m_activeSort = sortLabel;
        emit libraryChanged();
    }
    const QByteArray utf8 = sortLabel.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.library_sort_changed(toRustStr(utf8)); });
}

void LibraryController::setSearch(const QString& query) {
    if (m_searchQuery != query) {
        m_searchQuery = query;
        emit searchQueryChanged();
    }
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = query.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.library_search_changed(toRustStr(utf8)); });
}

void LibraryController::selectItem(const QString& mediaId, const QString& mediaType, const QString& videoId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    const QByteArray typeUtf8 = mediaType.toUtf8();
    const QByteArray vidUtf8 = videoId.toUtf8();
    m_bridge->withActiveSession([&idUtf8, &typeUtf8, &vidUtf8](const auto& session) {
        session.library_select_item(toRustStr(idUtf8), toRustStr(typeUtf8), toRustStr(vidUtf8));
    });
}

void LibraryController::playItem(const QString& mediaId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    m_bridge->withActiveSession([&idUtf8](const auto& session) { session.library_play_item(toRustStr(idUtf8)); });
}

void LibraryController::removeItem(const QString& mediaId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    m_bridge->withActiveSession([&idUtf8](const auto& session) { session.library_remove_item(toRustStr(idUtf8)); });
}

void LibraryController::setWatched(const QString& mediaId, bool isWatched) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    m_bridge->withActiveSession(
        [&idUtf8, isWatched](const auto& session) { session.library_set_watched(toRustStr(idUtf8), isWatched); });
}

void LibraryController::dismissItem(const QString& mediaId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    m_bridge->withActiveSession([&idUtf8](const auto& session) { session.library_dismiss_item(toRustStr(idUtf8)); });
}

void LibraryController::exitContinueWatchingMode() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.select_tab(2); });
}

void LibraryController::handleLibrarySynced(const LibrarySyncState& state) {
    m_hasNextPage = state.hasNextPage;
    m_authenticated = state.authenticated;
    if (state.hasActiveType && !state.activeType.isEmpty()) {
        m_activeType = state.activeType;
    }
    if (!state.activeSort.isEmpty()) {
        m_activeSort = state.activeSort;
    }
    m_columnCount = qMax(1, state.columnCount);
    m_itemsModel->setCards(state.items);
    emit libraryChanged();
}

void LibraryController::handleLibraryMetaUpdated(bool hasNextPage, bool authenticated) {
    if (m_hasNextPage == hasNextPage && m_authenticated == authenticated) {
        return;
    }
    m_hasNextPage = hasNextPage;
    m_authenticated = authenticated;
    emit libraryChanged();
}

void LibraryController::handleContinueWatchingModeChanged(bool enabled) {
    if (m_continueWatchingMode == enabled) {
        return;
    }
    m_continueWatchingMode = enabled;
    emit libraryChanged();
}

void LibraryController::handleResetScroll() {
    emit resetScrollRequested();
}

void LibraryController::handleProfileSwitchedCleanup() {
    m_hasNextPage = false;
    m_authenticated = false;
    m_continueWatchingMode = false;
    m_activeType = QStringLiteral("All");
    m_activeSort = QStringLiteral("Last Watched");
    if (!m_searchQuery.isEmpty()) {
        m_searchQuery.clear();
        emit searchQueryChanged();
    }
    if (!m_bridge.isNull()) {
        const QByteArray emptyQuery;
        m_bridge->withActiveSession(
            [&emptyQuery](const auto& session) { session.library_search_changed(toRustStr(emptyQuery)); });
    }
    m_itemsModel->clear();
    emit libraryChanged();
}

} // namespace stremio::qt
