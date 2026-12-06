#pragma once

#include "BridgeTypes.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class EpisodeListModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("EpisodeListModel is owned by DetailsController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        EpisodeIdRole = Qt::UserRole + 1,
        TitleRole,
        ReleasedRole,
        ThumbnailSourceRole,
        SeasonRole,
        EpisodeNumRole,
        IsUpcomingRole,
        IsWatchedRole,
        IsScheduledRole,
        ProgressRole,
        CanPlayRole,
    };
    Q_ENUM(Role)

    explicit EpisodeListModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setEpisodes(const QVector<EpisodeEntry>& episodes);
    void clear();

signals:
    void countChanged();

private:
    QVector<EpisodeEntry> m_episodes;
};

} // namespace stremio::qt
