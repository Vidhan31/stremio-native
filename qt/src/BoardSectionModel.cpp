#include "BoardSectionModel.h"

namespace stremio::qt {

BoardSectionModel::BoardSectionModel(QObject* parent)
    : QAbstractListModel(parent) { }

int BoardSectionModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_sections.size());
}

QVariant BoardSectionModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_sections.size()) {
        return {};
    }
    const auto& row = m_sections.at(index.row());
    switch (role) {
        case TitleRole:
            return row.entry.title;
        case MediaTypeRole:
            return row.entry.rType;
        case CatalogIdRole:
            return row.entry.catalogId;
        case AddonBaseRole:
            return row.entry.addonBase;
        case CatalogIndexRole:
            return row.entry.catalogIndex;
        case LoadingRole:
            return row.entry.loading;
        case ErrorMessageRole:
            return row.entry.errorMessage;
        case IsContinueWatchingRole:
            return row.entry.isContinueWatching;
        case PosterShapeRole:
            return row.entry.posterShape;
        case HasItemsRole:
            return !row.entry.items.isEmpty();
        case CardsModelRole:
            return QVariant::fromValue(row.cardsModel);
        default:
            return {};
    }
}

QHash<int, QByteArray> BoardSectionModel::roleNames() const {
    return {
        {TitleRole, "sectionTitle"},        {MediaTypeRole, "rType"},
        {CatalogIdRole, "catalogId"},       {AddonBaseRole, "addonBase"},
        {CatalogIndexRole, "catalogIndex"}, {LoadingRole, "loading"},
        {ErrorMessageRole, "errorMessage"}, {IsContinueWatchingRole, "isContinueWatching"},
        {PosterShapeRole, "posterShape"},   {HasItemsRole, "hasItems"},
        {CardsModelRole, "cardsModel"},
    };
}

int BoardSectionModel::count() const {
    return static_cast<int>(m_sections.size());
}

void BoardSectionModel::setSections(const QVector<BoardSectionEntry>& sections) {
    const int prevCount = count();
    const qsizetype newCount = sections.size();

    // Update existing rows in place where counts overlap to preserve shelf scroll positions.
    const qsizetype commonCount = qMin(m_sections.size(), newCount);
    for (qsizetype i = 0; i < commonCount; ++i) {
        m_sections[i].entry = sections.at(i);
        m_sections[i].cardsModel->setCards(sections.at(i).items);
    }

    if (commonCount > 0) {
        emit dataChanged(index(0), index(static_cast<int>(commonCount - 1)));
    }

    if (newCount > m_sections.size()) {
        beginInsertRows(QModelIndex(), static_cast<int>(m_sections.size()), static_cast<int>(newCount - 1));
        for (qsizetype i = m_sections.size(); i < newCount; ++i) {
            auto* cardsModel = new MediaCardListModel(this);
            cardsModel->setCards(sections.at(i).items);
            m_sections.append(SectionRow {
                .entry = sections.at(i),
                .cardsModel = cardsModel,
            });
        }
        endInsertRows();
    } else if (newCount < m_sections.size()) {
        QVector<MediaCardListModel*> retired;
        retired.reserve(m_sections.size() - newCount);
        beginRemoveRows(QModelIndex(), static_cast<int>(newCount), static_cast<int>(m_sections.size() - 1));
        while (m_sections.size() > newCount) {
            retired.append(m_sections.takeLast().cardsModel);
        }
        endRemoveRows();
        for (auto* model : retired) {
            if (model != nullptr) {
                model->deleteLater();
            }
        }
    }

    if (count() != prevCount) {
        emit countChanged();
    }
}

void BoardSectionModel::clear() {
    if (m_sections.isEmpty()) {
        return;
    }
    QVector<MediaCardListModel*> retired;
    retired.reserve(m_sections.size());
    beginResetModel();
    for (auto& sec : m_sections) {
        retired.append(sec.cardsModel);
    }
    m_sections.clear();
    endResetModel();
    for (auto* model : retired) {
        if (model != nullptr) {
            model->deleteLater();
        }
    }
    emit countChanged();
}

} // namespace stremio::qt
