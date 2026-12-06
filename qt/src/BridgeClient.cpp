#include "BridgeClient.h"

#include "BridgeCallbacks.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>
#include <QCoreApplication>
#include <QMetaObject>
#include <QThread>
#include <QVariantMap>

#include <atomic>
#include <cstddef>
#include <exception>
#include <mutex>
#include <optional>
#include <unordered_map>
#include <utility>

namespace stremio::qt {

struct CallbackAccess {
    static void invokeLoading(BridgeClient* client, std::size_t receiver, bool loading) {
        client->handleRustLoading(receiver, loading);
    }

    static void invokeSessionStarted(BridgeClient* client, std::size_t receiver, bool ok, const QString& error) {
        client->handleRustSessionStarted(receiver, ok, error);
    }

    static void invokeLocalProfilesUpdated(BridgeClient* client, std::size_t receiver, const QVariantList& profiles,
                                           const QString& selectedId) {
        client->handleRustLocalProfilesUpdated(receiver, profiles, selectedId);
    }

    static void invokeProfilePickerState(BridgeClient* client, std::size_t receiver, bool open, const QString& error) {
        client->handleRustProfilePickerState(receiver, open, error);
    }

    static void invokeQuit(BridgeClient* client) { client->handleRustQuit(); }
};

namespace {

struct ReceiverEntry {
    std::mutex mutex;
    BridgeClient* client = nullptr;
};

std::mutex& registryMutex() {
    static std::mutex mutex;
    return mutex;
}

std::unordered_map<std::size_t, std::shared_ptr<ReceiverEntry>>& receiverRegistry() {
    static std::unordered_map<std::size_t, std::shared_ptr<ReceiverEntry>> registry;
    return registry;
}

std::size_t registerReceiver(BridgeClient* client) {
    static std::atomic<std::size_t> nextToken {1};
    const std::size_t token = nextToken.fetch_add(1, std::memory_order_relaxed);
    auto entry = std::make_shared<ReceiverEntry>();
    entry->client = client;

    std::lock_guard<std::mutex> lock(registryMutex());
    receiverRegistry().emplace(token, std::move(entry));
    return token;
}

void unregisterReceiver(std::size_t token) {
    if (token == 0) {
        return;
    }

    std::shared_ptr<ReceiverEntry> entry;
    {
        std::lock_guard<std::mutex> lock(registryMutex());
        auto& registry = receiverRegistry();
        if (const auto it = registry.find(token); it != registry.end()) {
            entry = std::move(it->second);
            registry.erase(it);
        }
    }

    if (entry) {
        std::lock_guard<std::mutex> entryLock(entry->mutex);
        entry->client = nullptr;
    }
}

std::shared_ptr<ReceiverEntry> lookupReceiver(std::size_t token) {
    if (token == 0) {
        return nullptr;
    }
    std::lock_guard<std::mutex> lock(registryMutex());
    const auto& registry = receiverRegistry();
    if (const auto it = registry.find(token); it != registry.end()) {
        return it->second;
    }
    return nullptr;
}

QString fromRustString(const rust::String& value) {
    return QString::fromUtf8(value.data(), static_cast<qsizetype>(value.size()));
}

QString fromRustStr(rust::Str value) {
    return QString::fromUtf8(value.data(), static_cast<qsizetype>(value.size()));
}

} // namespace

struct BridgeClient::Impl {
    std::optional<rust::Box<stremio::bridge::SessionHandle>> session;
    std::size_t receiverToken = 0;
    bool shuttingDown = false;
};

BridgeClient::BridgeClient(QObject* parent)
    : QObject(parent)
    , m_impl(std::make_unique<Impl>())
    , m_sessionStatus(QStringLiteral("Session not started")) {
    const auto info = stremio::bridge::bridge_info();
    m_bridgeVersion = fromRustString(info.version);
    m_rustTarget = fromRustString(info.target);
    m_greeting = fromRustString(info.greeting);
    m_lastPong = ping(QStringLiteral("Qt 6.12 ready"));

    if (QCoreApplication* app = QCoreApplication::instance()) {
        connect(app, &QCoreApplication::aboutToQuit, this, [this]() { shutdownSession(); }, Qt::DirectConnection);
    }
}

BridgeClient::~BridgeClient() {
    shutdownSession();
}

QString BridgeClient::bridgeVersion() const {
    return m_bridgeVersion;
}

QString BridgeClient::rustTarget() const {
    return m_rustTarget;
}

QString BridgeClient::greeting() const {
    return m_greeting;
}

QString BridgeClient::lastPong() const {
    return m_lastPong;
}

bool BridgeClient::loading() const {
    return m_loading;
}

bool BridgeClient::loadingUiThreadVerified() const {
    return m_loadingUiThreadVerified;
}

bool BridgeClient::sessionReady() const {
    return m_sessionReady;
}

bool BridgeClient::sessionShutDown() const {
    return m_sessionShutDown;
}

QString BridgeClient::sessionStatus() const {
    return m_sessionStatus;
}

QString BridgeClient::sessionError() const {
    return m_sessionError;
}

bool BridgeClient::profilePickerOpen() const {
    return m_profilePickerOpen;
}

QString BridgeClient::profilePickerError() const {
    return m_profilePickerError;
}

QVariantList BridgeClient::localProfiles() const {
    return m_localProfiles;
}

QString BridgeClient::selectedProfileId() const {
    return m_selectedProfileId;
}

QString BridgeClient::ping(const QString& message) {
    const QByteArray utf8 = message.toUtf8();
    const rust::Str rustStr(utf8.constData(), static_cast<std::size_t>(utf8.size()));
    const QString reply = fromRustString(stremio::bridge::ping(rustStr));
    if (reply != m_lastPong) {
        m_lastPong = reply;
        emit lastPongChanged();
    }
    return reply;
}

void BridgeClient::startSession() {
    if (m_impl->session.has_value() || m_impl->shuttingDown) {
        return;
    }

    m_sessionShutDown = false;
    m_sessionReady = false;
    m_sessionError.clear();
    m_profilePickerOpen = false;
    m_profilePickerError.clear();
    m_sessionStatus = QStringLiteral("Starting AppSession...");
    emit profilePickerChanged();
    emit sessionStateChanged();

    const std::size_t token = registerReceiver(this);
    m_impl->receiverToken = token;

    try {
        m_impl->session.emplace(stremio::bridge::start_session(token));
    } catch (const std::exception& error) {
        unregisterReceiver(token);
        m_impl->receiverToken = 0;
        m_sessionError = QString::fromUtf8(error.what());
        m_sessionStatus = QStringLiteral("Session failed to start: %1").arg(m_sessionError);
        emit sessionStateChanged();
    }
}

void BridgeClient::selectProfile(const QString& profileId, const QString& pin) {
    if (!m_impl->session.has_value()) {
        m_profilePickerError = QStringLiteral("Session is not active");
        emit profilePickerChanged();
        return;
    }

    const QByteArray profileUtf8 = profileId.toUtf8();
    const QByteArray pinUtf8 = pin.toUtf8();
    const rust::Str rustProfile(profileUtf8.constData(), static_cast<std::size_t>(profileUtf8.size()));
    const rust::Str rustPin(pinUtf8.constData(), static_cast<std::size_t>(pinUtf8.size()));
    try {
        (*m_impl->session)->select_profile(rustProfile, rustPin);
    } catch (const std::exception& error) {
        m_profilePickerError = QString::fromUtf8(error.what());
        emit profilePickerChanged();
    }
}

void BridgeClient::shutdownSession() {
    if (m_impl->shuttingDown) {
        return;
    }
    m_impl->shuttingDown = true;

    const std::size_t token = std::exchange(m_impl->receiverToken, 0);
    unregisterReceiver(token);

    if (!m_impl->session.has_value()) {
        m_impl->shuttingDown = false;
        return;
    }

    auto session = std::move(*m_impl->session);
    m_impl->session.reset();

    try {
        stremio::bridge::shutdown_session(std::move(session));
        m_sessionReady = false;
        m_sessionShutDown = true;
        m_sessionStatus = QStringLiteral("AppSession shut down cleanly");
    } catch (const std::exception& error) {
        m_sessionReady = false;
        m_sessionShutDown = true;
        m_sessionError = QString::fromUtf8(error.what());
        m_sessionStatus = QStringLiteral("Session shutdown reported error: %1").arg(m_sessionError);
    }

    m_impl->shuttingDown = false;
    if (m_profilePickerOpen || !m_profilePickerError.isEmpty()) {
        m_profilePickerOpen = false;
        m_profilePickerError.clear();
        emit profilePickerChanged();
    }
    emit sessionStateChanged();
}

void BridgeClient::handleRustLoading(std::size_t receiver, bool loading) {
    if (receiver != m_impl->receiverToken) {
        return;
    }
    const bool onUiThread = (QThread::currentThread() == thread());
    m_loading = loading;
    m_loadingUiThreadVerified = onUiThread;
    emit loadingChanged();
}

void BridgeClient::handleRustSessionStarted(std::size_t receiver, bool ok, const QString& error) {
    if (receiver != m_impl->receiverToken) {
        return;
    }
    if (ok) {
        m_sessionReady = true;
        m_sessionError.clear();
        m_sessionStatus = QStringLiteral("AppSession running (Tokio + Turso + stream-server)");
    } else {
        m_sessionReady = false;
        m_sessionError = error;
        m_sessionStatus = QStringLiteral("AppSession startup failed: %1").arg(error);
    }
    emit sessionStateChanged();
}

void BridgeClient::handleRustLocalProfilesUpdated(std::size_t receiver, const QVariantList& profiles,
                                                  const QString& selectedId) {
    if (receiver != m_impl->receiverToken) {
        return;
    }
    m_localProfiles = profiles;
    m_selectedProfileId = selectedId;
    emit localProfilesChanged();
}

void BridgeClient::handleRustProfilePickerState(std::size_t receiver, bool open, const QString& error) {
    if (receiver != m_impl->receiverToken) {
        return;
    }
    m_profilePickerOpen = open;
    m_profilePickerError = error;
    emit profilePickerChanged();
}

void BridgeClient::handleRustQuit() {
    shutdownSession();
    QCoreApplication::quit();
}

} // namespace stremio::qt

namespace stremio::bridge {

void on_ui_loading(std::size_t receiver, bool loading) {
    const auto entry = stremio::qt::lookupReceiver(receiver);
    if (!entry) {
        return;
    }
    std::lock_guard<std::mutex> lock(entry->mutex);
    if (entry->client == nullptr) {
        return;
    }
    auto* client = entry->client;
    QMetaObject::invokeMethod(
        client,
        [client, receiver, loading]() { stremio::qt::CallbackAccess::invokeLoading(client, receiver, loading); },
        Qt::QueuedConnection);
}

void on_session_started(std::size_t receiver, bool ok, rust::Str error) {
    const auto entry = stremio::qt::lookupReceiver(receiver);
    if (!entry) {
        return;
    }
    const QString errorMessage = stremio::qt::fromRustStr(error);
    std::lock_guard<std::mutex> lock(entry->mutex);
    if (entry->client == nullptr) {
        return;
    }
    auto* client = entry->client;
    QMetaObject::invokeMethod(
        client,
        [client, receiver, ok, errorMessage]() {
            stremio::qt::CallbackAccess::invokeSessionStarted(client, receiver, ok, errorMessage);
        },
        Qt::QueuedConnection);
}

void on_local_profiles_updated(std::size_t receiver, rust::Slice<const ProfileItem> profiles, rust::Str selected_id) {
    const auto entry = stremio::qt::lookupReceiver(receiver);
    if (!entry) {
        return;
    }
    QVariantList profileList;
    profileList.reserve(static_cast<qsizetype>(profiles.size()));
    for (const auto& item : profiles) {
        QVariantMap map;
        map.insert(QStringLiteral("id"), stremio::qt::fromRustString(item.id));
        map.insert(QStringLiteral("name"), stremio::qt::fromRustString(item.name));
        map.insert(QStringLiteral("avatar"), stremio::qt::fromRustString(item.avatar));
        map.insert(QStringLiteral("role"), stremio::qt::fromRustString(item.role));
        map.insert(QStringLiteral("hasPin"), item.has_pin);
        profileList.append(std::move(map));
    }
    const QString selectedId = stremio::qt::fromRustStr(selected_id);
    std::lock_guard<std::mutex> lock(entry->mutex);
    if (entry->client == nullptr) {
        return;
    }
    auto* client = entry->client;
    QMetaObject::invokeMethod(
        client,
        [client, receiver, profileList = std::move(profileList), selectedId]() {
            stremio::qt::CallbackAccess::invokeLocalProfilesUpdated(client, receiver, profileList, selectedId);
        },
        Qt::QueuedConnection);
}

void on_profile_picker_state(std::size_t receiver, bool open, rust::Str error) {
    const auto entry = stremio::qt::lookupReceiver(receiver);
    if (!entry) {
        return;
    }
    const QString errorMessage = stremio::qt::fromRustStr(error);
    std::lock_guard<std::mutex> lock(entry->mutex);
    if (entry->client == nullptr) {
        return;
    }
    auto* client = entry->client;
    QMetaObject::invokeMethod(
        client,
        [client, receiver, open, errorMessage]() {
            stremio::qt::CallbackAccess::invokeProfilePickerState(client, receiver, open, errorMessage);
        },
        Qt::QueuedConnection);
}

void on_ui_quit(std::size_t receiver) {
    const auto entry = stremio::qt::lookupReceiver(receiver);
    if (!entry) {
        return;
    }
    std::lock_guard<std::mutex> lock(entry->mutex);
    if (entry->client == nullptr) {
        return;
    }
    auto* client = entry->client;
    QMetaObject::invokeMethod(
        client, [client]() { stremio::qt::CallbackAccess::invokeQuit(client); }, Qt::QueuedConnection);
}

} // namespace stremio::bridge
