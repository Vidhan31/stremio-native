#include "CalendarItemListModel.h"

#include "ThemeHelper.h"

namespace stremio::qt {

CalendarItemListModel::CalendarItemListModel(QObject* parent)
    : QAbstractListModel(parent) { }

int CalendarItemListModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_items.size());
}

QVariant CalendarItemListModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_items.size()) {
        return {};
    }
    const auto& item = m_items.at(index.row());
    switch (role) {
        case MetaIdRole:
            return item.metaId;
        case MediaTypeRole:
            return item.mediaType;
        case VideoIdRole:
            return item.videoId;
        case TitleRole:
            return item.title;
        case PosterUrlRole:
            return item.posterUrl;
        case PosterSourceRole:
            return encodeMediaImageUrl(item.posterUrl);
        default:
            return {};
    }
}

QHash<int, QByteArray> CalendarItemListModel::roleNames() const {
    return {
        {MetaIdRole, "metaId"}, {MediaTypeRole, "mediaType"}, {VideoIdRole, "videoId"},
        {TitleRole, "title"},   {PosterUrlRole, "posterUrl"}, {PosterSourceRole, "posterSource"},
    };
}

int CalendarItemListModel::count() const {
    return static_cast<int>(m_items.size());
}

void CalendarItemListModel::setItems(const QVector<CalendarMediaItemEntry>& items) {
    const int previousCount = count();
    beginResetModel();
    m_items = items;
    endResetModel();
    if (previousCount != count()) {
        emit countChanged();
    }
}

void CalendarItemListModel::clear() {
    if (m_items.isEmpty()) {
        return;
    }
    beginResetModel();
    m_items.clear();
    endResetModel();
    emit countChanged();
}

} // namespace stremio::qt
