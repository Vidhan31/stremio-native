pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import Stremio

T.Button {
    id: appIconButtonRoot

    required property string iconName
    property int iconSize: 18
    property int buttonSize: 38
    property color iconColor: Theme.textPrimary
    property color fillColor: "transparent"
    property color hoverColor: Theme.overlayHover
    property color pressedColor: Theme.overlayPressed
    property int buttonRadius: Math.max(buttonSize, 36) / 2
    property string tooltipText: ""
    property string accessibleName: ""

    // Interactive hit area never drops below 36x36 logical pixels.
    implicitWidth: Math.max(buttonSize, 36)
    implicitHeight: Math.max(buttonSize, 36)
    focusPolicy: Qt.StrongFocus
    Accessible.role: Accessible.Button
    Accessible.name: accessibleName.length > 0 ? accessibleName : (tooltipText.length > 0 ? tooltipText : iconName)

    background: Rectangle {
        radius: appIconButtonRoot.buttonRadius
        color: !appIconButtonRoot.enabled ? "transparent" : (appIconButtonRoot.down ? appIconButtonRoot.pressedColor : (
                                                                                          appIconButtonRoot.hovered
                                                                                          ? appIconButtonRoot.hoverColor :
                                                                                            appIconButtonRoot.fillColor))
        border.color: appIconButtonRoot.visualFocus ? Theme.focusRingColor : "transparent"
        border.width: appIconButtonRoot.visualFocus ? Theme.focusRingWidth : 0

        Behavior on color {
            enabled: !Theme.reducedMotion
            ColorAnimation {
                duration: Theme.animFast
            }
        }
    }

    contentItem: Item {
        AppIcon {
            anchors.centerIn: parent
            iconName: appIconButtonRoot.iconName
            iconSize: appIconButtonRoot.iconSize
            tintColor: appIconButtonRoot.enabled ? appIconButtonRoot.iconColor : Theme.textMuted
        }
    }
}
