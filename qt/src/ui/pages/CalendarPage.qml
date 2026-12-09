pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Item {
    id: calendarPageRoot

    readonly property bool showCalendarContent: AuthController.authenticated || CalendarController.cellsModel.count > 0

    // Unauthenticated empty state
    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(calendarPageRoot.width - 48, 440)
        spacing: Theme.spaceLg
        visible: !calendarPageRoot.showCalendarContent

        Rectangle {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: 72
            Layout.preferredHeight: 72
            radius: 36
            color: Theme.surface
            border.color: Theme.border
            border.width: 1

            AppIcon {
                anchors.centerIn: parent
                iconName: "calendar-outline"
                iconSize: 32
                tintColor: Theme.accentHover
            }
        }

        Text {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            text: qsTr("Schedule your personal watching calendar")
            color: Theme.textPrimary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontH1
            font.weight: Font.Bold
            wrapMode: Text.WordWrap
        }

        Text {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            text: qsTr("Log in to see release dates for series in your Library.")
            color: Theme.textSecondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontBody
            wrapMode: Text.WordWrap
        }
    }

    // Authenticated calendar view
    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.spaceXl
        anchors.rightMargin: Theme.spaceXl
        anchors.topMargin: Theme.spaceSm
        anchors.bottomMargin: Theme.spaceLg
        spacing: Theme.spaceLg
        visible: calendarPageRoot.showCalendarContent

        // Left: Month navigation + 7-column calendar grid
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Theme.spaceMd

            // Month switcher header
            RowLayout {
                Layout.fillWidth: true
                Layout.preferredHeight: 48
                spacing: Theme.spaceLg

                Item {
                    Layout.fillWidth: true
                }

                AppButton {
                    objectName: "calendarPrevMonthButton"
                    variant: "ghost"
                    iconName: "chevron-back"
                    text: CalendarController.previousMonth
                    enabled: !CalendarController.loading && CalendarController.previousMonth.length > 0
                    Accessible.name: qsTr("Previous month %1").arg(CalendarController.previousMonth)
                    onClicked: CalendarController.previous()
                }

                ColumnLayout {
                    Layout.preferredWidth: 160
                    spacing: 0

                    Text {
                        Layout.fillWidth: true
                        horizontalAlignment: Text.AlignHCenter
                        text: CalendarController.selectedYear > 0 ? ("" + CalendarController.selectedYear) : ""
                        color: Theme.textMuted
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontCaption
                        font.weight: Font.Medium
                    }

                    Text {
                        objectName: "calendarMonthTitle"
                        Layout.fillWidth: true
                        horizontalAlignment: Text.AlignHCenter
                        text: CalendarController.selectedMonth
                        color: Theme.textPrimary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontH1
                        font.weight: Font.Bold
                    }
                }

                T.Button {
                    id: nextMonthButton
                    objectName: "calendarNextMonthButton"

                    enabled: !CalendarController.loading && CalendarController.nextMonth.length > 0
                    implicitWidth: nextBtnRow.implicitWidth + 28
                    implicitHeight: Theme.controlHeight
                    Accessible.name: qsTr("Next month %1").arg(CalendarController.nextMonth)
                    onClicked: CalendarController.next()

                    background: Rectangle {
                        radius: Theme.radiusMd
                        color: !nextMonthButton.enabled ? "transparent" : (nextMonthButton.down ? Theme.overlayPressed : (
                                                                                                      nextMonthButton.hovered
                                                                                                      ? Theme.overlayHover :
                                                                                                        "transparent"))
                        border.width: nextMonthButton.activeFocus ? 1 : 0
                        border.color: nextMonthButton.activeFocus ? Theme.focusRing : "transparent"
                    }

                    contentItem: RowLayout {
                        id: nextBtnRow
                        spacing: Theme.spaceSm

                        Text {
                            text: CalendarController.nextMonth
                            color: nextMonthButton.enabled ? Theme.textPrimary : Theme.textMuted
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontBody
                            font.weight: Font.DemiBold
                        }

                        AppIcon {
                            iconName: "chevron-forward"
                            iconSize: 16
                            tintColor: nextMonthButton.enabled ? Theme.textPrimary : Theme.textMuted
                        }
                    }
                }

                Item {
                    Layout.fillWidth: true
                }
            }

            // Weekday header row
            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceXxs

                Repeater {
                    model: CalendarController.weekdayNames

                    delegate: Text {
                        required property string modelData

                        Layout.fillWidth: true
                        Layout.preferredWidth: 1
                        horizontalAlignment: Text.AlignHCenter
                        text: modelData
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontCaption
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                    }
                }
            }

            // Loading state
            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true
                visible: CalendarController.loading

                ColumnLayout {
                    anchors.centerIn: parent
                    spacing: Theme.spaceMd

                    Rectangle {
                        Layout.alignment: Qt.AlignHCenter
                        Layout.preferredWidth: 48
                        Layout.preferredHeight: 48
                        radius: 24
                        color: Theme.surface
                        border.color: Theme.border
                        border.width: 1

                        AppIcon {
                            anchors.centerIn: parent
                            iconName: "calendar"
                            iconSize: 22
                            tintColor: Theme.accentHover
                        }
                    }

                    Text {
                        Layout.alignment: Qt.AlignHCenter
                        text: qsTr("Loading calendar…")
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
                    }
                }
            }

            // Month day grid
            GridLayout {
                id: calendarGrid
                objectName: "calendarGrid"

                Layout.fillWidth: true
                Layout.fillHeight: true
                columns: 7
                columnSpacing: Theme.spaceXxs
                rowSpacing: Theme.spaceXxs
                visible: !CalendarController.loading

                Repeater {
                    model: CalendarController.cellsModel

                    delegate: T.AbstractButton {
                        id: dayCellRoot

                        required property bool blank
                        required property int day
                        required property bool today
                        required property bool selected
                        required property int itemCount
                        required property CalendarItemListModel itemsModel

                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.preferredWidth: 1
                        Layout.preferredHeight: 1
                        enabled: !dayCellRoot.blank
                        Accessible.name: dayCellRoot.blank ? "" : qsTr("%1 %2, %3 items").arg(
                                                                 CalendarController.selectedMonth).arg(
                                                                 dayCellRoot.day).arg(dayCellRoot.itemCount)
                        onClicked: CalendarController.selectDay(dayCellRoot.day)

                        background: Rectangle {
                            radius: Theme.radiusSm
                            color: {
                                if (dayCellRoot.blank) {
                                    return "transparent";
                                }
                                if (dayCellRoot.selected) {
                                    return Theme.surfacePressed;
                                }
                                if (dayCellRoot.hovered) {
                                    return Theme.surfaceHover;
                                }
                                return Theme.surface;
                            }
                            border.width: dayCellRoot.blank ? 0 : (dayCellRoot.selected || dayCellRoot.activeFocus ? 2 :
                                                                                                                     1)
                            border.color: {
                                if (dayCellRoot.blank) {
                                    return "transparent";
                                }
                                if (dayCellRoot.activeFocus) {
                                    return Theme.focusRing;
                                }
                                if (dayCellRoot.selected) {
                                    return Theme.accent;
                                }
                                return Theme.borderSubtle;
                            }
                        }

                        contentItem: Item {
                            visible: !dayCellRoot.blank
                            clip: true

                            RowLayout {
                                id: cellHeaderRow
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.top: parent.top
                                anchors.margins: Theme.spaceXs
                                spacing: Theme.spaceXxs

                                Rectangle {
                                    Layout.preferredWidth: 26
                                    Layout.preferredHeight: 26
                                    radius: 13
                                    color: dayCellRoot.today ? Theme.accent : "transparent"

                                    Text {
                                        anchors.centerIn: parent
                                        text: dayCellRoot.day > 0 ? ("" + dayCellRoot.day) : ""
                                        color: dayCellRoot.today ? Theme.textOnAccent : Theme.textPrimary
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontCaption
                                        font.weight: dayCellRoot.today || dayCellRoot.selected ? Font.Bold : Font.Medium
                                    }
                                }

                                Item {
                                    Layout.fillWidth: true
                                }

                                Rectangle {
                                    visible: dayCellRoot.itemCount > 0
                                    Layout.preferredHeight: 20
                                    Layout.preferredWidth: countText.implicitWidth + 10
                                    radius: Theme.radiusPill
                                    color: Theme.accentSoft

                                    Text {
                                        id: countText
                                        anchors.centerIn: parent
                                        text: "" + dayCellRoot.itemCount
                                        color: Theme.accentHover
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                        font.weight: Font.Bold
                                    }
                                }
                            }

                            Row {
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.top: cellHeaderRow.bottom
                                anchors.bottom: parent.bottom
                                anchors.margins: Theme.spaceXs
                                spacing: Theme.spaceXxs
                                visible: dayCellRoot.itemCount > 0
                                clip: true

                                Repeater {
                                    model: dayCellRoot.itemsModel

                                    delegate: T.AbstractButton {
                                        id: posterButton

                                        required property int index
                                        required property string metaId
                                        required property string mediaType
                                        required property string videoId
                                        required property string title
                                        required property string posterSource

                                        visible: index < 3
                                        height: parent ? parent.height : 0
                                        width: height * 2 / 3
                                        Accessible.name: posterButton.title
                                        onClicked: CalendarController.selectItem(posterButton.metaId,
                                                                                 posterButton.mediaType,
                                                                                 posterButton.videoId)

                                        background: Rectangle {
                                            radius: Theme.radiusSm
                                            color: Theme.controlBackground
                                            border.width: posterButton.hovered ? 1 : 0
                                            border.color: Theme.accentHover
                                        }

                                        contentItem: Image {
                                            source: posterButton.posterSource
                                            fillMode: Image.PreserveAspectCrop
                                            asynchronous: true
                                            cache: true
                                            mipmap: false
                                            sourceSize.width: ThemeHelper.cappedLogicalSize(Math.round(
                                                                                                posterButton.width),
                                                                                            Screen.devicePixelRatio,
                                                                                            256)
                                            sourceSize.height: ThemeHelper.cappedLogicalSize(Math.round(
                                                                                                 posterButton.height),
                                                                                             Screen.devicePixelRatio,
                                                                                             256)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Right: Selected day schedule panel
        Rectangle {
            objectName: "calendarDayDrawer"
            Layout.preferredWidth: Theme.previewDrawerWidth
            Layout.fillHeight: true
            radius: Theme.radiusLg
            color: Theme.backgroundElevated
            border.color: Theme.border
            border.width: 1
            visible: CalendarController.selectedDay > 0 && !CalendarController.loading

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: Theme.spaceLg
                spacing: Theme.spaceMd

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceSm

                    Text {
                        Layout.fillWidth: true
                        text: CalendarController.selectedDay > 0 ? qsTr("%1 %2, %3").arg(
                                                                       CalendarController.selectedMonth).arg(
                                                                       CalendarController.selectedDay).arg(
                                                                       CalendarController.selectedYear) : ""
                        color: Theme.textPrimary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontH2
                        font.weight: Font.Bold
                        elide: Text.ElideRight
                    }

                    Rectangle {
                        visible: CalendarController.selectedDayIsToday
                        Layout.preferredHeight: 22
                        Layout.preferredWidth: todayBadgeText.implicitWidth + 14
                        radius: Theme.radiusPill
                        color: Theme.accentSoft

                        Text {
                            id: todayBadgeText
                            anchors.centerIn: parent
                            text: qsTr("Today")
                            color: Theme.accentHover
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontMicro
                            font.weight: Font.Bold
                        }
                    }
                }

                Rectangle {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 1
                    color: Theme.borderSubtle
                }

                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: CalendarController.selectedDayItemsModel.count === 0

                    ColumnLayout {
                        anchors.centerIn: parent
                        width: parent.width - 24
                        spacing: Theme.spaceSm

                        AppIcon {
                            Layout.alignment: Qt.AlignHCenter
                            iconName: "calendar-outline"
                            iconSize: 28
                            tintColor: Theme.textMuted
                        }

                        Text {
                            Layout.fillWidth: true
                            horizontalAlignment: Text.AlignHCenter
                            text: qsTr("No releases scheduled for this day")
                            color: Theme.textSecondary
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontBody
                            wrapMode: Text.WordWrap
                        }
                    }
                }

                ListView {
                    id: selectedDayList
                    objectName: "calendarSelectedDayList"

                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: CalendarController.selectedDayItemsModel.count > 0
                    clip: true
                    spacing: Theme.spaceSm
                    model: CalendarController.selectedDayItemsModel

                    T.ScrollBar.vertical: AppScrollBar {}

                    delegate: T.AbstractButton {
                        id: dayItemDelegate

                        required property string metaId
                        required property string mediaType
                        required property string videoId
                        required property string title
                        required property string posterSource

                        width: selectedDayList.width
                        height: 84
                        Accessible.name: dayItemDelegate.title
                        onClicked: CalendarController.selectItem(dayItemDelegate.metaId, dayItemDelegate.mediaType,
                                                                 dayItemDelegate.videoId)

                        background: Rectangle {
                            radius: Theme.radiusMd
                            color: dayItemDelegate.down ? Theme.surfacePressed : (dayItemDelegate.hovered
                                                                                  ? Theme.surfaceHover : Theme.surface)
                            border.width: dayItemDelegate.activeFocus ? 2 : 1
                            border.color: dayItemDelegate.activeFocus ? Theme.focusRing : Theme.borderSubtle
                        }

                        contentItem: RowLayout {
                            spacing: Theme.spaceMd

                            Rectangle {
                                Layout.preferredWidth: 46
                                Layout.preferredHeight: 68
                                radius: Theme.radiusSm
                                color: Theme.controlBackground
                                clip: true

                                Image {
                                    anchors.fill: parent
                                    source: dayItemDelegate.posterSource
                                    fillMode: Image.PreserveAspectCrop
                                    asynchronous: true
                                    cache: true
                                    mipmap: false
                                    sourceSize.width: ThemeHelper.cappedLogicalSize(46, Screen.devicePixelRatio, 256)
                                    sourceSize.height: ThemeHelper.cappedLogicalSize(68, Screen.devicePixelRatio, 256)
                                }
                            }

                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: Theme.spaceXxs

                                Text {
                                    Layout.fillWidth: true
                                    text: dayItemDelegate.title
                                    color: Theme.textPrimary
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontBody
                                    font.weight: Font.DemiBold
                                    elide: Text.ElideRight
                                    maximumLineCount: 2
                                    wrapMode: Text.WordWrap
                                }

                                Text {
                                    Layout.fillWidth: true
                                    text: dayItemDelegate.mediaType.length > 0 ? dayItemDelegate.mediaType : qsTr(
                                                                                     "series")
                                    font.capitalization: Font.AllUppercase
                                    color: Theme.textMuted
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontMicro
                                    font.weight: Font.Medium
                                    elide: Text.ElideRight
                                }
                            }

                            AppIcon {
                                iconName: "chevron-forward"
                                iconSize: 16
                                tintColor: Theme.textMuted
                            }
                        }
                    }
                }
            }
        }
    }
}
