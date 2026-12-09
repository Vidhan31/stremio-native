#include "NavigationState.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

namespace stremio::qt {

NavigationState::NavigationState(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::navigationChanged, this, &NavigationState::handleNavigationChanged);
        connect(m_bridge, &BridgeClient::selectTabRequested, this, &NavigationState::handleSelectTabRequested);
        connect(m_bridge, &BridgeClient::selectLibraryContinueWatchingRequested, this,
                [this]() { selectTab(LibraryTab); });
        m_bridge->replayNavigationState();
    }
}

NavigationState* NavigationState::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<NavigationState>(qmlEngine, jsEngine);
}

int NavigationState::activeTab() const {
    return m_state.activeTab;
}

bool NavigationState::showDetails() const {
    return m_state.showDetails;
}

bool NavigationState::showPlayer() const {
    return m_state.showPlayer;
}

bool NavigationState::showAddonDetails() const {
    return m_state.showAddonDetails;
}

bool NavigationState::canGoBack() const {
    return m_state.canGoBack;
}

bool NavigationState::canGoForward() const {
    return m_state.canGoForward;
}

QString NavigationState::searchQuery() const {
    return m_state.searchQuery;
}

QString NavigationState::discoverPreviewId() const {
    return m_state.discoverPreviewId;
}

QString NavigationState::detailsMediaId() const {
    return m_state.detailsMediaId;
}

void NavigationState::selectTab(int tab) {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([tab](const auto& session) { session.select_tab(tab); });
}

void NavigationState::back() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.navigate_back(); });
}

void NavigationState::forward() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.navigate_forward(); });
}

void NavigationState::handleNavigationChanged(const NavigationSnapshotState& state) {
    m_state = state;
    emit stateChanged();
}

void NavigationState::handleSelectTabRequested(int tab) {
    selectTab(tab);
}

} // namespace stremio::qt
