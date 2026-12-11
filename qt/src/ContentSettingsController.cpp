#include "ContentSettingsController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

#include <cstdint>

namespace stremio::qt {

ContentSettingsController::ContentSettingsController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_itemsModel(new ContentSettingsModel(this)) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::contentSettingsSynced, this,
                &ContentSettingsController::handleContentSettingsSynced);
        connect(m_bridge, &BridgeClient::contentSettingsSyncError, this,
                &ContentSettingsController::handleContentSettingsSyncError);
        connect(m_bridge, &BridgeClient::profileSwitchedCleanup, this,
                &ContentSettingsController::handleProfileSwitchedCleanup);
        connect(m_bridge, &BridgeClient::loggedOut, this, &ContentSettingsController::handleLoggedOut);
        m_bridge->replayContentSettingsState();
    }
}

ContentSettingsController* ContentSettingsController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<ContentSettingsController>(qmlEngine, jsEngine);
}

bool ContentSettingsController::canCustomize() const {
    return m_canCustomize;
}

bool ContentSettingsController::authenticated() const {
    return m_authenticated;
}

QString ContentSettingsController::targetProfileId() const {
    return m_targetProfileId;
}

QString ContentSettingsController::targetProfileName() const {
    return m_targetProfileName;
}

QString ContentSettingsController::activeGroup() const {
    return m_activeGroup;
}

QString ContentSettingsController::searchQuery() const {
    return m_searchQuery;
}

ContentSettingsModel* ContentSettingsController::itemsModel() const {
    return m_itemsModel;
}

int ContentSettingsController::boardCount() const {
    return m_boardCount;
}

int ContentSettingsController::boardVisibleCount() const {
    return m_boardVisibleCount;
}

int ContentSettingsController::searchCount() const {
    return m_searchCount;
}

int ContentSettingsController::searchVisibleCount() const {
    return m_searchVisibleCount;
}

int ContentSettingsController::streamsCount() const {
    return m_streamsCount;
}

int ContentSettingsController::streamsVisibleCount() const {
    return m_streamsVisibleCount;
}

QString ContentSettingsController::syncError() const {
    return m_syncError;
}

bool ContentSettingsController::dialogOpen() const {
    return m_dialogOpen;
}

void ContentSettingsController::open() {
    openForGroup(m_activeGroup);
}

void ContentSettingsController::openForGroup(const QString& group) {
    if (isValidGroup(group)) {
        setActiveGroup(group);
    }
    if (!m_dialogOpen) {
        m_dialogOpen = true;
        emit dialogOpenChanged();
    }
    emit openRequested(m_activeGroup);
}

void ContentSettingsController::close() {
    if (!m_dialogOpen) {
        return;
    }
    m_dialogOpen = false;
    emit dialogOpenChanged();
}

void ContentSettingsController::setActiveGroup(const QString& group) {
    if (!isValidGroup(group) || m_activeGroup == group) {
        return;
    }
    m_activeGroup = group;
    emit activeGroupChanged();
    refreshModelGroup();
}

void ContentSettingsController::setSearchQuery(const QString& query) {
    if (m_searchQuery == query) {
        return;
    }
    m_searchQuery = query;
    emit searchQueryChanged();
    m_itemsModel->setSearchQuery(query);
}

void ContentSettingsController::moveItemUp(const QString& key) {
    const ContentSettingsItemEntry* item = findItem(key);
    if (item == nullptr || item->position <= 0) {
        return;
    }
    dispatchMove(key, static_cast<std::uint32_t>(item->position - 1));
}

void ContentSettingsController::moveItemDown(const QString& key) {
    const ContentSettingsItemEntry* item = findItem(key);
    if (item == nullptr || item->position < 0 || item->position >= groupSize(item->group) - 1) {
        return;
    }
    dispatchMove(key, static_cast<std::uint32_t>(item->position + 1));
}

void ContentSettingsController::moveItemTo(const QString& key, int targetPosition) {
    if (targetPosition < 0) {
        targetPosition = 0;
    }
    dispatchMove(key, static_cast<std::uint32_t>(targetPosition));
}

void ContentSettingsController::setItemVisible(const QString& key, bool visible) {
    if (!m_canCustomize || m_bridge.isNull() || key.isEmpty()) {
        return;
    }
    const QByteArray keyUtf8 = key.toUtf8();
    m_bridge->withActiveSession(
        [&keyUtf8, visible](const auto& session) { session.set_content_visibility(toRustStr(keyUtf8), visible); });
}

void ContentSettingsController::setItemTitle(const QString& key, const QString& title) {
    if (!m_canCustomize || m_bridge.isNull() || key.isEmpty()) {
        return;
    }
    const QByteArray keyUtf8 = key.toUtf8();
    const QByteArray titleUtf8 = title.toUtf8();
    m_bridge->withActiveSession([&keyUtf8, &titleUtf8](const auto& session) {
        session.set_content_title(toRustStr(keyUtf8), toRustStr(titleUtf8));
    });
}

void ContentSettingsController::resetItemTitle(const QString& key) {
    setItemTitle(key, QString());
}

void ContentSettingsController::retrySync() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.retry_content_settings_sync(); });
}

void ContentSettingsController::setTargetProfile(const QString& profileId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray profileUtf8 = profileId.toUtf8();
    m_bridge->withActiveSession(
        [&profileUtf8](const auto& session) { session.set_content_settings_target(toRustStr(profileUtf8)); });
}

void ContentSettingsController::clearTargetProfile() {
    setTargetProfile(QString());
}

void ContentSettingsController::dismissSyncError() {
    if (m_syncError.isEmpty()) {
        return;
    }
    m_syncError.clear();
    emit syncErrorChanged();
}

void ContentSettingsController::handleContentSettingsSynced(const ContentSettingsSyncState& state) {
    m_canCustomize = state.canCustomize;
    m_authenticated = state.authenticated;
    m_targetProfileId = state.targetProfileId;
    m_targetProfileName = state.targetProfileName;
    m_items = state.items;
    m_boardCount = state.boardTotal;
    m_boardVisibleCount = state.boardVisible;
    m_searchCount = state.searchTotal;
    m_searchVisibleCount = state.searchVisible;
    m_streamsCount = state.streamsTotal;
    m_streamsVisibleCount = state.streamsVisible;
    refreshModelGroup();
    emit stateChanged();
}

void ContentSettingsController::handleContentSettingsSyncError(const QString& message) {
    if (m_syncError == message) {
        return;
    }
    m_syncError = message;
    emit syncErrorChanged();
}

void ContentSettingsController::handleProfileSwitchedCleanup() {
    resetState();
}

void ContentSettingsController::handleLoggedOut() {
    resetState();
}

void ContentSettingsController::resetState() {
    m_canCustomize = false;
    m_authenticated = false;
    m_targetProfileId.clear();
    m_targetProfileName.clear();
    m_items.clear();
    m_boardCount = 0;
    m_boardVisibleCount = 0;
    m_searchCount = 0;
    m_searchVisibleCount = 0;
    m_streamsCount = 0;
    m_streamsVisibleCount = 0;
    m_itemsModel->clear();
    const bool hadSearchQuery = !m_searchQuery.isEmpty();
    m_searchQuery.clear();
    if (hadSearchQuery) {
        emit searchQueryChanged();
    }
    if (!m_syncError.isEmpty()) {
        m_syncError.clear();
        emit syncErrorChanged();
    }
    if (m_dialogOpen) {
        m_dialogOpen = false;
        emit dialogOpenChanged();
    }
    emit stateChanged();
}

void ContentSettingsController::refreshModelGroup() {
    QVector<ContentSettingsItemEntry> groupItems;
    groupItems.reserve(m_items.size());
    for (const auto& item : m_items) {
        if (item.group == m_activeGroup) {
            groupItems.append(item);
        }
    }
    m_itemsModel->setGroupItems(groupItems);
}

void ContentSettingsController::dispatchMove(const QString& key, std::uint32_t targetPosition) {
    if (!m_canCustomize || m_bridge.isNull() || key.isEmpty()) {
        return;
    }
    const QByteArray keyUtf8 = key.toUtf8();
    m_bridge->withActiveSession([&keyUtf8, targetPosition](const auto& session) {
        session.move_content_item(toRustStr(keyUtf8), targetPosition);
    });
}

const ContentSettingsItemEntry* ContentSettingsController::findItem(const QString& key) const {
    for (const auto& item : m_items) {
        if (item.key == key) {
            return &item;
        }
    }
    return nullptr;
}

int ContentSettingsController::groupSize(const QString& group) const {
    int size = 0;
    for (const auto& item : m_items) {
        if (item.group == group) {
            ++size;
        }
    }
    return size;
}

bool ContentSettingsController::isValidGroup(const QString& group) {
    return group == QStringLiteral("Board") || group == QStringLiteral("Search") || group == QStringLiteral("Streams");
}

} // namespace stremio::qt
