#include "CalendarController.h"

#include "BridgeClient.h"
#include "ControllerUtils.h"
#include "qt_bridge_cxx/lib.h"

#include <QByteArray>

namespace stremio::qt {

CalendarController::CalendarController(BridgeClient* bridge, QObject* parent)
    : QObject(parent)
    , m_bridge(bridge)
    , m_cellsModel(new CalendarCellListModel(this))
    , m_selectedDayItemsModel(new CalendarItemListModel(this)) {
    if (m_bridge != nullptr) {
        connect(m_bridge, &BridgeClient::calendarLoadingChanged, this, &CalendarController::handleCalendarLoading);
        connect(m_bridge, &BridgeClient::calendarSynced, this, &CalendarController::handleCalendarSynced);
        connect(m_bridge, &BridgeClient::profileSwitchedCleanup, this,
                &CalendarController::handleProfileSwitchedCleanup);
        m_bridge->replayCalendarState();
    }
}

CalendarController* CalendarController::create(QQmlEngine* qmlEngine, QJSEngine* jsEngine) {
    return createBridgeController<CalendarController>(qmlEngine, jsEngine);
}

bool CalendarController::loading() const {
    return m_loading;
}

int CalendarController::selectedYear() const {
    return m_selectedYear;
}

QString CalendarController::selectedMonth() const {
    return m_selectedMonth;
}

QString CalendarController::previousMonth() const {
    return m_previousMonth;
}

QString CalendarController::nextMonth() const {
    return m_nextMonth;
}

QStringList CalendarController::weekdayNames() const {
    static const QStringList kWeekdays = {
        QStringLiteral("Monday"), QStringLiteral("Tuesday"),  QStringLiteral("Wednesday"), QStringLiteral("Thursday"),
        QStringLiteral("Friday"), QStringLiteral("Saturday"), QStringLiteral("Sunday"),
    };
    return kWeekdays;
}

int CalendarController::rowCount() const {
    return m_rowCount;
}

int CalendarController::selectedDay() const {
    return m_selectedDay;
}

bool CalendarController::selectedDayIsToday() const {
    return m_selectedDayIsToday;
}

CalendarCellListModel* CalendarController::cellsModel() const {
    return m_cellsModel;
}

CalendarItemListModel* CalendarController::selectedDayItemsModel() const {
    return m_selectedDayItemsModel;
}

void CalendarController::previous() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.calendar_previous(); });
}

void CalendarController::next() {
    if (m_bridge.isNull()) {
        return;
    }
    m_bridge->withActiveSession([](const auto& session) { session.calendar_next(); });
}

void CalendarController::selectDay(int day) {
    if (day <= 0 || m_selectedDay == day) {
        return;
    }
    bool found = false;
    for (const auto& cell : m_cells) {
        if (!cell.blank && cell.day == day) {
            found = true;
            break;
        }
    }
    if (!found) {
        return;
    }
    m_selectedDay = day;
    m_cellsModel->setSelectedDay(day);
    syncSelectedDayItems();
    emit selectedDayChanged();
}

void CalendarController::selectItem(const QString& metaId, const QString& mediaType, const QString& videoId) {
    if (m_bridge.isNull() || metaId.isEmpty()) {
        return;
    }
    const QByteArray idUtf8 = metaId.toUtf8();
    const QByteArray typeUtf8 = mediaType.toUtf8();
    const QByteArray videoUtf8 = videoId.toUtf8();
    m_bridge->withActiveSession([&idUtf8, &typeUtf8, &videoUtf8](const auto& session) {
        session.calendar_select_item(rust::Str(idUtf8.constData(), static_cast<std::size_t>(idUtf8.size())),
                                     rust::Str(typeUtf8.constData(), static_cast<std::size_t>(typeUtf8.size())),
                                     rust::Str(videoUtf8.constData(), static_cast<std::size_t>(videoUtf8.size())));
    });
}

void CalendarController::handleCalendarLoading(bool loading) {
    if (m_loading == loading) {
        return;
    }
    m_loading = loading;
    emit calendarChanged();
}

void CalendarController::handleCalendarSynced(const CalendarSyncState& state) {
    const bool sameMonth = m_selectedYear == state.selectedYear && m_selectedMonth == state.selectedMonth;
    m_loading = false;
    m_selectedYear = state.selectedYear;
    m_selectedMonth = state.selectedMonth;
    m_previousMonth = state.previousMonth;
    m_nextMonth = state.nextMonth;
    m_rowCount = state.rowCount;
    m_cells = state.cells;

    int nextSelectedDay = 0;
    if (sameMonth && m_selectedDay > 0) {
        for (const auto& cell : m_cells) {
            if (!cell.blank && cell.day == m_selectedDay) {
                nextSelectedDay = m_selectedDay;
                break;
            }
        }
    }
    if (nextSelectedDay == 0) {
        int firstNonBlankDay = 0;
        int firstItemDay = 0;
        for (const auto& cell : m_cells) {
            if (cell.blank) {
                continue;
            }
            if (firstNonBlankDay == 0) {
                firstNonBlankDay = cell.day;
            }
            if (cell.today) {
                nextSelectedDay = cell.day;
                break;
            }
            if (firstItemDay == 0 && !cell.items.isEmpty()) {
                firstItemDay = cell.day;
            }
        }
        if (nextSelectedDay == 0) {
            nextSelectedDay = firstItemDay != 0 ? firstItemDay : firstNonBlankDay;
        }
    }

    m_selectedDay = nextSelectedDay;
    m_cellsModel->setCells(m_cells, m_selectedDay);
    syncSelectedDayItems();
    emit calendarChanged();
    emit selectedDayChanged();
}

void CalendarController::handleProfileSwitchedCleanup() {
    m_loading = false;
    m_selectedYear = 0;
    m_selectedMonth.clear();
    m_previousMonth.clear();
    m_nextMonth.clear();
    m_rowCount = 0;
    m_selectedDay = 0;
    m_selectedDayIsToday = false;
    m_cells.clear();
    m_cellsModel->clear();
    m_selectedDayItemsModel->clear();
    emit calendarChanged();
    emit selectedDayChanged();
}

void CalendarController::syncSelectedDayItems() {
    m_selectedDayIsToday = false;
    for (const auto& cell : m_cells) {
        if (!cell.blank && cell.day == m_selectedDay) {
            m_selectedDayIsToday = cell.today;
            m_selectedDayItemsModel->setItems(cell.items);
            return;
        }
    }
    m_selectedDayItemsModel->clear();
}

} // namespace stremio::qt
