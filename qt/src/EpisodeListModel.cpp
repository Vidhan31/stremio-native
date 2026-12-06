#include "EpisodeListModel.h"

#include "ThemeHelper.h"

namespace stremio::qt {

EpisodeListModel::EpisodeListModel(QObject* parent)
    : QAbstractListModel(parent) { }

int EpisodeListModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_episodes.size());
}

QVariant EpisodeListModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_episodes.size()) {
        return {};
    }
    const auto& ep = m_episodes.at(index.row());
    switch (role) {
        case EpisodeIdRole:
            return ep.episodeId;
        case TitleRole:
            return ep.title;
        case ReleasedRole:
            return ep.released;
        case ThumbnailSourceRole:
            return encodeMediaImageUrl(ep.thumbnailUrl);
        case SeasonRole:
            return ep.season;
        case EpisodeNumRole:
            return ep.episodeNum;
        case IsUpcomingRole:
            return ep.isUpcoming;
        case IsWatchedRole:
            return ep.isWatched;
        case IsScheduledRole:
            return ep.isScheduled;
        case ProgressRole:
            return static_cast<double>(ep.progress);
        case CanPlayRole:
            return ep.canPlay;
        default:
            return {};
    }
}

QHash<int, QByteArray> EpisodeListModel::roleNames() const {
    return {
        {EpisodeIdRole, "episodeId"},     {TitleRole, "title"},
        {ReleasedRole, "released"},       {ThumbnailSourceRole, "thumbnailSource"},
        {SeasonRole, "season"},           {EpisodeNumRole, "episodeNum"},
        {IsUpcomingRole, "isUpcoming"},   {IsWatchedRole, "isWatched"},
        {IsScheduledRole, "isScheduled"}, {ProgressRole, "progress"},
        {CanPlayRole, "canPlay"},
    };
}

int EpisodeListModel::count() const {
    return static_cast<int>(m_episodes.size());
}

void EpisodeListModel::setEpisodes(const QVector<EpisodeEntry>& episodes) {
    const int prevCount = count();
    beginResetModel();
    m_episodes = episodes;
    endResetModel();
    if (count() != prevCount) {
        emit countChanged();
    }
}

void EpisodeListModel::clear() {
    if (m_episodes.isEmpty()) {
        return;
    }
    beginResetModel();
    m_episodes.clear();
    endResetModel();
    emit countChanged();
}

} // namespace stremio::qt
