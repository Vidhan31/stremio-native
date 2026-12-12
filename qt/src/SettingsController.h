#pragma once

#include "BridgeTypes.h"

#include <QObject>
#include <QPointer>
#include <QString>
#include <QStringList>
#include <QtQml/qqmlregistration.h>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class SettingsController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(QString interfaceLanguage READ interfaceLanguage NOTIFY settingsChanged FINAL)
    Q_PROPERTY(QString subtitlesLanguage READ subtitlesLanguage NOTIFY settingsChanged FINAL)
    Q_PROPERTY(QString audioLanguage READ audioLanguage NOTIFY settingsChanged FINAL)
    Q_PROPERTY(bool hardwareAcceleration READ hardwareAcceleration NOTIFY settingsChanged FINAL)
    Q_PROPERTY(bool bingeWatching READ bingeWatching NOTIFY settingsChanged FINAL)
    Q_PROPERTY(bool discordRpcEnabled READ discordRpcEnabled NOTIFY settingsChanged FINAL)
    Q_PROPERTY(bool hideSpoilers READ hideSpoilers NOTIFY settingsChanged FINAL)
    Q_PROPERTY(bool gamepadSupport READ gamepadSupport NOTIFY settingsChanged FINAL)
    Q_PROPERTY(bool traktAuthenticated READ traktAuthenticated NOTIFY settingsChanged FINAL)
    Q_PROPERTY(QStringList streamingServerUrls READ streamingServerUrls NOTIFY settingsChanged FINAL)
    Q_PROPERTY(QString streamingHttpsEndpoint READ streamingHttpsEndpoint NOTIFY settingsChanged FINAL)
    Q_PROPERTY(QString streamingTranscodeProfile READ streamingTranscodeProfile NOTIFY settingsChanged FINAL)
    Q_PROPERTY(QStringList interfaceLanguageOptions READ interfaceLanguageOptions NOTIFY bootstrapChanged FINAL)
    Q_PROPERTY(bool thumbnailPreviewsEnabled READ thumbnailPreviewsEnabled NOTIFY bootstrapChanged FINAL)
    Q_PROPERTY(QString cacheSize READ cacheSize NOTIFY streamingChanged FINAL)
    Q_PROPERTY(bool seedingEnabled READ seedingEnabled NOTIFY streamingChanged FINAL)
    Q_PROPERTY(bool dhtEnabled READ dhtEnabled NOTIFY streamingChanged FINAL)
    Q_PROPERTY(bool pexEnabled READ pexEnabled NOTIFY streamingChanged FINAL)
    Q_PROPERTY(bool lsdEnabled READ lsdEnabled NOTIFY streamingChanged FINAL)
    Q_PROPERTY(QString serverVersion READ serverVersion NOTIFY streamingChanged FINAL)
    Q_PROPERTY(QString torrentProfile READ torrentProfile NOTIFY streamingChanged FINAL)
    Q_PROPERTY(QStringList torrentProfileOptions READ torrentProfileOptions CONSTANT FINAL)
    Q_PROPERTY(QStringList rankingModeOptions READ rankingModeOptions CONSTANT FINAL)
    Q_PROPERTY(QString rankingMode READ rankingMode NOTIFY rankingChanged FINAL)
    Q_PROPERTY(bool showFilteredStreams READ showFilteredStreams NOTIFY rankingChanged FINAL)

public:
    explicit SettingsController(BridgeClient* bridge, QObject* parent = nullptr);
    static SettingsController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    QString interfaceLanguage() const;
    QString subtitlesLanguage() const;
    QString audioLanguage() const;
    bool hardwareAcceleration() const;
    bool bingeWatching() const;
    bool discordRpcEnabled() const;
    bool hideSpoilers() const;
    bool gamepadSupport() const;
    bool traktAuthenticated() const;
    QStringList streamingServerUrls() const;
    QString streamingHttpsEndpoint() const;
    QString streamingTranscodeProfile() const;
    QStringList interfaceLanguageOptions() const;
    bool thumbnailPreviewsEnabled() const;
    QString cacheSize() const;
    bool seedingEnabled() const;
    bool dhtEnabled() const;
    bool pexEnabled() const;
    bool lsdEnabled() const;
    QString serverVersion() const;
    QString torrentProfile() const;
    QStringList torrentProfileOptions() const;
    QStringList rankingModeOptions() const;
    QString rankingMode() const;
    bool showFilteredStreams() const;

    Q_INVOKABLE void changeInterfaceLanguage(const QString& lang);
    Q_INVOKABLE void changeSubtitlesLanguage(const QString& lang);
    Q_INVOKABLE void changeAudioLanguage(const QString& lang);
    Q_INVOKABLE void changeTorrentProfile(const QString& profile);
    Q_INVOKABLE void setHardwareAcceleration(bool enabled);
    Q_INVOKABLE void setThumbnailPreviews(bool enabled);
    Q_INVOKABLE void setBingeWatching(bool enabled);
    Q_INVOKABLE void setDiscordRpcEnabled(bool enabled);
    Q_INVOKABLE void setHideSpoilers(bool enabled);
    Q_INVOKABLE void setGamepadSupport(bool enabled);
    Q_INVOKABLE void setSeedingEnabled(bool enabled);
    Q_INVOKABLE void setDhtEnabled(bool enabled);
    Q_INVOKABLE void setPexEnabled(bool enabled);
    Q_INVOKABLE void setLsdEnabled(bool enabled);
    Q_INVOKABLE void setRankingMode(const QString& mode);
    Q_INVOKABLE void setShowFilteredStreams(bool show);
    Q_INVOKABLE void clearSearchHistory();
    Q_INVOKABLE void toggleTrakt();
    Q_INVOKABLE void exportData();
    Q_INVOKABLE void addStreamingServerUrl(const QString& value);
    Q_INVOKABLE void deleteStreamingServerUrl(const QString& value);
    Q_INVOKABLE void changeStreamingHttpsEndpoint(const QString& value);
    Q_INVOKABLE void changeStreamingTranscodeProfile(const QString& value);
    Q_INVOKABLE void applyCacheSettings(double gb);
    Q_INVOKABLE void applyCacheSettingsText(const QString& text);

signals:
    void settingsChanged();
    void bootstrapChanged();
    void streamingChanged();
    void rankingChanged();

private:
    void handleSettingsSynced(const SettingsSyncState& state);
    void handleSettingsBootstrapped(const SettingsBootstrapState& state);
    void handleStreamingServerConfigUpdated(const StreamingServerConfigState& state);
    void handleRankingSettings(const QString& mode, bool showFiltered);
    void handleProfileReset();

    QPointer<BridgeClient> m_bridge;
    QString m_interfaceLanguage;
    QString m_subtitlesLanguage;
    QString m_audioLanguage;
    bool m_hardwareAcceleration = false;
    bool m_bingeWatching = false;
    bool m_discordRpcEnabled = false;
    bool m_hideSpoilers = false;
    bool m_gamepadSupport = false;
    bool m_traktAuthenticated = false;
    QStringList m_streamingServerUrls;
    QString m_streamingHttpsEndpoint;
    QString m_streamingTranscodeProfile;
    QStringList m_interfaceLanguageOptions;
    bool m_thumbnailPreviewsEnabled = false;
    QString m_cacheSize;
    bool m_seedingEnabled = false;
    bool m_dhtEnabled = false;
    bool m_pexEnabled = false;
    bool m_lsdEnabled = false;
    QString m_serverVersion;
    QString m_torrentProfile;
    QStringList m_torrentProfileOptions = {QStringLiteral("default"), QStringLiteral("fast"),
                                           QStringLiteral("ultrafast")};
    QStringList m_rankingModeOptions = {QStringLiteral("Smart"), QStringLiteral("Quality"), QStringLiteral("Smallest"),
                                        QStringLiteral("Seeders"), QStringLiteral("Original")};
    QString m_rankingMode = QStringLiteral("Smart");
    bool m_showFilteredStreams = false;
};

} // namespace stremio::qt
