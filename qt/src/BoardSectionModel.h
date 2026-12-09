#pragma once

#include "BridgeTypes.h"
#include "MediaCardListModel.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class BoardSectionModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("BoardSectionModel is owned by BoardController or SearchController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        TitleRole = Qt::UserRole + 1,
        MediaTypeRole,
        CatalogIdRole,
        AddonBaseRole,
        CatalogIndexRole,
        LoadingRole,
        ErrorMessageRole,
        IsContinueWatchingRole,
        PosterShapeRole,
        HasItemsRole,
        CardsModelRole,
    };
    Q_ENUM(Role)

    explicit BoardSectionModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setSections(const QVector<BoardSectionEntry>& sections);
    void clear();

signals:
    void countChanged();

private:
    struct SectionRow {
        BoardSectionEntry entry;
        MediaCardListModel* cardsModel = nullptr;
    };

    QVector<SectionRow> m_sections;
};

} // namespace stremio::qt
