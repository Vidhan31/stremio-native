#include "BoardController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

namespace stremio::qt {

BoardController::BoardController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_continueWatchingModel(new MediaCardListModel(this))
    , m_sectionsModel(new BoardSectionModel(this)) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::boardSynced, this, &BoardController::handleBoardSynced);
        connect(m_bridge, &BridgeClient::contentSettingsSynced, this, &BoardController::handleContentSettingsSynced);
        connect(m_bridge, &BridgeClient::profileSwitchedCleanup, this, &BoardController::handleProfileSwitchedCleanup);
        connect(m_bridge, &BridgeClient::loggedOut, this, &BoardController::handleLoggedOut);
        m_bridge->replayBoardState();
        m_bridge->replayContentSettingsState();
    }
}

BoardController* BoardController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<BoardController>(qmlEngine, jsEngine);
}

bool BoardController::showServerWarning() const {
    return m_showServerWarning;
}

bool BoardController::hasContinueWatching() const {
    return m_continueWatchingModel->count() > 0;
}

bool BoardController::hasSections() const {
    return m_sectionsModel->count() > 0;
}

bool BoardController::hasHiddenCatalogs() const {
    return m_boardTotal > m_boardVisibleCount;
}

bool BoardController::firstSyncComplete() const {
    return m_firstSyncComplete;
}

MediaCardListModel* BoardController::continueWatchingModel() const {
    return m_continueWatchingModel;
}

BoardSectionModel* BoardController::sectionsModel() const {
    return m_sectionsModel;
}

void BoardController::catalogVisible(int index) {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([index](const auto& session) { session.board_catalog_visible(index); });
}

void BoardController::selectItem(const QString& mediaId, const QString& mediaType, const QString& videoId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    const QByteArray typeUtf8 = mediaType.toUtf8();
    const QByteArray vidUtf8 = videoId.toUtf8();
    m_bridge->withActiveSession([&idUtf8, &typeUtf8, &vidUtf8](const auto& session) {
        session.board_select_item(toRustStr(idUtf8), toRustStr(typeUtf8), toRustStr(vidUtf8));
    });
}

void BoardController::playItem(const QString& mediaId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    m_bridge->withActiveSession([&idUtf8](const auto& session) { session.board_play_item(toRustStr(idUtf8)); });
}

void BoardController::removeContinueWatching(const QString& mediaId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray idUtf8 = mediaId.toUtf8();
    m_bridge->withActiveSession(
        [&idUtf8](const auto& session) { session.board_remove_continue_watching(toRustStr(idUtf8)); });
}

void BoardController::seeAllContinueWatching() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.board_see_all_continue_watching(); });
}

void BoardController::seeAllCatalog(int catalogIndex) {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([catalogIndex](const auto& session) { session.board_see_all_catalog(catalogIndex); });
}

void BoardController::dismissServerWarning() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.board_dismiss_server_warning(); });
}

void BoardController::dismissServerWarningOnReload() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.board_dismiss_server_warning_on_reload(); });
}

void BoardController::dismissServerWarningOnOpenSettings() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.board_dismiss_server_warning_on_open_settings(); });
}

void BoardController::handleBoardSynced(const BoardSyncState& state) {
    m_firstSyncComplete = state.firstSyncComplete;
    m_showServerWarning = state.showServerWarning;
    m_continueWatchingModel->setCards(state.continueWatching);

    QVector<BoardSectionEntry> catalogSections;
    catalogSections.reserve(state.sections.size());
    for (const auto& section : state.sections) {
        if (!section.isContinueWatching) {
            catalogSections.append(section);
        }
    }
    m_sectionsModel->setSections(catalogSections);
    emit boardChanged();
}

void BoardController::handleContentSettingsSynced(const ContentSettingsSyncState& state) {
    if (m_boardTotal == state.boardTotal && m_boardVisibleCount == state.boardVisible) {
        return;
    }
    m_boardTotal = state.boardTotal;
    m_boardVisibleCount = state.boardVisible;
    emit boardChanged();
}

void BoardController::handleProfileSwitchedCleanup() {
    m_firstSyncComplete = false;
    m_showServerWarning = false;
    m_continueWatchingModel->clear();
    m_sectionsModel->clear();
    resetContentSettingsCounts();
    emit boardChanged();
}

void BoardController::handleLoggedOut() {
    resetContentSettingsCounts();
}

void BoardController::resetContentSettingsCounts() {
    if (m_boardTotal == 0 && m_boardVisibleCount == 0) {
        return;
    }
    m_boardTotal = 0;
    m_boardVisibleCount = 0;
    emit boardChanged();
}

} // namespace stremio::qt
