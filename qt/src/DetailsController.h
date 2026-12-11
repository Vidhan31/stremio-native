#pragma once

#include "BridgeTypes.h"
#include "EpisodeListModel.h"
#include "StreamListModel.h"

#include <QList>
#include <QObject>
#include <QPointer>
#include <QString>
#include <QStringList>
#include <QtQml/qqmlregistration.h>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class DetailsController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(bool loading READ loading NOTIFY loadingChanged FINAL)
    Q_PROPERTY(bool hasContent READ hasContent NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString mediaId READ mediaId NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool isPreview READ isPreview NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString shareUrl READ shareUrl NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString title READ title NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString description READ description NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString year READ year NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString runtime READ runtime NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString rating READ rating NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString posterSource READ posterSource NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString logoSource READ logoSource NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString backgroundSource READ backgroundSource NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool hasTrailer READ hasTrailer NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString trailerSelectionId READ trailerSelectionId NOTIFY trailerChanged FINAL)
    Q_PROPERTY(QStringList genres READ genres NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QStringList cast READ cast NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QStringList directors READ directors NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool isInLibrary READ isInLibrary NOTIFY flagsChanged FINAL)
    Q_PROPERTY(bool isWatched READ isWatched NOTIFY flagsChanged FINAL)
    Q_PROPERTY(bool notificationsEnabled READ notificationsEnabled NOTIFY flagsChanged FINAL)
    Q_PROPERTY(bool isSeries READ isSeries NOTIFY detailsChanged FINAL)
    Q_PROPERTY(bool routeReset READ routeReset NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QList<int> seasons READ seasons NOTIFY detailsChanged FINAL)
    Q_PROPERTY(int activeSeason READ activeSeason NOTIFY seasonChanged FINAL)
    Q_PROPERTY(int activeEpisodeIdx READ activeEpisodeIdx NOTIFY detailsChanged FINAL)
    Q_PROPERTY(QString activeEpisodeId READ activeEpisodeId NOTIFY detailsChanged FINAL)
    Q_PROPERTY(int streamLoadingCount READ streamLoadingCount NOTIFY streamsChanged FINAL)
    Q_PROPERTY(QStringList providers READ providers NOTIFY streamsChanged FINAL)
    Q_PROPERTY(QString activeProvider READ activeProvider NOTIFY streamsChanged FINAL)
    Q_PROPERTY(QString rankingMode READ rankingMode NOTIFY rankingChanged FINAL)
    Q_PROPERTY(bool showFilteredStreams READ showFilteredStreams NOTIFY rankingChanged FINAL)
    Q_PROPERTY(QString rottenTomatoes READ rottenTomatoes NOTIFY ratingsChanged FINAL)
    Q_PROPERTY(QString metacritic READ metacritic NOTIFY ratingsChanged FINAL)
    Q_PROPERTY(QString letterboxd READ letterboxd NOTIFY ratingsChanged FINAL)
    Q_PROPERTY(QString anilist READ anilist NOTIFY ratingsChanged FINAL)
    Q_PROPERTY(QString kitsu READ kitsu NOTIFY ratingsChanged FINAL)
    Q_PROPERTY(bool userRatingSupported READ userRatingSupported NOTIFY userRatingChanged FINAL)
    Q_PROPERTY(bool userRatingLoading READ userRatingLoading NOTIFY userRatingChanged FINAL)
    Q_PROPERTY(QString userRating READ userRating NOTIFY userRatingChanged FINAL)
    Q_PROPERTY(QString userRatingError READ userRatingError NOTIFY userRatingChanged FINAL)
    Q_PROPERTY(QString playerOpeningTitle READ playerOpeningTitle NOTIFY playerOpeningChanged FINAL)
    Q_PROPERTY(QString playerOpeningStream READ playerOpeningStream NOTIFY playerOpeningChanged FINAL)
    Q_PROPERTY(stremio::qt::EpisodeListModel* episodesModel READ episodesModel CONSTANT FINAL)
    Q_PROPERTY(stremio::qt::StreamListModel* streamsModel READ streamsModel CONSTANT FINAL)

public:
    explicit DetailsController(BridgeClient* bridge, QObject* parent = nullptr);
    static DetailsController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    bool loading() const;
    bool hasContent() const;
    QString mediaId() const;
    bool isPreview() const;
    QString shareUrl() const;
    QString title() const;
    QString description() const;
    QString year() const;
    QString runtime() const;
    QString rating() const;
    QString posterSource() const;
    QString logoSource() const;
    QString backgroundSource() const;
    bool hasTrailer() const;
    QString trailerSelectionId() const;
    QStringList genres() const;
    QStringList cast() const;
    QStringList directors() const;
    bool isInLibrary() const;
    bool isWatched() const;
    bool notificationsEnabled() const;
    bool isSeries() const;
    bool routeReset() const;
    QList<int> seasons() const;
    int activeSeason() const;
    int activeEpisodeIdx() const;
    QString activeEpisodeId() const;
    int streamLoadingCount() const;
    QStringList providers() const;
    QString activeProvider() const;
    QString rankingMode() const;
    bool showFilteredStreams() const;
    QString rottenTomatoes() const;
    QString metacritic() const;
    QString letterboxd() const;
    QString anilist() const;
    QString kitsu() const;
    bool userRatingSupported() const;
    bool userRatingLoading() const;
    QString userRating() const;
    QString userRatingError() const;
    QString playerOpeningTitle() const;
    QString playerOpeningStream() const;
    EpisodeListModel* episodesModel() const;
    StreamListModel* streamsModel() const;

    Q_INVOKABLE void toggleLibrary();
    Q_INVOKABLE void toggleWatched();
    Q_INVOKABLE void toggleUserRating(const QString& rating);
    Q_INVOKABLE void clearUserRatingError();
    Q_INVOKABLE void openLink(const QString& category, const QString& name);
    Q_INVOKABLE void setNotificationsEnabled(bool enabled);
    Q_INVOKABLE void selectSeason(int season);
    Q_INVOKABLE void stepSeason(int direction);
    Q_INVOKABLE void selectEpisode(const QString& videoId);
    Q_INVOKABLE void selectManualEpisode(int season, int episode);
    Q_INVOKABLE void setEpisodeSearch(const QString& query);
    Q_INVOKABLE void toggleEpisodeWatched(const QString& videoId);
    Q_INVOKABLE void toggleSeasonWatched(int season);
    Q_INVOKABLE bool copyShareLink();
    Q_INVOKABLE void shareSocial(const QString& platform);
    Q_INVOKABLE void playTrailer();
    Q_INVOKABLE void playStream(const QString& streamId);
    Q_INVOKABLE void setActiveProvider(const QString& provider);
    Q_INVOKABLE void setRankingMode(const QString& mode);
    Q_INVOKABLE void setShowFilteredStreams(bool show);
    Q_INVOKABLE bool copyStreamLink(const QString& streamId);
    Q_INVOKABLE bool copyMagnetLink(const QString& streamId);
    Q_INVOKABLE void downloadStream(const QString& streamId);

signals:
    void loadingChanged();
    void detailsChanged();
    void flagsChanged();
    void seasonChanged();
    void trailerChanged();
    void streamsChanged();
    void rankingChanged();
    void ratingsChanged();
    void userRatingChanged();
    void playerOpeningChanged();

private:
    void handleLoadingChanged(bool loading);
    void handleNavigationChanged(const NavigationSnapshotState& state);
    void handleDetailsSynced(const DetailsSyncState& state);
    void handleLibraryFlagsUpdated(bool isInLibrary, bool isWatched, bool notificationsEnabled);
    void handleActiveSeasonChanged(int season);
    void handleTrailerIdUpdated(const QString& selectionId);
    void handleStreamsSynced(const QVector<StreamEntry>& streams, const QStringList& providers);
    void handleStreamLoadingCount(int count);
    void handleRankingSettings(const QString& mode, bool showFiltered);
    void handleRatingsCleared();
    void handleRatingsUpdated(const RatingsEntry& ratings);
    void handleDetailsUserRatingUpdated(const DetailsUserRatingState& rating);
    void handleLoggedOut();
    void handlePlayerOpening(const PlayerOpeningEntry& data);
    void handleProfileSwitchedCleanup();
    void applyStreamFilter();

    QPointer<BridgeClient> m_bridge;
    EpisodeListModel* m_episodesModel = nullptr;
    StreamListModel* m_streamsModel = nullptr;

    bool m_loading = false;
    bool m_showDetails = false;
    QString m_detailsMediaId;
    QString m_discoverPreviewId;
    DetailsSyncState m_details;
    QString m_trailerSelectionId;
    int m_streamLoadingCount = 0;
    QVector<StreamEntry> m_allStreams;
    QStringList m_providers;
    QString m_activeProvider = QStringLiteral("All");
    QString m_rankingMode = QStringLiteral("Smart");
    bool m_showFilteredStreams = false;
    RatingsEntry m_ratings;
    PlayerOpeningEntry m_playerOpening;
};

} // namespace stremio::qt
