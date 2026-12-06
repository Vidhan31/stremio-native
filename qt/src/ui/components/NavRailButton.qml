pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import Stremio

T.Button {
    id: navRailButtonRoot

    required property int tabIndex
    required property string activeIcon
    required property string inactiveIcon
    required property string label

    readonly property bool isCurrent: NavigationState.activeTab === tabIndex

    implicitWidth: 46
    implicitHeight: 46
    focusPolicy: Qt.StrongFocus
    Accessible.role: Accessible.Button
    Accessible.name: label
    onClicked: NavigationState.selectTab(tabIndex)

    background: Rectangle {
        radius: Theme.radiusMd
        color: navRailButtonRoot.isCurrent ? Theme.accentSoft : (navRailButtonRoot.down ? Theme.overlayPressed : (
                                                                                              navRailButtonRoot.hovered
                                                                                              ? Theme.overlayHover :
                                                                                                "transparent"))
        border.color: navRailButtonRoot.activeFocus ? Theme.focusRing : (navRailButtonRoot.isCurrent ? Theme.accent :
                                                                                                       "transparent")

        border.width: navRailButtonRoot.activeFocus ? 2 : (navRailButtonRoot.isCurrent ? 1 : 0)
    }

    contentItem: Item {
        AppIcon {
            anchors.centerIn: parent
            iconName: navRailButtonRoot.isCurrent ? navRailButtonRoot.activeIcon : navRailButtonRoot.inactiveIcon
            iconSize: 22
            tintColor: navRailButtonRoot.isCurrent ? Theme.accentHover : (navRailButtonRoot.hovered ? Theme.textPrimary :
                                                                                                      Theme.textSecondary)
        }
    }
}
