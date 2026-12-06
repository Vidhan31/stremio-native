#pragma once

#include "BridgeTypes.h"

#include <QObject>
#include <QPointer>
#include <QString>
#include <QtQml/qqmlregistration.h>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class NavigationState final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(int activeTab READ activeTab NOTIFY stateChanged FINAL)
    Q_PROPERTY(bool showDetails READ showDetails NOTIFY stateChanged FINAL)
    Q_PROPERTY(bool showPlayer READ showPlayer NOTIFY stateChanged FINAL)
    Q_PROPERTY(bool showAddonDetails READ showAddonDetails NOTIFY stateChanged FINAL)
    Q_PROPERTY(bool canGoBack READ canGoBack NOTIFY stateChanged FINAL)
    Q_PROPERTY(bool canGoForward READ canGoForward NOTIFY stateChanged FINAL)
    Q_PROPERTY(QString searchQuery READ searchQuery NOTIFY stateChanged FINAL)
    Q_PROPERTY(QString discoverPreviewId READ discoverPreviewId NOTIFY stateChanged FINAL)
    Q_PROPERTY(QString detailsMediaId READ detailsMediaId NOTIFY stateChanged FINAL)

public:
    enum TabIndex {
        BoardTab = 0,
        DiscoverTab = 1,
        LibraryTab = 2,
        AddonsTab = 3,
        SettingsTab = 4,
        CalendarTab = 5,
        SearchTab = 6,
    };
    Q_ENUM(TabIndex)

    explicit NavigationState(BridgeClient* bridge, QObject* parent = nullptr);
    static NavigationState* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    int activeTab() const;
    bool showDetails() const;
    bool showPlayer() const;
    bool showAddonDetails() const;
    bool canGoBack() const;
    bool canGoForward() const;
    QString searchQuery() const;
    QString discoverPreviewId() const;
    QString detailsMediaId() const;

    Q_INVOKABLE void selectTab(int tab);
    Q_INVOKABLE void back();
    Q_INVOKABLE void forward();

signals:
    void stateChanged();

private:
    void handleNavigationChanged(const NavigationSnapshotState& state);
    void handleSelectTabRequested(int tab);

    QPointer<BridgeClient> m_bridge;
    NavigationSnapshotState m_state;
};

} // namespace stremio::qt
