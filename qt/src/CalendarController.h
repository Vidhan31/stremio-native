#pragma once

#include "BridgeTypes.h"
#include "CalendarCellListModel.h"
#include "CalendarItemListModel.h"

#include <QObject>
#include <QPointer>
#include <QString>
#include <QtQml/qqmlregistration.h>

class QJSEngine;
class QQmlEngine;

namespace stremio::qt {

class BridgeClient;

class CalendarController final : public QObject {
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(bool loading READ loading NOTIFY calendarChanged FINAL)
    Q_PROPERTY(int selectedYear READ selectedYear NOTIFY calendarChanged FINAL)
    Q_PROPERTY(QString selectedMonth READ selectedMonth NOTIFY calendarChanged FINAL)
    Q_PROPERTY(QString previousMonth READ previousMonth NOTIFY calendarChanged FINAL)
    Q_PROPERTY(QString nextMonth READ nextMonth NOTIFY calendarChanged FINAL)
    Q_PROPERTY(QStringList weekdayNames READ weekdayNames CONSTANT FINAL)
    Q_PROPERTY(int rowCount READ rowCount NOTIFY calendarChanged FINAL)
    Q_PROPERTY(int selectedDay READ selectedDay NOTIFY selectedDayChanged FINAL)
    Q_PROPERTY(bool selectedDayIsToday READ selectedDayIsToday NOTIFY selectedDayChanged FINAL)
    Q_PROPERTY(stremio::qt::CalendarCellListModel* cellsModel READ cellsModel CONSTANT FINAL)
    Q_PROPERTY(stremio::qt::CalendarItemListModel* selectedDayItemsModel READ selectedDayItemsModel CONSTANT FINAL)

public:
    explicit CalendarController(BridgeClient* bridge, QObject* parent = nullptr);
    static CalendarController* create(QQmlEngine* qmlEngine, QJSEngine* jsEngine);

    bool loading() const;
    int selectedYear() const;
    QString selectedMonth() const;
    QString previousMonth() const;
    QString nextMonth() const;
    QStringList weekdayNames() const;
    int rowCount() const;
    int selectedDay() const;
    bool selectedDayIsToday() const;
    CalendarCellListModel* cellsModel() const;
    CalendarItemListModel* selectedDayItemsModel() const;

    Q_INVOKABLE void previous();
    Q_INVOKABLE void next();
    Q_INVOKABLE void selectDay(int day);
    Q_INVOKABLE void selectItem(const QString& metaId, const QString& mediaType, const QString& videoId);

signals:
    void calendarChanged();
    void selectedDayChanged();

private:
    void handleCalendarLoading(bool loading);
    void handleCalendarSynced(const CalendarSyncState& state);
    void handleProfileSwitchedCleanup();
    void syncSelectedDayItems();

    QPointer<BridgeClient> m_bridge;
    CalendarCellListModel* m_cellsModel = nullptr;
    CalendarItemListModel* m_selectedDayItemsModel = nullptr;
    QVector<CalendarCellEntry> m_cells;
    bool m_loading = false;
    int m_selectedYear = 0;
    QString m_selectedMonth;
    QString m_previousMonth;
    QString m_nextMonth;
    int m_rowCount = 0;
    int m_selectedDay = 0;
    bool m_selectedDayIsToday = false;
};

} // namespace stremio::qt
