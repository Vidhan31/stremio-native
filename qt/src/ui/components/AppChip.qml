pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import Stremio

T.Button {
    id: appChipRoot

    property bool selected: false
    // Only selection controls (sort, season, filter-option chips) expose
    // checkable/selectable state; link-action chips stay plain buttons.
    property bool selectionControl: false

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: 30
    leftPadding: Theme.spaceMd
    rightPadding: Theme.spaceMd
    focusPolicy: Qt.StrongFocus
    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.checkable: selectionControl
    Accessible.checked: selectionControl && selected
    Accessible.selectable: selectionControl
    Accessible.selected: selectionControl && selected

    background: Rectangle {
        radius: Theme.radiusPill
        color: {
            if (appChipRoot.selected) {
                return appChipRoot.hovered ? Theme.accentHover : Theme.accent;
            }
            return appChipRoot.down ? Theme.overlayPressed : (appChipRoot.hovered ? Theme.overlayHover : Theme.overlay);
        }
        // Selected state is also conveyed by font weight (below) and, in
        // high contrast, by a bright border — never by fill color alone.
        border.color: appChipRoot.visualFocus ? Theme.focusRingColor : (appChipRoot.selected ? (Theme.highContrast
                                                                                                ? Theme.textPrimary :
                                                                                                  "transparent") :
                                                                                               Theme.borderSubtle)

        border.width: appChipRoot.visualFocus ? Theme.focusRingWidth : Theme.borderWidth
    }

    contentItem: Text {
        id: labelItem

        text: appChipRoot.text
        textFormat: Text.PlainText
        color: appChipRoot.selected ? Theme.textOnAccent : Theme.textSecondary
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontCaption
        font.weight: appChipRoot.selected ? Font.DemiBold : Font.Medium
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
}
