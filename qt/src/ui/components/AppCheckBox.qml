pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.CheckBox {
    id: appCheckBoxRoot

    property string linkText: ""

    signal linkClicked

    focusPolicy: Qt.StrongFocus
    Accessible.role: Accessible.CheckBox
    Accessible.name: linkText.length > 0 ? (text + " " + linkText) : text
    Accessible.checkable: true
    Accessible.checked: checked

    implicitHeight: Math.max(implicitIndicatorHeight, implicitContentHeight)
    implicitWidth: implicitIndicatorWidth + spacing + implicitContentWidth
    spacing: Theme.spaceSm
    leftPadding: implicitIndicatorWidth + spacing

    indicator: Rectangle {
        implicitWidth: 18
        implicitHeight: 18
        y: appCheckBoxRoot.height / 2 - height / 2
        radius: 5
        color: appCheckBoxRoot.checked ? Theme.accent : Theme.controlBackground
        border.color: appCheckBoxRoot.visualFocus ? Theme.focusRingColor : (appCheckBoxRoot.checked ? Theme.accent :
                                                                                                      Theme.borderStrong)

        border.width: appCheckBoxRoot.visualFocus ? Theme.focusRingWidth : Theme.borderWidth

        AppIcon {
            anchors.centerIn: parent
            visible: appCheckBoxRoot.checked
            iconName: "checkmark"
            iconSize: 12
            tintColor: Theme.textOnAccent
        }
    }

    contentItem: RowLayout {
        id: contentRow

        spacing: Theme.spaceXxs

        Text {
            text: appCheckBoxRoot.text
            color: Theme.textSecondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontCaption
            verticalAlignment: Text.AlignVCenter
            wrapMode: Text.WordWrap
        }

        T.Button {
            id: linkBtn

            visible: appCheckBoxRoot.linkText.length > 0
            text: appCheckBoxRoot.linkText
            focusPolicy: Qt.StrongFocus
            padding: 2
            Accessible.role: Accessible.Link
            Accessible.name: appCheckBoxRoot.linkText
            onClicked: appCheckBoxRoot.linkClicked()

            background: Rectangle {
                color: "transparent"
                radius: 3
                border.color: linkBtn.visualFocus ? Theme.focusRingColor : "transparent"
                border.width: linkBtn.visualFocus ? Theme.focusRingWidth : 0
            }

            contentItem: Text {
                text: linkBtn.text
                color: Theme.accentHover
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontCaption
                font.underline: linkBtn.hovered || linkBtn.visualFocus
            }
        }
    }
}
