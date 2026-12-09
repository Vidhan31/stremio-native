#pragma once

#include "BridgeTypes.h"
#include "CalendarItemListModel.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class CalendarCellListModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("CalendarCellListModel is owned by CalendarController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        BlankRole = Qt::UserRole + 1,
        DayRole,
        TodayRole,
        SelectedRole,
        ItemCountRole,
        ItemsModelRole,
    };
    Q_ENUM(Role)

    explicit CalendarCellListModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setCells(const QVector<CalendarCellEntry>& cells, int selectedDay);
    void setSelectedDay(int selectedDay);
    void clear();

signals:
    void countChanged();

private:
    struct CellRow {
        CalendarCellEntry entry;
        CalendarItemListModel* itemsModel = nullptr;
    };

    QVector<CellRow> m_cells;
    int m_selectedDay = 0;
};

} // namespace stremio::qt
