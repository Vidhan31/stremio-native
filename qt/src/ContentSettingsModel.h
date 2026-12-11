#pragma once

#include "BridgeTypes.h"

#include <QAbstractListModel>
#include <QSet>
#include <QString>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class ContentSettingsModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("ContentSettingsModel is owned by ContentSettingsController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        KeyRole = Qt::UserRole + 1,
        GroupRole,
        PositionRole,
        VisibleRole,
        CustomTitleRole,
        DefaultTitleRole,
        EffectiveTitleRole,
        AddonNameRole,
        CatalogTypeRole,
        CatalogIdRole,
        TransportUrlRole,
        CanMoveUpRole,
        CanMoveDownRole,
        HasCustomTitleRole,
    };
    Q_ENUM(Role)

    explicit ContentSettingsModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    // Replaces the full (unfiltered) list for the active group and diffs
    // the visible rows incrementally.
    void setGroupItems(const QVector<ContentSettingsItemEntry>& items);
    void setSearchQuery(const QString& query);
    void clear();

signals:
    void countChanged();

private:
    bool searchActive() const;
    void rebuildVisible();
    void applyVisibleItems(const QVector<ContentSettingsItemEntry>& next, bool moveContextChanged);

    QVector<ContentSettingsItemEntry> m_groupItems;
    QVector<ContentSettingsItemEntry> m_visibleItems;
    QString m_searchQuery;
    bool m_searchActiveApplied = false;
};

} // namespace stremio::qt
