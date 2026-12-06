#include "StreamListModel.h"

#include "ThemeHelper.h"

namespace stremio::qt {

StreamListModel::StreamListModel(QObject* parent)
    : QAbstractListModel(parent) { }

int StreamListModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_streams.size());
}

QVariant StreamListModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_streams.size()) {
        return {};
    }
    const auto& s = m_streams.at(index.row());
    switch (role) {
        case StreamIdRole:
            return s.streamId;
        case NameRole:
            return s.name;
        case DescriptionRole:
            return s.description;
        case ProviderRole:
            return s.provider;
        case ThumbnailSourceRole:
            return encodeMediaImageUrl(s.thumbnailUrl);
        case ProgressRole:
            return static_cast<double>(s.progress);
        case ScoreRole:
            return s.score;
        case ScoreSummaryRole:
            return s.scoreSummary;
        case FilteredRole:
            return s.filtered;
        default:
            return {};
    }
}

QHash<int, QByteArray> StreamListModel::roleNames() const {
    return {
        {StreamIdRole, "streamId"},
        {NameRole, "name"},
        {DescriptionRole, "description"},
        {ProviderRole, "provider"},
        {ThumbnailSourceRole, "thumbnailSource"},
        {ProgressRole, "progress"},
        {ScoreRole, "score"},
        {ScoreSummaryRole, "scoreSummary"},
        {FilteredRole, "filtered"},
    };
}

int StreamListModel::count() const {
    return static_cast<int>(m_streams.size());
}

void StreamListModel::setStreams(const QVector<StreamEntry>& streams) {
    const int prevCount = count();
    beginResetModel();
    m_streams = streams;
    endResetModel();
    if (count() != prevCount) {
        emit countChanged();
    }
}

void StreamListModel::clear() {
    if (m_streams.isEmpty()) {
        return;
    }
    beginResetModel();
    m_streams.clear();
    endResetModel();
    emit countChanged();
}

} // namespace stremio::qt
