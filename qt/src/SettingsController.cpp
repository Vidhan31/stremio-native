#include "SettingsController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

#include <cmath>

namespace stremio::qt {
namespace {

bool dispatchString(BridgeClient* bridge, const QString& value, const auto& call) {
    if (bridge == nullptr) {
        return false;
    }
    const QByteArray utf8 = value.toUtf8();
    return bridge->withActiveSession([&utf8, &call](const auto& session) { call(session, toRustStr(utf8)); });
}

} // namespace

SettingsController::SettingsController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::settingsSynced, this, &SettingsController::handleSettingsSynced);
        connect(m_bridge, &BridgeClient::settingsBootstrapped, this, &SettingsController::handleSettingsBootstrapped);
        connect(m_bridge, &BridgeClient::streamingServerConfigUpdated, this,
                &SettingsController::handleStreamingServerConfigUpdated);
        connect(m_bridge, &BridgeClient::torrentCacheSizeUpdated, this, &SettingsController::handleTorrentCacheSize);
        connect(m_bridge, &BridgeClient::profileSwitchedCleanup, this, &SettingsController::handleProfileReset);
        connect(m_bridge, &BridgeClient::loggedOut, this, &SettingsController::handleProfileReset);
        m_bridge->replaySettingsState();
    }
}

SettingsController* SettingsController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<SettingsController>(qmlEngine, jsEngine);
}

QString SettingsController::interfaceLanguage() const {
    return m_interfaceLanguage;
}

QString SettingsController::subtitlesLanguage() const {
    return m_subtitlesLanguage;
}

QString SettingsController::audioLanguage() const {
    return m_audioLanguage;
}

bool SettingsController::hardwareAcceleration() const {
    return m_hardwareAcceleration;
}

bool SettingsController::bingeWatching() const {
    return m_bingeWatching;
}

bool SettingsController::discordRpcEnabled() const {
    return m_discordRpcEnabled;
}

bool SettingsController::hideSpoilers() const {
    return m_hideSpoilers;
}

bool SettingsController::gamepadSupport() const {
    return m_gamepadSupport;
}

bool SettingsController::traktAuthenticated() const {
    return m_traktAuthenticated;
}

QStringList SettingsController::streamingServerUrls() const {
    return m_streamingServerUrls;
}

QString SettingsController::streamingHttpsEndpoint() const {
    return m_streamingHttpsEndpoint;
}

QString SettingsController::streamingTranscodeProfile() const {
    return m_streamingTranscodeProfile;
}

QStringList SettingsController::interfaceLanguageOptions() const {
    return m_interfaceLanguageOptions;
}

QString SettingsController::cacheSize() const {
    return m_cacheSize;
}

bool SettingsController::seedingEnabled() const {
    return m_seedingEnabled;
}

bool SettingsController::dhtEnabled() const {
    return m_dhtEnabled;
}

bool SettingsController::pexEnabled() const {
    return m_pexEnabled;
}

bool SettingsController::lsdEnabled() const {
    return m_lsdEnabled;
}

QString SettingsController::serverVersion() const {
    return m_serverVersion;
}

QString SettingsController::torrentProfile() const {
    return m_torrentProfile;
}

QStringList SettingsController::torrentProfileOptions() const {
    return m_torrentProfileOptions;
}

void SettingsController::changeInterfaceLanguage(const QString& lang) {
    dispatchString(m_bridge.data(), lang,
                   [](const auto& session, rust::Str value) { session.settings_change_interface_language(value); });
}

void SettingsController::changeSubtitlesLanguage(const QString& lang) {
    dispatchString(m_bridge.data(), lang,
                   [](const auto& session, rust::Str value) { session.settings_change_subtitles_language(value); });
}

void SettingsController::changeAudioLanguage(const QString& lang) {
    dispatchString(m_bridge.data(), lang,
                   [](const auto& session, rust::Str value) { session.settings_change_audio_language(value); });
}

void SettingsController::changeTorrentProfile(const QString& profile) {
    dispatchString(m_bridge.data(), profile,
                   [](const auto& session, rust::Str value) { session.settings_change_torrent_profile(value); });
}

void SettingsController::setHardwareAcceleration(bool enabled) {
    if (!m_bridge.isNull() && m_bridge->withActiveSession([enabled](const auto& session) {
            session.settings_change_hardware_acceleration(enabled);
        }) &&
        m_hardwareAcceleration != enabled) {
        m_hardwareAcceleration = enabled;
        emit settingsChanged();
    }
}

void SettingsController::setBingeWatching(bool enabled) {
    if (!m_bridge.isNull() && m_bridge->withActiveSession([enabled](const auto& session) {
            session.settings_change_binge_watching(enabled);
        }) &&
        m_bingeWatching != enabled) {
        m_bingeWatching = enabled;
        emit settingsChanged();
    }
}

void SettingsController::setDiscordRpcEnabled(bool enabled) {
    if (!m_bridge.isNull() && m_bridge->withActiveSession([enabled](const auto& session) {
            session.settings_change_discord_rpc_enabled(enabled);
        }) &&
        m_discordRpcEnabled != enabled) {
        m_discordRpcEnabled = enabled;
        emit settingsChanged();
    }
}

void SettingsController::setHideSpoilers(bool enabled) {
    if (!m_bridge.isNull() && m_bridge->withActiveSession([enabled](const auto& session) {
            session.settings_change_hide_spoilers(enabled);
        }) &&
        m_hideSpoilers != enabled) {
        m_hideSpoilers = enabled;
        emit settingsChanged();
    }
}

void SettingsController::setGamepadSupport(bool enabled) {
    if (!m_bridge.isNull() && m_bridge->withActiveSession([enabled](const auto& session) {
            session.settings_change_gamepad_support(enabled);
        }) &&
        m_gamepadSupport != enabled) {
        m_gamepadSupport = enabled;
        emit settingsChanged();
    }
}

void SettingsController::setSeedingEnabled(bool enabled) {
    if (!m_bridge.isNull() && m_bridge->withActiveSession([enabled](const auto& session) {
            session.settings_change_seeding_enabled(enabled);
        }) &&
        m_seedingEnabled != enabled) {
        m_seedingEnabled = enabled;
        emit streamingChanged();
    }
}

void SettingsController::setDhtEnabled(bool enabled) {
    if (!m_bridge.isNull() &&
        m_bridge->withActiveSession([enabled](const auto& session) { session.settings_change_dht_enabled(enabled); }) &&
        m_dhtEnabled != enabled) {
        m_dhtEnabled = enabled;
        emit streamingChanged();
    }
}

void SettingsController::setPexEnabled(bool enabled) {
    if (!m_bridge.isNull() &&
        m_bridge->withActiveSession([enabled](const auto& session) { session.settings_change_pex_enabled(enabled); }) &&
        m_pexEnabled != enabled) {
        m_pexEnabled = enabled;
        emit streamingChanged();
    }
}

void SettingsController::setLsdEnabled(bool enabled) {
    if (!m_bridge.isNull() &&
        m_bridge->withActiveSession([enabled](const auto& session) { session.settings_change_lsd_enabled(enabled); }) &&
        m_lsdEnabled != enabled) {
        m_lsdEnabled = enabled;
        emit streamingChanged();
    }
}

void SettingsController::clearSearchHistory() {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession([](const auto& session) { session.settings_clear_search_history(); });
    }
}

void SettingsController::toggleTrakt() {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession([](const auto& session) { session.settings_toggle_trakt(); });
    }
}

void SettingsController::exportData() {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession([](const auto& session) { session.export_account_data(); });
    }
}

void SettingsController::addStreamingServerUrl(const QString& value) {
    dispatchString(m_bridge.data(), value,
                   [](const auto& session, rust::Str url) { session.settings_add_streaming_server_url(url); });
}

void SettingsController::deleteStreamingServerUrl(const QString& value) {
    dispatchString(m_bridge.data(), value,
                   [](const auto& session, rust::Str url) { session.settings_delete_streaming_server_url(url); });
}

void SettingsController::changeStreamingHttpsEndpoint(const QString& value) {
    dispatchString(m_bridge.data(), value, [](const auto& session, rust::Str endpoint) {
        session.settings_change_streaming_https_endpoint(endpoint);
    });
}

void SettingsController::changeStreamingTranscodeProfile(const QString& value) {
    dispatchString(m_bridge.data(), value, [](const auto& session, rust::Str profile) {
        session.settings_change_streaming_transcode_profile(profile);
    });
}

void SettingsController::applyCacheSettings(double gb) {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession(
            [gb](const auto& session) { session.settings_apply_cache_settings(static_cast<float>(gb)); });
    }
}

void SettingsController::applyCacheSettingsText(const QString& text) {
    bool ok = false;
    const double gb = text.toDouble(&ok);
    // Zero disables caching in the streaming server, so accept it
    // alongside positive sizes; reject negative or non-finite input.
    if (ok && std::isfinite(gb) && gb >= 0) {
        applyCacheSettings(gb);
    }
}

void SettingsController::handleSettingsSynced(const SettingsSyncState& state) {
    m_interfaceLanguage = state.interfaceLanguage;
    m_subtitlesLanguage = state.subtitlesLanguage;
    m_audioLanguage = state.audioLanguage;
    m_hardwareAcceleration = state.hardwareAcceleration;
    m_bingeWatching = state.bingeWatching;
    m_discordRpcEnabled = state.discordRpcEnabled;
    m_hideSpoilers = state.hideSpoilers;
    m_gamepadSupport = state.gamepadSupport;
    m_traktAuthenticated = state.traktAuthenticated;
    m_streamingServerUrls = state.streamingServerUrls;
    m_streamingHttpsEndpoint = state.streamingHttpsEndpoint;
    m_streamingTranscodeProfile = state.streamingTranscodeProfile;
    emit settingsChanged();
}

void SettingsController::handleSettingsBootstrapped(const SettingsBootstrapState& state) {
    m_interfaceLanguageOptions = state.interfaceLanguageOptions;
    emit bootstrapChanged();
}

void SettingsController::handleStreamingServerConfigUpdated(const StreamingServerConfigState& state) {
    m_cacheSize = state.cacheSize;
    m_seedingEnabled = state.seeding;
    m_dhtEnabled = state.dht;
    m_pexEnabled = state.pex;
    m_lsdEnabled = state.lsd;
    m_serverVersion = state.serverVersion;
    // Rust reports display labels ("Ultra Fast"); the picker options
    // are normalized ids ("ultrafast"), so map labels onto them.
    QString torrentProfile = state.torrentProfile.trimmed().toLower();
    torrentProfile.remove(QLatin1Char(' '));
    m_torrentProfile = torrentProfile;
    emit streamingChanged();
}

void SettingsController::handleTorrentCacheSize(const QString& cacheSize) {
    m_cacheSize = cacheSize;
    emit streamingChanged();
}

void SettingsController::handleProfileReset() {
    m_interfaceLanguage.clear();
    m_subtitlesLanguage.clear();
    m_audioLanguage.clear();
    m_hardwareAcceleration = false;
    m_bingeWatching = false;
    m_discordRpcEnabled = false;
    m_hideSpoilers = false;
    m_gamepadSupport = false;
    m_traktAuthenticated = false;
    m_streamingServerUrls.clear();
    m_streamingHttpsEndpoint.clear();
    m_streamingTranscodeProfile.clear();
    // The bootstrap language options and the streaming-server config
    // are startup/server-global snapshots that are not re-sent on a
    // profile switch, so keep them instead of blanking the page
    // until restart.
    emit settingsChanged();
    emit bootstrapChanged();
    emit streamingChanged();
}

} // namespace stremio::qt
