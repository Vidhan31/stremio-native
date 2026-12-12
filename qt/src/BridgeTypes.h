#pragma once

#include <QImage>
#include <QMetaType>
#include <QString>
#include <QStringList>
#include <QVector>

#include <cstdint>

namespace stremio::qt {

struct ProfileEntry {
    QString id;
    QString name;
    bool hasPin = false;
    bool canManageAddons = true;
    bool locked = false;
    int avatar = 0;
    QString gravatar;
    bool isMaster = false;
    bool selected = false;
};

struct CloudProfilesState {
    QVector<ProfileEntry> profiles;
    bool isMasterAccount = false;
    bool canManageProfiles = false;
    quint32 maxProfiles = 0;
    QString activeProfileId;
    bool addonsLocked = false;
    bool canManageAddons = true;
    quint32 profileLockTimeoutMs = 0;
    bool canEditProfileLockTimeout = false;
    bool idleLockEligible = false;
    qint64 profileLockLastActivityMs = 0;
};

struct AuthState {
    bool authenticated = false;
    bool guest = false;
    QString email;
    QString avatarLetter;
    QString avatarUrl;
};

struct NavigationSnapshotState {
    int activeTab = 0;
    bool showDetails = false;
    bool showPlayer = false;
    bool showAddonDetails = false;
    bool canGoBack = false;
    bool canGoForward = false;
    QString searchQuery;
    QString discoverPreviewId;
    QString detailsMediaId;
    std::uint64_t revision = 0;
};

struct MediaCardEntry {
    QString mediaId;
    QString mediaType;
    QString videoId;
    QString title;
    QString posterUrl;
    QString description;
    bool showCheckmark = false;
    bool showProgress = false;
    float progressValue = 0.0F;
    int newVideos = 0;
    bool canPlay = false;
};

struct BoardSectionEntry {
    QString title;
    QString rType;
    QString catalogId;
    QString addonBase;
    int catalogIndex = 0;
    bool loading = false;
    QString errorMessage;
    QVector<MediaCardEntry> items;
    bool isContinueWatching = false;
    QString posterShape;
};

struct BoardSyncState {
    bool firstSyncComplete = false;
    bool showServerWarning = false;
    QVector<MediaCardEntry> continueWatching;
    QVector<BoardSectionEntry> sections;
};

struct DiscoverExtraOptionEntry {
    QString extraName;
    QString extraLabel;
    QString value;
    QString label;
    bool selected = false;
};

struct DiscoverSyncState {
    bool loading = false;
    bool loadingNextPage = false;
    QString errorMessage;
    bool hasNextPage = false;
    bool supportsSearch = false;
    QString activeSearch;
    QStringList types;
    QString activeType;
    QStringList catalogs;
    QString activeCatalog;
    int activeCatalogIndex = -1;
    QStringList genres;
    QString activeGenre;
    QVector<DiscoverExtraOptionEntry> extraOptions;
    bool selectedAddonInstalled = false;
    QString selectedAddonName;
    QString posterShape = QStringLiteral("poster");
    QVector<MediaCardEntry> items;
};

struct LibrarySyncState {
    bool hasNextPage = false;
    bool authenticated = false;
    bool hasActiveType = false;
    QString activeType;
    QString activeSort;
    QVector<MediaCardEntry> items;
};

struct CalendarMediaItemEntry {
    QString metaId;
    QString mediaType;
    QString videoId;
    QString title;
    QString posterUrl;
};

struct CalendarCellEntry {
    bool blank = true;
    int day = 0;
    bool today = false;
    QVector<CalendarMediaItemEntry> items;
};

struct CalendarSyncState {
    int selectedYear = 0;
    QString selectedMonth;
    QString previousMonth;
    QString nextMonth;
    int rowCount = 0;
    QVector<CalendarCellEntry> cells;
};

struct EpisodeEntry {
    QString episodeId;
    QString title;
    QString released;
    QString thumbnailUrl;
    int season = 0;
    int episodeNum = 0;
    bool isUpcoming = false;
    bool isWatched = false;
    bool isScheduled = false;
    float progress = 0.0F;
    bool canPlay = false;
};

struct DetailsUserRatingState {
    QString mediaId;
    bool supported = false;
    bool loading = false;
    QString status;
    QString error;
};

struct DetailsSyncState {
    QString mediaId;
    bool isPreview = false;
    QString shareUrl;
    QString title;
    QString description;
    QString year;
    QString runtime;
    QString rating;
    QString posterUrl;
    QString logoUrl;
    QString backgroundUrl;
    bool hasTrailer = false;
    QStringList genres;
    QStringList cast;
    QStringList directors;
    bool isInLibrary = false;
    bool isWatched = false;
    bool notificationsEnabled = false;
    bool isSeries = false;
    bool routeReset = false;
    QVector<int> seasons;
    int activeSeason = -1;
    int activeEpisodeIdx = -1;
    QString activeEpisodeId;
    bool hasEpisodes = false;
    QVector<EpisodeEntry> episodes;
    std::uint64_t filterRevision = 0;
    std::uint64_t routeRevision = 0;
    DetailsUserRatingState userRating;
};

struct StreamEntry {
    QString streamId;
    QString name;
    QString description;
    QString provider;
    QString thumbnailUrl;
    float progress = 0.0F;
    int score = 0;
    QStringList scoreReasons;
    QString scoreSummary;
    bool filtered = false;
};

struct SettingsSyncState {
    QString interfaceLanguage;
    QString subtitlesLanguage;
    QString audioLanguage;
    bool hardwareAcceleration = false;
    bool bingeWatching = false;
    bool discordRpcEnabled = false;
    bool hideSpoilers = false;
    bool gamepadSupport = false;
    bool traktAuthenticated = false;
    QStringList streamingServerUrls;
    QString streamingHttpsEndpoint;
    QString streamingTranscodeProfile;
};

struct StreamingServerConfigState {
    QString cacheSize;
    bool seeding = false;
    bool dht = false;
    bool pex = false;
    bool lsd = false;
    QString serverVersion;
    QString torrentProfile;
};

struct SettingsBootstrapState {
    QStringList interfaceLanguageOptions;
    bool thumbnailPreviewsEnabled = false;
};

struct PlayerOpeningEntry {
    QString title;
    QString streamName;
    bool isSeries = false;
    QString activeVideoId;
};

struct SearchSuggestionEntry {
    QString mediaId;
    QString mediaType;
    QString title;
    QString releaseInfo;
    QString posterUrl;
    QString query;
    std::uint64_t generation = 0;
};

struct SearchResultsSyncState {
    int catalogCount = 0;
    bool loading = false;
    QVector<BoardSectionEntry> sections;
};

struct AddonItemEntry {
    QString id;
    QString name;
    QString version;
    QString description;
    QString logoUrl;
    bool isInstalled = false;
    QString transportUrl;
    QString configurationUrl;
    QString typesLabel;
    bool configurable = false;
    bool configurationRequired = false;
    bool supportsMovie = false;
    bool supportsSeries = false;
    bool supportsAnime = false;
    bool supportsTv = false;
    bool adult = false;
    bool p2p = false;
    bool official = false;
    bool protectedAddon = false;
};

struct AddonsSyncState {
    bool hasNextPage = false;
    QVector<AddonItemEntry> items;
};

struct AddonDetailsSyncState {
    bool loading = false;
    QString error;
    bool hasAddon = false;
    AddonItemEntry addon;
    bool configurable = false;
    bool configurationRequired = false;
};

struct ContentSettingsItemEntry {
    // Canonical opaque upstream key; treated as an identifier, never parsed.
    QString key;
    QString group;
    int position = 0;
    bool visible = true;
    QString customTitle;
    QString defaultTitle;
    QString effectiveTitle;
    QString addonName;
    QString catalogType;
    QString catalogId;
    QString transportUrl;
};

struct ContentSettingsSyncState {
    bool canCustomize = false;
    bool authenticated = false;
    QString targetProfileId;
    QString targetProfileName;
    QVector<ContentSettingsItemEntry> items;
    int boardTotal = 0;
    int boardVisible = 0;
    int searchTotal = 0;
    int searchVisible = 0;
    int streamsTotal = 0;
    int streamsVisible = 0;
};

} // namespace stremio::qt
