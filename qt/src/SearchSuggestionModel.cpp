#include "SearchSuggestionModel.h"

#include "ThemeHelper.h"

namespace stremio::qt {

SearchSuggestionModel::SearchSuggestionModel(QObject* parent)
    : QAbstractListModel(parent) { }

int SearchSuggestionModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_suggestions.size());
}

QVariant SearchSuggestionModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_suggestions.size()) {
        return {};
    }
    const auto& s = m_suggestions.at(index.row());
    switch (role) {
        case MediaIdRole:
            return s.mediaId;
        case MediaTypeRole:
            return s.mediaType;
        case TitleRole:
            return s.title;
        case ReleaseInfoRole:
            return s.releaseInfo;
        case PosterSourceRole:
            return encodeMediaImageUrl(s.posterUrl);
        default:
            return {};
    }
}

QHash<int, QByteArray> SearchSuggestionModel::roleNames() const {
    return {
        {MediaIdRole, "mediaId"},         {MediaTypeRole, "mediaType"},       {TitleRole, "title"},
        {ReleaseInfoRole, "releaseInfo"}, {PosterSourceRole, "posterSource"},
    };
}

int SearchSuggestionModel::count() const {
    return static_cast<int>(m_suggestions.size());
}

void SearchSuggestionModel::setSuggestions(const QVector<SearchSuggestionEntry>& suggestions) {
    const int prevCount = count();
    beginResetModel();
    m_suggestions = suggestions;
    endResetModel();
    if (count() != prevCount) {
        emit countChanged();
    }
}

void SearchSuggestionModel::clear() {
    if (m_suggestions.isEmpty()) {
        return;
    }
    beginResetModel();
    m_suggestions.clear();
    endResetModel();
    emit countChanged();
}

} // namespace stremio::qt
