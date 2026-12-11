pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.Popup {
    id: customizationDialogRoot

    property Item previouslyFocusedItem: null

    function capturePreviousFocus(): void {
        const focused = Window.window.activeFocusItem;
        customizationDialogRoot.previouslyFocusedItem = (focused !== null && focused !== customizationDialogRoot
                                                         && focused !== customizationDialogRoot.contentItem) ? focused :
                                                                                                               null;
    }

    function restorePreviousFocus(): void {
        if (customizationDialogRoot.previouslyFocusedItem !== null) {
            customizationDialogRoot.previouslyFocusedItem.forceActiveFocus();
            customizationDialogRoot.previouslyFocusedItem = null;
        }
    }

    modal: true
    focus: true
    anchors.centerIn: T.Overlay.overlay
    width: Math.min(760, parent ? parent.width - Theme.spaceXl * 2 : 760)
    height: Math.min(680, parent ? parent.height - Theme.spaceXl * 2 : 680)
    padding: Theme.spaceXl
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

    Component.onCompleted: {
        if (ContentSettingsController.dialogOpen) {
            customizationDialogRoot.open();
        }
    }

    onOpened: {
        customizationDialogRoot.capturePreviousFocus();
        customizationPane.focusSearchField();
    }

    onClosed: {
        customizationDialogRoot.restorePreviousFocus();
        if (ContentSettingsController.dialogOpen) {
            ContentSettingsController.close();
        }
        ContentSettingsController.clearTargetProfile();
    }

    Connections {
        target: ContentSettingsController

        function onDialogOpenChanged(): void {
            if (ContentSettingsController.dialogOpen && !customizationDialogRoot.opened) {
                customizationDialogRoot.open();
            } else if (!ContentSettingsController.dialogOpen && customizationDialogRoot.opened) {
                customizationDialogRoot.close();
            }
        }
    }

    background: Rectangle {
        radius: Theme.radiusLg
        color: Theme.modalBackground
        border.color: Theme.borderStrong
        border.width: Theme.borderWidth
    }

    contentItem: ColumnLayout {
        spacing: Theme.spaceLg

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spaceMd

            Text {
                Layout.fillWidth: true
                text: qsTr("Customize Catalogs")
                textFormat: Text.PlainText
                color: Theme.textPrimary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontH2
                font.weight: Font.Bold
            }

            AppIconButton {
                id: closeCustomizationButton

                iconName: "close"
                iconSize: 16
                buttonSize: 32
                tooltipText: qsTr("Close")
                onClicked: customizationDialogRoot.close()
            }
        }

        Text {
            visible: ContentSettingsController.targetProfileId.length > 0
            Layout.fillWidth: true
            text: qsTr("Customizing %1").arg(ContentSettingsController.targetProfileName)
            textFormat: Text.PlainText
            color: Theme.textMuted
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontCaption
        }

        CatalogCustomizationPane {
            id: customizationPane

            Layout.fillWidth: true
            Layout.fillHeight: true
        }
    }
}
