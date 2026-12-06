pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import Stremio

T.Button {
    id: appChipRoot

    property bool selected: false

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: 30
    leftPadding: Theme.spaceMd
    rightPadding: Theme.spaceMd
    focusPolicy: Qt.StrongFocus
    Accessible.role: Accessible.Button
    Accessible.name: text

    background: Rectangle {
        radius: Theme.radiusPill
        color: {
            if (appChipRoot.selected) {
                return appChipRoot.hovered ? Theme.accentHover : Theme.accent;
            }
            return appChipRoot.down ? Theme.overlayPressed : (appChipRoot.hovered ? Theme.overlayHover : Theme.overlay);
        }
        border.color: appChipRoot.activeFocus ? Theme.focusRing : (appChipRoot.selected ? "transparent" :
                                                                                          Theme.borderSubtle)

        border.width: appChipRoot.activeFocus ? 2 : 1
    }

    contentItem: Text {
        id: labelItem

        text: appChipRoot.text
        color: appChipRoot.selected ? Theme.textOnAccent : Theme.textSecondary
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontCaption
        font.weight: appChipRoot.selected ? Font.DemiBold : Font.Medium
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
}
