#include "MediaCardListModel.h"

#include "ThemeHelper.h"

#include <QHash>

namespace stremio::qt {
namespace {

bool cardFieldsEqual(const MediaCardEntry& a, const MediaCardEntry& b) {
    return a.mediaId == b.mediaId && a.mediaType == b.mediaType && a.videoId == b.videoId && a.title == b.title &&
           a.posterUrl == b.posterUrl && a.description == b.description && a.showCheckmark == b.showCheckmark &&
           a.showProgress == b.showProgress && a.progressValue == b.progressValue && a.newVideos == b.newVideos &&
           a.canPlay == b.canPlay;
}

} // namespace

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

    // Remove rows whose identity left the list, back-to-front so
    // earlier indices stay valid. Count multiplicities, not just
    // presence: snapshots may carry repeated IDs (e.g. board catalogs
    // pass addon items through), and a shrinking snapshot such as
    // [A, A, B] -> [A, B] must drop the surplus copy instead of
    // keeping both and stranding an extra row after alignment.
    QHash<QString, int> wantedCounts;
    wantedCounts.reserve(cards.size());
    for (const auto& card : cards) {
        wantedCounts[card.mediaId] += 1;
    }
    for (qsizetype i = m_cards.size() - 1; i >= 0; --i) {
        const QString& existingId = m_cards.at(static_cast<int>(i)).mediaId;
        auto wanted = wantedCounts.find(existingId);
        if (wanted != wantedCounts.end() && wanted.value() > 0) {
            wanted.value() -= 1;
        } else {
            beginRemoveRows(QModelIndex(), static_cast<int>(i), static_cast<int>(i));
            m_cards.removeAt(static_cast<int>(i));
            endRemoveRows();
        }
    }

    // Align the surviving rows to the new order in place: update
    // changed rows, move retained rows, insert new rows. Pagination
    // appends therefore only insert at the end and keep the current
    // scroll position (and delegate state) intact.
    for (qsizetype target = 0; target < cards.size(); ++target) {
        const auto& desired = cards.at(target);
        const int pos = static_cast<int>(target);
        if (pos < m_cards.size() && m_cards.at(pos).mediaId == desired.mediaId) {
            if (!cardFieldsEqual(m_cards.at(pos), desired)) {
                m_cards[pos] = desired;
                emit dataChanged(index(pos), index(pos));
            }
            continue;
        }
        int existing = -1;
        for (qsizetype i = target + 1; i < m_cards.size(); ++i) {
            if (m_cards.at(static_cast<int>(i)).mediaId == desired.mediaId) {
                existing = static_cast<int>(i);
                break;
            }
        }
        if (existing >= 0) {
            beginMoveRows(QModelIndex(), existing, existing, QModelIndex(), pos);
            const MediaCardEntry moved = m_cards.takeAt(existing);
            m_cards.insert(pos, moved);
            endMoveRows();
            if (!cardFieldsEqual(m_cards.at(pos), desired)) {
                m_cards[pos] = desired;
                emit dataChanged(index(pos), index(pos));
            }
        } else {
            beginInsertRows(QModelIndex(), pos, pos);
            m_cards.insert(pos, desired);
            endInsertRows();
        }
    }

    // Alignment consumes at most cards.size() rows; drop any surplus
    // leftovers from the end so the row count always matches.
    while (m_cards.size() > cards.size()) {
        const int last = static_cast<int>(m_cards.size() - 1);
        beginRemoveRows(QModelIndex(), last, last);
        m_cards.removeAt(last);
        endRemoveRows();
    }

    if (count() != previousCount) {
        emit countChanged();
    }
}

void MediaCardListModel::clear() {
    if (m_cards.isEmpty()) {
        return;
    }
    beginRemoveRows(QModelIndex(), 0, static_cast<int>(m_cards.size() - 1));
    m_cards.clear();
    endRemoveRows();
    emit countChanged();
}

} // namespace stremio::qt
