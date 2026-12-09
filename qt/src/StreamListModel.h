#pragma once

#include "BridgeTypes.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class StreamListModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("StreamListModel is owned by DetailsController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        StreamIdRole = Qt::UserRole + 1,
        NameRole,
        DescriptionRole,
        ProviderRole,
        ThumbnailSourceRole,
        ProgressRole,
        ScoreRole,
        ScoreSummaryRole,
        FilteredRole,
    };
    Q_ENUM(Role)

    explicit StreamListModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setStreams(const QVector<StreamEntry>& streams);
    void clear();

signals:
    void countChanged();

private:
    QVector<StreamEntry> m_streams;
};

} // namespace stremio::qt
