#pragma once

#include "BoardSectionModel.h"
#include "BridgeTypes.h"
#include "SearchSuggestionModel.h"

#include <QObject>
#include <QPointer>
#include <QString>
#include <QtQml/qqmlregistration.h>

#include <cstdint>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class SearchController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(QString query READ query NOTIFY queryChanged FINAL)
    Q_PROPERTY(QString submittedQuery READ submittedQuery NOTIFY submittedQueryChanged FINAL)
    Q_PROPERTY(int catalogCount READ catalogCount NOTIFY resultsChanged FINAL)
    Q_PROPERTY(bool loading READ loading NOTIFY resultsChanged FINAL)
    Q_PROPERTY(bool hasSuggestions READ hasSuggestions NOTIFY suggestionsChanged FINAL)
    Q_PROPERTY(stremio::qt::SearchSuggestionModel* suggestionsModel READ suggestionsModel CONSTANT FINAL)
    Q_PROPERTY(stremio::qt::BoardSectionModel* resultsModel READ resultsModel CONSTANT FINAL)

public:
    explicit SearchController(BridgeClient* bridge, QObject* parent = nullptr);
    static SearchController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    QString query() const;
    QString submittedQuery() const;
    int catalogCount() const;
    bool loading() const;
    bool hasSuggestions() const;
    SearchSuggestionModel* suggestionsModel() const;
    BoardSectionModel* resultsModel() const;

    Q_INVOKABLE void editQuery(const QString& query);
    Q_INVOKABLE void submitSearch(const QString& query);
    Q_INVOKABLE void openItem(const QString& mediaId, const QString& mediaType, const QString& videoId);
    Q_INVOKABLE void catalogVisible(int index);
    Q_INVOKABLE void clearSuggestions();

signals:
    void queryChanged();
    void submittedQueryChanged();
    void suggestionsChanged();
    void resultsChanged();

private:
    void handleLocalSynced(const QVector<SearchSuggestionEntry>& suggestions);
    void handleSearchSubmitted(const QString& query);
    void handleResultsSynced(const SearchResultsSyncState& state);
    void handleProfileSwitchedCleanup();

    QPointer<BridgeClient> m_bridge;
    SearchSuggestionModel* m_suggestionsModel = nullptr;
    BoardSectionModel* m_resultsModel = nullptr;
    QString m_query;
    QString m_submittedQuery;
    int m_catalogCount = 0;
    bool m_loading = false;
    std::uint64_t m_queryGeneration = 0;
};

} // namespace stremio::qt
