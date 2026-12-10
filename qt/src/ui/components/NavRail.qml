pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Rectangle {
    id: navRailRoot

    implicitWidth: Theme.railWidth
    color: Theme.railBackground
    border.color: Theme.borderSubtle
    border.width: Theme.borderWidth

    ColumnLayout {
        anchors.fill: parent
        anchors.topMargin: Theme.spaceMd
        anchors.bottomMargin: Theme.spaceLg
        spacing: Theme.spaceSm

        T.Button {
            id: logoButton

            implicitWidth: 44
            implicitHeight: 44
            Layout.alignment: Qt.AlignHCenter
            Layout.bottomMargin: Theme.spaceMd
            focusPolicy: Qt.StrongFocus
            Accessible.role: Accessible.Button
            Accessible.name: qsTr("Home")
            onClicked: NavigationState.selectTab(NavigationState.BoardTab)

            background: Rectangle {
                radius: Theme.radiusMd
                color: logoButton.hovered ? Theme.overlayHover : "transparent"
                border.color: logoButton.visualFocus ? Theme.focusRingColor : "transparent"
                border.width: logoButton.visualFocus ? Theme.focusRingWidth : 0
            }

            contentItem: Item {
                Image {
                    anchors.centerIn: parent
                    width: 28
                    height: 28
                    sourceSize.width: 56
                    sourceSize.height: 56
                    fillMode: Image.PreserveAspectFit
                    source: "qrc:/qt/qml/Stremio/assets/images/app_icon.png"
                    Accessible.ignored: true
                }
            }
        }

        NavRailButton {
            Layout.alignment: Qt.AlignHCenter
            tabIndex: NavigationState.BoardTab
            activeIcon: "home"
            inactiveIcon: "home-outline"
            label: qsTr("Board")
        }

        NavRailButton {
            Layout.alignment: Qt.AlignHCenter
            tabIndex: NavigationState.DiscoverTab
            activeIcon: "discover"
            inactiveIcon: "discover-outline"
            label: qsTr("Discover")
        }

        NavRailButton {
            Layout.alignment: Qt.AlignHCenter
            tabIndex: NavigationState.LibraryTab
            activeIcon: "library"
            inactiveIcon: "library-outline"
            label: qsTr("Library")
        }

        NavRailButton {
            Layout.alignment: Qt.AlignHCenter
            tabIndex: NavigationState.CalendarTab
            activeIcon: "calendar"
            inactiveIcon: "calendar-outline"
            label: qsTr("Calendar")
        }

        NavRailButton {
            Layout.alignment: Qt.AlignHCenter
            tabIndex: NavigationState.AddonsTab
            activeIcon: "addons"
            inactiveIcon: "addons-outline"
            label: qsTr("Addons")
        }

        Item {
            Layout.fillHeight: true
        }

        NavRailButton {
            Layout.alignment: Qt.AlignHCenter
            tabIndex: NavigationState.SettingsTab
            activeIcon: "settings"
            inactiveIcon: "settings-outline"
            label: qsTr("Settings")
        }
    }
}
