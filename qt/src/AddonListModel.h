#pragma once

#include "BridgeTypes.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class AddonListModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("AddonListModel is owned by AddonsController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        AddonIdRole = Qt::UserRole + 1,
        NameRole,
        VersionRole,
        DescriptionRole,
        LogoUrlRole,
        LogoSourceRole,
        IsInstalledRole,
        TransportUrlRole,
        ConfigurationUrlRole,
        TypesLabelRole,
        ConfigurableRole,
        ConfigurationRequiredRole,
        SupportsMovieRole,
        SupportsSeriesRole,
        SupportsAnimeRole,
        SupportsTvRole,
        AdultRole,
        P2pRole,
        OfficialRole,
        ProtectedAddonRole,
    };
    Q_ENUM(Role)

    explicit AddonListModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setItems(const QVector<AddonItemEntry>& items);
    void clear();

signals:
    void countChanged();

private:
    QVector<AddonItemEntry> m_items;
};

} // namespace stremio::qt
