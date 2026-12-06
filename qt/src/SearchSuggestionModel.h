#pragma once

#include "BridgeTypes.h"

#include <QAbstractListModel>
#include <QVector>
#include <QtQml/qqmlregistration.h>

namespace stremio::qt {

class SearchSuggestionModel final : public QAbstractListModel {
    Q_OBJECT
    QML_ELEMENT
    QML_UNCREATABLE("SearchSuggestionModel is owned by SearchController")

    Q_PROPERTY(int count READ count NOTIFY countChanged FINAL)

public:
    enum Role {
        MediaIdRole = Qt::UserRole + 1,
        MediaTypeRole,
        TitleRole,
        ReleaseInfoRole,
        PosterSourceRole,
    };
    Q_ENUM(Role)

    explicit SearchSuggestionModel(QObject* parent = nullptr);

    int rowCount(const QModelIndex& parent = QModelIndex()) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    int count() const;
    void setSuggestions(const QVector<SearchSuggestionEntry>& suggestions);
    void clear();

signals:
    void countChanged();

private:
    QVector<SearchSuggestionEntry> m_suggestions;
};

} // namespace stremio::qt
