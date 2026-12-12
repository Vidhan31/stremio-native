#include "SettingsController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

namespace stremio::qt {
namespace {

bool dispatchString(BridgeClient* bridge, const QString& value, const auto& call) {
    if (bridge == nullptr) {
        return false;
    }
    const QByteArray utf8 = value.toUtf8();
    return bridge->withActiveSession([&utf8, &call](const auto& session) { call(session, toRustStr(utf8)); });
}

QString acceptedRankingMode(const QString& mode) {
    if (mode == QStringLiteral("Quality") || mode == QStringLiteral("Smallest") || mode == QStringLiteral("Seeders") ||
        mode == QStringLiteral("Original")) {
        return mode;
    }
    return QStringLiteral("Smart");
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
        connect(m_bridge, &BridgeClient::rankingSettingsUpdated, this, &SettingsController::handleRankingSettings);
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

bool SettingsController::thumbnailPreviewsEnabled() const {
    return m_thumbnailPreviewsEnabled;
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

QStringList SettingsController::rankingModeOptions() const {
    return m_rankingModeOptions;
}

QString SettingsController::rankingMode() const {
    return m_rankingMode;
}

bool SettingsController::showFilteredStreams() const {
    return m_showFilteredStreams;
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

void SettingsController::setThumbnailPreviews(bool enabled) {
    if (!m_bridge.isNull() && m_bridge->withActiveSession([enabled](const auto& session) {
            session.settings_change_thumbnail_previews(enabled);
        }) &&
        m_thumbnailPreviewsEnabled != enabled) {
        m_thumbnailPreviewsEnabled = enabled;
        emit bootstrapChanged();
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

void SettingsController::setRankingMode(const QString& mode) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = mode.toUtf8();
    if (m_bridge->withActiveSession(
            [&utf8](const auto& session) { session.stream_ranking_mode_changed(toRustStr(utf8)); })) {
        const QString accepted = acceptedRankingMode(mode);
        if (m_rankingMode != accepted) {
            m_rankingMode = accepted;
            emit rankingChanged();
        }
    }
}

void SettingsController::setShowFilteredStreams(bool show) {
    if (!m_bridge.isNull() &&
        m_bridge->withActiveSession([show](const auto& session) { session.stream_show_filtered_changed(show); }) &&
        m_showFilteredStreams != show) {
        m_showFilteredStreams = show;
        emit rankingChanged();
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
    if (ok && gb > 0) {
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
    m_thumbnailPreviewsEnabled = state.thumbnailPreviewsEnabled;
    emit bootstrapChanged();
}

void SettingsController::handleStreamingServerConfigUpdated(const StreamingServerConfigState& state) {
    m_cacheSize = state.cacheSize;
    m_seedingEnabled = state.seeding;
    m_dhtEnabled = state.dht;
    m_pexEnabled = state.pex;
    m_lsdEnabled = state.lsd;
    m_serverVersion = state.serverVersion;
    m_torrentProfile = state.torrentProfile;
    emit streamingChanged();
}

void SettingsController::handleRankingSettings(const QString& mode, bool showFiltered) {
    const QString accepted = acceptedRankingMode(mode);
    if (m_rankingMode == accepted && m_showFilteredStreams == showFiltered) {
        return;
    }
    m_rankingMode = accepted;
    m_showFilteredStreams = showFiltered;
    emit rankingChanged();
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
    m_interfaceLanguageOptions.clear();
    m_thumbnailPreviewsEnabled = false;
    m_cacheSize.clear();
    m_seedingEnabled = false;
    m_dhtEnabled = false;
    m_pexEnabled = false;
    m_lsdEnabled = false;
    m_serverVersion.clear();
    m_torrentProfile.clear();
    m_rankingMode = QStringLiteral("Smart");
    m_showFilteredStreams = false;
    emit settingsChanged();
    emit bootstrapChanged();
    emit streamingChanged();
    emit rankingChanged();
}

} // namespace stremio::qt
