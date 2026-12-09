#include "MediaCardListModel.h"

#include "ThemeHelper.h"

namespace stremio::qt {

MediaCardListModel::MediaCardListModel(QObject* parent)
    : QAbstractListModel(parent) { }

int MediaCardListModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_cards.size());
}

QVariant MediaCardListModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_cards.size()) {
        return {};
    }
    const auto& card = m_cards.at(index.row());
    switch (role) {
        case MediaIdRole:
            return card.mediaId;
        case MediaTypeRole:
            return card.mediaType;
        case VideoIdRole:
            return card.videoId;
        case TitleRole:
            return card.title;
        case PosterUrlRole:
            return card.posterUrl;
        case PosterSourceRole:
            return encodeMediaImageUrl(card.posterUrl);
        case DescriptionRole:
            return card.description;
        case ShowCheckmarkRole:
            return card.showCheckmark;
        case ShowProgressRole:
            return card.showProgress;
        case ProgressValueRole:
            return static_cast<double>(card.progressValue);
        case NewVideosRole:
            return card.newVideos;
        case CanPlayRole:
            return card.canPlay;
        default:
            return {};
    }
}

QHash<int, QByteArray> MediaCardListModel::roleNames() const {
    return {
        {MediaIdRole, "mediaId"},           {MediaTypeRole, "mediaType"},
        {VideoIdRole, "videoId"},           {TitleRole, "title"},
        {PosterUrlRole, "posterUrl"},       {PosterSourceRole, "posterSource"},
        {DescriptionRole, "description"},   {ShowCheckmarkRole, "showCheckmark"},
        {ShowProgressRole, "showProgress"}, {ProgressValueRole, "progressValue"},
        {NewVideosRole, "newVideos"},       {CanPlayRole, "canPlay"},
    };
}

int MediaCardListModel::count() const {
    return static_cast<int>(m_cards.size());
}

void MediaCardListModel::setCards(const QVector<MediaCardEntry>& cards) {
    const int previousCount = count();
    beginResetModel();
    m_cards = cards;
    endResetModel();
    if (count() != previousCount) {
        emit countChanged();
    }
}

void MediaCardListModel::clear() {
    if (m_cards.isEmpty()) {
        return;
    }
    beginResetModel();
    m_cards.clear();
    endResetModel();
    emit countChanged();
}

} // namespace stremio::qt
