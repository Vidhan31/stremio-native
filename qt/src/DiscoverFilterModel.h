#pragma once

#include "BridgeTypes.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class DiscoverFilterModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("DiscoverFilterModel is owned by DiscoverController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        ExtraNameRole = Qt::UserRole + 1,
        ExtraLabelRole,
        OptionValueRole,
        LabelRole,
        SelectedRole,
    };
    Q_ENUM(Role)

    explicit DiscoverFilterModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setOptions(const QVector<DiscoverExtraOptionEntry>& options);
    void clear();

signals:
    void countChanged();

private:
    QVector<DiscoverExtraOptionEntry> m_options;
};

} // namespace stremio::qt
