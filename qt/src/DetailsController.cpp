#include "DetailsController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "ThemeHelper.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

namespace stremio::qt {

namespace {

QString acceptedRankingMode(const QString& mode) {
    if (mode == QStringLiteral("Quality") || mode == QStringLiteral("Smallest") || mode == QStringLiteral("Seeders") ||
        mode == QStringLiteral("Original")) {
        return mode;
    }
    return QStringLiteral("Smart");
}

} // namespace

DetailsController::DetailsController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_episodesModel(new EpisodeListModel(this))
    , m_streamsModel(new StreamListModel(this)) {
    if (m_bridge != nullptr) {
        if (const auto nav = m_bridge->lastNavigation(); nav.has_value()) {
            handleNavigationChanged(*nav);
        }
        connect(m_bridge, &BridgeClient::navigationChanged, this, &DetailsController::handleNavigationChanged);
        connect(m_bridge, &BridgeClient::detailsLoadingChanged, this, &DetailsController::handleLoadingChanged);
        connect(m_bridge, &BridgeClient::detailsSynced, this, &DetailsController::handleDetailsSynced);
        connect(m_bridge, &BridgeClient::detailsUserRatingUpdated, this,
                &DetailsController::handleDetailsUserRatingUpdated);
        connect(m_bridge, &BridgeClient::loggedOut, this, &DetailsController::handleLoggedOut);
        connect(m_bridge, &BridgeClient::detailsLibraryFlagsUpdated, this,
                &DetailsController::handleLibraryFlagsUpdated);
        connect(m_bridge, &BridgeClient::detailsActiveSeasonChanged, this,
                &DetailsController::handleActiveSeasonChanged);
        connect(m_bridge, &BridgeClient::detailsTrailerIdUpdated, this, &DetailsController::handleTrailerIdUpdated);
        connect(m_bridge, &BridgeClient::streamsSynced, this, &DetailsController::handleStreamsSynced);
        connect(m_bridge, &BridgeClient::detailsStreamLoadingCountChanged, this,
                &DetailsController::handleStreamLoadingCount);
        connect(m_bridge, &BridgeClient::rankingSettingsUpdated, this, &DetailsController::handleRankingSettings);
        connect(m_bridge, &BridgeClient::ratingsCleared, this, &DetailsController::handleRatingsCleared);
        connect(m_bridge, &BridgeClient::ratingsUpdated, this, &DetailsController::handleRatingsUpdated);
        connect(m_bridge, &BridgeClient::playerOpening, this, &DetailsController::handlePlayerOpening);
        connect(m_bridge, &BridgeClient::profileSwitchedCleanup, this,
                &DetailsController::handleProfileSwitchedCleanup);
        m_bridge->replayDetailsState();
    }
}

DetailsController* DetailsController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<DetailsController>(qmlEngine, jsEngine);
}

bool DetailsController::loading() const {
    return m_loading;
}

bool DetailsController::hasContent() const {
    return !m_details.mediaId.isEmpty();
}

QString DetailsController::mediaId() const {
    return m_details.mediaId;
}

bool DetailsController::isPreview() const {
    return m_details.isPreview;
}

QString DetailsController::shareUrl() const {
    return m_details.shareUrl;
}

QString DetailsController::title() const {
    return m_details.title;
}

QString DetailsController::description() const {
    return m_details.description;
}

QString DetailsController::year() const {
    return m_details.year;
}

QString DetailsController::runtime() const {
    return m_details.runtime;
}

QString DetailsController::rating() const {
    return m_details.rating;
}

QString DetailsController::posterSource() const {
    return encodeMediaImageUrl(m_details.posterUrl);
}

QString DetailsController::logoSource() const {
    return encodeMediaImageUrl(m_details.logoUrl);
}

QString DetailsController::backgroundSource() const {
    return encodeMediaImageUrl(m_details.backgroundUrl);
}

bool DetailsController::hasTrailer() const {
    return m_details.hasTrailer;
}

QString DetailsController::trailerSelectionId() const {
    return m_trailerSelectionId;
}

QStringList DetailsController::genres() const {
    return m_details.genres;
}

QStringList DetailsController::cast() const {
    return m_details.cast;
}

QStringList DetailsController::directors() const {
    return m_details.directors;
}

bool DetailsController::isInLibrary() const {
    return m_details.isInLibrary;
}

bool DetailsController::isWatched() const {
    return m_details.isWatched;
}

bool DetailsController::notificationsEnabled() const {
    return m_details.notificationsEnabled;
}

bool DetailsController::isSeries() const {
    return m_details.isSeries;
}

bool DetailsController::routeReset() const {
    return m_details.routeReset;
}

QList<int> DetailsController::seasons() const {
    return QList<int>(m_details.seasons.cbegin(), m_details.seasons.cend());
}

int DetailsController::activeSeason() const {
    return m_details.activeSeason;
}

int DetailsController::activeEpisodeIdx() const {
    return m_details.activeEpisodeIdx;
}

QString DetailsController::activeEpisodeId() const {
    return m_details.activeEpisodeId;
}

int DetailsController::streamLoadingCount() const {
    return m_streamLoadingCount;
}

QStringList DetailsController::providers() const {
    return m_providers;
}

QString DetailsController::activeProvider() const {
    return m_activeProvider;
}

QString DetailsController::rankingMode() const {
    return m_rankingMode;
}

bool DetailsController::showFilteredStreams() const {
    return m_showFilteredStreams;
}

QString DetailsController::rottenTomatoes() const {
    return m_ratings.rottenTomatoes;
}

QString DetailsController::metacritic() const {
    return m_ratings.metacritic;
}

QString DetailsController::letterboxd() const {
    return m_ratings.letterboxd;
}

QString DetailsController::anilist() const {
    return m_ratings.anilist;
}

QString DetailsController::kitsu() const {
    return m_ratings.kitsu;
}

bool DetailsController::userRatingSupported() const {
    return m_details.userRating.supported;
}

bool DetailsController::userRatingLoading() const {
    return m_details.userRating.loading;
}

QString DetailsController::userRating() const {
    return m_details.userRating.status;
}

QString DetailsController::userRatingError() const {
    return m_details.userRating.error;
}

QString DetailsController::playerOpeningTitle() const {
    return m_playerOpening.title;
}

QString DetailsController::playerOpeningStream() const {
    return m_playerOpening.streamName;
}

EpisodeListModel* DetailsController::episodesModel() const {
    return m_episodesModel;
}

StreamListModel* DetailsController::streamsModel() const {
    return m_streamsModel;
}

void DetailsController::toggleLibrary() {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession([](const auto& session) { session.details_toggle_library(); });
    }
}

void DetailsController::toggleWatched() {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession([](const auto& session) { session.details_toggle_watched(); });
    }
}

void DetailsController::toggleUserRating(const QString& rating) {
    if (!m_bridge.isNull()) {
        const QByteArray ratingUtf8 = rating.toUtf8();
        m_bridge->withActiveSession(
            [&ratingUtf8](const auto& session) { session.details_toggle_user_rating(toRustStr(ratingUtf8)); });
    }
}

void DetailsController::clearUserRatingError() {
    if (m_details.userRating.error.isEmpty()) {
        return;
    }
    m_details.userRating.error.clear();
    emit userRatingChanged();
}

void DetailsController::openLink(const QString& category, const QString& name) {
    if (!m_bridge.isNull()) {
        const QByteArray catUtf8 = category.toUtf8();
        const QByteArray nameUtf8 = name.toUtf8();
        m_bridge->withActiveSession([&catUtf8, &nameUtf8](const auto& session) {
            session.details_open_link(toRustStr(catUtf8), toRustStr(nameUtf8));
        });
    }
}

void DetailsController::setNotificationsEnabled(bool enabled) {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession([enabled](const auto& session) { session.details_notifications_changed(enabled); });
    }
}

void DetailsController::selectSeason(int season) {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession([season](const auto& session) { session.details_season_changed(season); });
    }
}

void DetailsController::stepSeason(int direction) {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession([direction](const auto& session) { session.details_season_step(direction); });
    }
}

void DetailsController::selectEpisode(const QString& videoId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = videoId.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.details_episode_changed(toRustStr(utf8)); });
}

void DetailsController::selectManualEpisode(int season, int episode) {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession(
            [season, episode](const auto& session) { session.details_manual_episode_selected(season, episode); });
    }
}

void DetailsController::setEpisodeSearch(const QString& query) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = query.toUtf8();
    m_bridge->withActiveSession(
        [&utf8](const auto& session) { session.details_episode_search_changed(toRustStr(utf8)); });
}

void DetailsController::toggleEpisodeWatched(const QString& videoId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = videoId.toUtf8();
    m_bridge->withActiveSession(
        [&utf8](const auto& session) { session.details_toggle_episode_watched(toRustStr(utf8)); });
}

void DetailsController::toggleSeasonWatched(int season) {
    if (!m_bridge.isNull()) {
        m_bridge->withActiveSession([season](const auto& session) { session.details_toggle_season_watched(season); });
    }
}

bool DetailsController::copyShareLink() {
    return !m_bridge.isNull() && m_bridge->copyTextToClipboard(m_details.shareUrl);
}

void DetailsController::shareSocial(const QString& platform) {
    if (m_bridge.isNull() || m_details.shareUrl.isEmpty()) {
        return;
    }
    const QByteArray platUtf8 = platform.toUtf8();
    const QByteArray urlUtf8 = m_details.shareUrl.toUtf8();
    m_bridge->withActiveSession([&platUtf8, &urlUtf8](const auto& session) {
        session.details_share_social(toRustStr(platUtf8), toRustStr(urlUtf8));
    });
}

void DetailsController::playTrailer() {
    if (!m_trailerSelectionId.isEmpty()) {
        playStream(m_trailerSelectionId);
    }
}

void DetailsController::playStream(const QString& streamId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = streamId.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.stream_play(toRustStr(utf8)); });
}

void DetailsController::setActiveProvider(const QString& provider) {
    const QString next = provider.isEmpty() ? QStringLiteral("All") : provider;
    if (m_activeProvider == next) {
        return;
    }
    m_activeProvider = next;
    applyStreamFilter();
    emit streamsChanged();
}

void DetailsController::setRankingMode(const QString& mode) {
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

void DetailsController::setShowFilteredStreams(bool show) {
    if (m_bridge.isNull()) {
        return;
    }
    if (m_bridge->withActiveSession([show](const auto& session) { session.stream_show_filtered_changed(show); }) &&
        m_showFilteredStreams != show) {
        m_showFilteredStreams = show;
        emit rankingChanged();
    }
}

bool DetailsController::copyStreamLink(const QString& streamId) {
    if (m_bridge.isNull()) {
        return false;
    }
    const QByteArray utf8 = streamId.toUtf8();
    bool copied = false;
    const bool dispatched = m_bridge->withActiveSession(
        [&utf8, &copied](const auto& session) { copied = session.stream_copy_link(toRustStr(utf8)); });
    return dispatched && copied;
}

bool DetailsController::copyMagnetLink(const QString& streamId) {
    if (m_bridge.isNull()) {
        return false;
    }
    const QByteArray utf8 = streamId.toUtf8();
    bool copied = false;
    const bool dispatched = m_bridge->withActiveSession(
        [&utf8, &copied](const auto& session) { copied = session.stream_copy_magnet(toRustStr(utf8)); });
    return dispatched && copied;
}

void DetailsController::downloadStream(const QString& streamId) {
    if (m_bridge.isNull()) {
        return;
    }
    const QByteArray utf8 = streamId.toUtf8();
    m_bridge->withActiveSession([&utf8](const auto& session) { session.stream_download(toRustStr(utf8)); });
}

void DetailsController::handleLoadingChanged(bool loading) {
    if (m_loading == loading) {
        return;
    }
    m_loading = loading;
    if (loading) {
        m_details = DetailsSyncState {};
        m_trailerSelectionId.clear();
        m_ratings = RatingsEntry {};
        m_episodesModel->clear();
        m_allStreams.clear();
        m_providers.clear();
        m_activeProvider = QStringLiteral("All");
        m_streamLoadingCount = 0;
        m_streamsModel->clear();
        emit detailsChanged();
        emit flagsChanged();
        emit seasonChanged();
        emit trailerChanged();
        emit streamsChanged();
        emit ratingsChanged();
    }
    emit loadingChanged();
}

void DetailsController::handleNavigationChanged(const NavigationSnapshotState& state) {
    m_showDetails = state.showDetails;
    m_detailsMediaId = state.detailsMediaId;
    m_discoverPreviewId = state.discoverPreviewId;
}

void DetailsController::handleDetailsSynced(const DetailsSyncState& state) {
    if (m_showDetails) {
        if (state.isPreview) {
            return;
        }
        if (!m_detailsMediaId.isEmpty() && state.mediaId != m_detailsMediaId) {
            return;
        }
    } else if (state.isPreview && !m_discoverPreviewId.isEmpty() && state.mediaId != m_discoverPreviewId) {
        return;
    }

    m_details = state;
    if (!state.mediaId.isEmpty() && m_loading) {
        m_loading = false;
        emit loadingChanged();
    }
    if (state.hasEpisodes) {
        m_episodesModel->setEpisodes(state.episodes);
    } else if (state.routeReset) {
        m_episodesModel->clear();
    }
    if (state.routeReset && m_activeProvider != QStringLiteral("All")) {
        m_activeProvider = QStringLiteral("All");
        applyStreamFilter();
        emit streamsChanged();
    }
    emit detailsChanged();
    emit flagsChanged();
    emit seasonChanged();
    emit userRatingChanged();
}

void DetailsController::handleLibraryFlagsUpdated(bool isInLibrary, bool isWatched, bool notificationsEnabled) {
    m_details.isInLibrary = isInLibrary;
    m_details.isWatched = isWatched;
    m_details.notificationsEnabled = notificationsEnabled;
    emit flagsChanged();
}

void DetailsController::handleActiveSeasonChanged(int season) {
    if (m_details.activeSeason == season) {
        return;
    }
    m_details.activeSeason = season;
    emit seasonChanged();
}

void DetailsController::handleTrailerIdUpdated(const QString& selectionId) {
    if (m_trailerSelectionId == selectionId) {
        return;
    }
    m_trailerSelectionId = selectionId;
    emit trailerChanged();
}

void DetailsController::handleStreamsSynced(const QVector<StreamEntry>& streams, const QStringList& providers) {
    m_allStreams = streams;
    m_providers = providers;
    if (!m_providers.contains(m_activeProvider)) {
        m_activeProvider = QStringLiteral("All");
    }
    applyStreamFilter();
    emit streamsChanged();
}

void DetailsController::handleStreamLoadingCount(int count) {
    if (m_streamLoadingCount == count) {
        return;
    }
    m_streamLoadingCount = count;
    emit streamsChanged();
}

void DetailsController::handleRankingSettings(const QString& mode, bool showFiltered) {
    if (m_rankingMode == mode && m_showFilteredStreams == showFiltered) {
        return;
    }
    m_rankingMode = mode;
    m_showFilteredStreams = showFiltered;
    emit rankingChanged();
}

void DetailsController::handleRatingsCleared() {
    m_ratings = RatingsEntry {};
    emit ratingsChanged();
}

void DetailsController::handleRatingsUpdated(const RatingsEntry& ratings) {
    m_ratings = ratings;
    emit ratingsChanged();
}

void DetailsController::handleDetailsUserRatingUpdated(const DetailsUserRatingState& rating) {
    // A patch for another title (arriving after a route change) must not
    // overwrite the rating controls of the title on screen.
    if (!rating.mediaId.isEmpty() && !m_details.mediaId.isEmpty() && rating.mediaId != m_details.mediaId) {
        return;
    }
    m_details.userRating = rating;
    emit userRatingChanged();
}

void DetailsController::handleLoggedOut() {
    m_details.userRating = DetailsUserRatingState {};
    emit userRatingChanged();
}

void DetailsController::handlePlayerOpening(const PlayerOpeningEntry& data) {
    m_playerOpening = data;
    emit playerOpeningChanged();
}

void DetailsController::handleProfileSwitchedCleanup() {
    m_loading = false;
    m_showDetails = false;
    m_detailsMediaId.clear();
    m_discoverPreviewId.clear();
    m_details = DetailsSyncState {};
    m_trailerSelectionId.clear();
    m_streamLoadingCount = 0;
    m_allStreams.clear();
    m_providers.clear();
    m_activeProvider = QStringLiteral("All");
    m_ratings = RatingsEntry {};
    m_playerOpening = PlayerOpeningEntry {};
    m_episodesModel->clear();
    m_streamsModel->clear();
    emit loadingChanged();
    emit detailsChanged();
    emit flagsChanged();
    emit seasonChanged();
    emit trailerChanged();
    emit streamsChanged();
    emit rankingChanged();
    emit ratingsChanged();
    emit userRatingChanged();
    emit playerOpeningChanged();
}

void DetailsController::applyStreamFilter() {
    if (m_activeProvider.isEmpty() || m_activeProvider == QStringLiteral("All")) {
        m_streamsModel->setStreams(m_allStreams);
        return;
    }
    QVector<StreamEntry> filtered;
    filtered.reserve(m_allStreams.size());
    for (const auto& entry : m_allStreams) {
        if (entry.provider == m_activeProvider) {
            filtered.append(entry);
        }
    }
    m_streamsModel->setStreams(filtered);
}

} // namespace stremio::qt
