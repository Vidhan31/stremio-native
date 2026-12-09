#include "CalendarCellListModel.h"

namespace stremio::qt {

CalendarCellListModel::CalendarCellListModel(QObject* parent)
    : QAbstractListModel(parent) { }

int CalendarCellListModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_cells.size());
}

QVariant CalendarCellListModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_cells.size()) {
        return {};
    }
    const auto& row = m_cells.at(index.row());
    switch (role) {
        case BlankRole:
            return row.entry.blank;
        case DayRole:
            return row.entry.day;
        case TodayRole:
            return row.entry.today;
        case SelectedRole:
            return !row.entry.blank && m_selectedDay > 0 && row.entry.day == m_selectedDay;
        case ItemCountRole:
            return static_cast<int>(row.entry.items.size());
        case ItemsModelRole:
            return QVariant::fromValue(row.itemsModel);
        default:
            return {};
    }
}

QHash<int, QByteArray> CalendarCellListModel::roleNames() const {
    return {
        {BlankRole, "blank"},         {DayRole, "day"},
        {TodayRole, "today"},         {SelectedRole, "selected"},
        {ItemCountRole, "itemCount"}, {ItemsModelRole, "itemsModel"},
    };
}

int CalendarCellListModel::count() const {
    return static_cast<int>(m_cells.size());
}

void CalendarCellListModel::setCells(const QVector<CalendarCellEntry>& cells, int selectedDay) {
    const int previousCount = count();
    beginResetModel();
    for (const auto& cell : m_cells) {
        delete cell.itemsModel;
    }
    m_cells.clear();
    m_cells.reserve(cells.size());
    m_selectedDay = selectedDay;

    for (const auto& entry : cells) {
        auto* itemsModel = new CalendarItemListModel(this);
        itemsModel->setItems(entry.items);
        m_cells.push_back(CellRow {
            .entry = entry,
            .itemsModel = itemsModel,
        });
    }
    endResetModel();
    if (previousCount != count()) {
        emit countChanged();
    }
}

void CalendarCellListModel::setSelectedDay(int selectedDay) {
    if (m_selectedDay == selectedDay) {
        return;
    }
    const int previousDay = m_selectedDay;
    m_selectedDay = selectedDay;
    for (int i = 0; i < m_cells.size(); ++i) {
        const auto& entry = m_cells.at(i).entry;
        if (!entry.blank && (entry.day == previousDay || entry.day == selectedDay)) {
            const QModelIndex idx = index(i);
            emit dataChanged(idx, idx, {SelectedRole});
        }
    }
}

void CalendarCellListModel::clear() {
    if (m_cells.isEmpty() && m_selectedDay == 0) {
        return;
    }
    beginResetModel();
    for (const auto& cell : m_cells) {
        delete cell.itemsModel;
    }
    m_cells.clear();
    m_selectedDay = 0;
    endResetModel();
    emit countChanged();
}

} // namespace stremio::qt
