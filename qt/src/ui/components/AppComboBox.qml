pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.ComboBox {
    id: appComboBoxRoot

    property string prefixText: ""

    implicitWidth: Math.max(150, triggerRow.implicitWidth + leftPadding + rightPadding)
    implicitHeight: Theme.controlHeight
    leftPadding: Theme.spaceLg
    rightPadding: Theme.spaceMd
    focusPolicy: Qt.StrongFocus
    Accessible.role: Accessible.ComboBox
    Accessible.name: prefixText.length > 0 ? (prefixText + " " + currentText) : currentText

    background: Rectangle {
        radius: Theme.radiusPill
        color: appComboBoxRoot.down ? Theme.surfacePressed : (appComboBoxRoot.hovered ? Theme.controlHover :
                                                                                        Theme.controlBackground)

        border.color: appComboBoxRoot.activeFocus ? Theme.focusRing : (appComboBoxRoot.hovered ? Theme.borderStrong :
                                                                                                 Theme.border)

        border.width: appComboBoxRoot.activeFocus ? 2 : 1
    }

    RowLayout {
        id: triggerRow

        anchors.fill: parent
        anchors.leftMargin: appComboBoxRoot.leftPadding
        anchors.rightMargin: appComboBoxRoot.rightPadding
        spacing: Theme.spaceSm

        Text {
            Layout.fillWidth: true
            text: appComboBoxRoot.prefixText.length > 0 ? (appComboBoxRoot.prefixText + ": " + appComboBoxRoot.displayText) :
                                                          appComboBoxRoot.displayText
            color: Theme.textPrimary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontBody
            font.weight: Font.Medium
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
        }

        AppIcon {
            iconName: appComboBoxRoot.popup.visible ? "chevron-up" : "chevron-down"
            iconSize: 14
            tintColor: Theme.textSecondary
            Layout.alignment: Qt.AlignVCenter
        }
    }

    delegate: T.ItemDelegate {
        id: comboDelegate

        required property string modelData
        required property int index

        width: ListView.view.width
        implicitHeight: 36
        highlighted: appComboBoxRoot.highlightedIndex === index
        hoverEnabled: true

        background: Rectangle {
            radius: Theme.radiusSm
            color: comboDelegate.highlighted || comboDelegate.hovered ? Theme.surfaceHover : "transparent"
        }

        contentItem: RowLayout {
            spacing: Theme.spaceSm

            Text {
                Layout.fillWidth: true
                text: comboDelegate.modelData
                color: appComboBoxRoot.currentIndex === comboDelegate.index ? Theme.textPrimary : Theme.textSecondary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontBody
                font.weight: appComboBoxRoot.currentIndex === comboDelegate.index ? Font.DemiBold : Font.Normal
                elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter
            }

            AppIcon {
                visible: appComboBoxRoot.currentIndex === comboDelegate.index
                iconName: "checkmark"
                iconSize: 14
                tintColor: Theme.accent
            }
        }
    }

    popup: T.Popup {
        y: appComboBoxRoot.height + 6
        width: Math.max(appComboBoxRoot.width, 200)
        implicitHeight: Math.min(contentItem.implicitHeight + 12, 340)
        padding: 6

        background: Rectangle {
            radius: Theme.radiusMd
            color: Theme.modalBackground
            border.color: Theme.borderStrong
            border.width: 1
        }

        contentItem: ListView {
            clip: true
            implicitHeight: contentHeight
            model: appComboBoxRoot.popup.visible ? appComboBoxRoot.delegateModel : null
            currentIndex: appComboBoxRoot.highlightedIndex
            boundsBehavior: Flickable.StopAtBounds

            T.ScrollIndicator.vertical: T.ScrollIndicator {}
        }
    }
}
