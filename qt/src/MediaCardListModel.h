#pragma once

#include "BridgeTypes.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class MediaCardListModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("MediaCardListModel is owned by its parent controller")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        MediaIdRole = Qt::UserRole + 1,
        MediaTypeRole,
        VideoIdRole,
        TitleRole,
        PosterUrlRole,
        PosterSourceRole,
        DescriptionRole,
        ShowCheckmarkRole,
        ShowProgressRole,
        ProgressValueRole,
        NewVideosRole,
        CanPlayRole,
    };
    Q_ENUM(Role)

    explicit MediaCardListModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setCards(const QVector<MediaCardEntry>& cards);
    void clear();

signals:
    void countChanged();

private:
    QVector<MediaCardEntry> m_cards;
};

} // namespace stremio::qt
