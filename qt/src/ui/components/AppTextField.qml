pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

ColumnLayout {
    id: appTextFieldRoot

    property string label: ""
    property alias text: input.text
    property string placeholderText: ""
    property bool isPassword: false
    property bool passwordVisible: false
    property bool clearable: false
    property bool hasError: false
    property string leadingIcon: ""
    property alias inputEnabled: input.enabled
    property alias textInputItem: input
    property alias clearButtonItem: clearButton
    property alias labelItem: fieldLabel
    property bool searchEdit: false

    signal submitted
    signal cleared
    signal textEditedByUser(string value)

    spacing: Theme.spaceXs

    function forceInputFocus(): void {
        input.forceActiveFocus();
    }

    function clearInput(): void {
        input.clear();
    }

    // Dialogs trap Tab by linking the inner input into their focus loop.
    function setInputKeyNavigationTab(item: Item): void {
        input.KeyNavigation.tab = item;
    }

    function setInputKeyNavigationBacktab(item: Item): void {
        input.KeyNavigation.backtab = item;
    }

    function updateLabelledBy(): void {
        if (appTextFieldRoot.label.length > 0) {
            input.Accessible.labelledBy = fieldLabel;
        }
    }

    Component.onCompleted: appTextFieldRoot.updateLabelledBy()
    onLabelChanged: appTextFieldRoot.updateLabelledBy()

    Text {
        id: fieldLabel

        visible: appTextFieldRoot.label.length > 0
        text: appTextFieldRoot.label
        color: Theme.textSecondary
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontCaption
        font.weight: Font.Medium
    }

    Rectangle {
        Layout.fillWidth: true
        implicitHeight: Theme.controlHeightLg
        radius: Theme.radiusMd
        color: Theme.controlBackground
        border.color: appTextFieldRoot.hasError ? Theme.danger : (input.activeFocus ? Theme.focusRing : Theme.border)
        border.width: input.activeFocus ? Theme.focusRingWidth : Theme.borderWidth

        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: Theme.spaceMd
            anchors.rightMargin: Theme.spaceSm
            spacing: Theme.spaceSm

            AppIcon {
                visible: appTextFieldRoot.leadingIcon.length > 0
                iconName: appTextFieldRoot.leadingIcon
                iconSize: 16
                tintColor: Theme.textMuted
                Layout.alignment: Qt.AlignVCenter
            }

            T.TextField {
                id: input

                Layout.fillWidth: true
                Layout.fillHeight: true
                color: Theme.textPrimary
                placeholderText: appTextFieldRoot.placeholderText
                placeholderTextColor: Theme.textMuted
                selectionColor: Theme.accentSoft
                selectedTextColor: Theme.textPrimary
                echoMode: (appTextFieldRoot.isPassword && !appTextFieldRoot.passwordVisible) ? TextInput.Password :
                                                                                               TextInput.Normal
                verticalAlignment: TextInput.AlignVCenter
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontBody
                focus: true
                Accessible.name: appTextFieldRoot.label.length > 0 ? appTextFieldRoot.label :
                                                                     appTextFieldRoot.placeholderText
                Accessible.searchEdit: appTextFieldRoot.searchEdit
                onTextEdited: appTextFieldRoot.textEditedByUser(input.text)
                onAccepted: appTextFieldRoot.submitted()
            }

            AppIconButton {
                id: clearButton

                visible: appTextFieldRoot.clearable && input.text.length > 0
                iconName: "close"
                iconSize: 13
                buttonSize: 28
                iconColor: Theme.textMuted
                tooltipText: qsTr("Clear")
                Layout.alignment: Qt.AlignVCenter
                onClicked: {
                    input.clear();
                    appTextFieldRoot.textEditedByUser("");
                    appTextFieldRoot.cleared();
                }
            }

            AppIconButton {
                visible: appTextFieldRoot.isPassword
                iconName: appTextFieldRoot.passwordVisible ? "eye-off" : "eye"
                iconSize: 16
                buttonSize: 30
                iconColor: Theme.textSecondary
                tooltipText: appTextFieldRoot.passwordVisible ? qsTr("Hide password") : qsTr("Show password")
                Layout.alignment: Qt.AlignVCenter
                onClicked: appTextFieldRoot.passwordVisible = !appTextFieldRoot.passwordVisible
            }
        }
    }
}
