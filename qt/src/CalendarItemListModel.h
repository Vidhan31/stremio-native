#pragma once

#include "BridgeTypes.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class CalendarItemListModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("CalendarItemListModel is owned by CalendarController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        MetaIdRole = Qt::UserRole + 1,
        MediaTypeRole,
        VideoIdRole,
        TitleRole,
        PosterUrlRole,
        PosterSourceRole,
    };
    Q_ENUM(Role)

    explicit CalendarItemListModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setItems(const QVector<CalendarMediaItemEntry>& items);
    void clear();

signals:
    void countChanged();

private:
    QVector<CalendarMediaItemEntry> m_items;
};

} // namespace stremio::qt
