pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.Popup {
    id: passwordResetDialogRoot

    property string initialEmail: ""
    property string validationError: ""
    property Item previouslyFocusedItem: null

    modal: true
    focus: true
    anchors.centerIn: T.Overlay.overlay
    width: 400
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    padding: Theme.spaceXl
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

    function capturePreviousFocus(): void {
        const focused = Window.window.activeFocusItem;
        passwordResetDialogRoot.previouslyFocusedItem = (focused !== null && focused !== passwordResetDialogRoot
                                                         && focused !== passwordResetDialogRoot.contentItem) ? focused :
                                                                                                               null;
    }

    function restorePreviousFocus(): void {
        if (passwordResetDialogRoot.previouslyFocusedItem !== null) {
            passwordResetDialogRoot.previouslyFocusedItem.forceActiveFocus();
            passwordResetDialogRoot.previouslyFocusedItem = null;
        }
    }

    Component.onCompleted: {
        emailInput.setInputKeyNavigationTab(cancelResetButton);
        emailInput.setInputKeyNavigationBacktab(continueResetButton);
    }

    function submitReset(): void {
        if (!AuthController.requestPasswordReset(emailInput.text)) {
            passwordResetDialogRoot.validationError = qsTr("Please enter a valid email address");
            return;
        }
        passwordResetDialogRoot.validationError = "";
        passwordResetDialogRoot.close();
    }

    onOpened: {
        passwordResetDialogRoot.capturePreviousFocus();
        passwordResetDialogRoot.validationError = "";
        emailInput.text = passwordResetDialogRoot.initialEmail;
        emailInput.forceInputFocus();
    }

    onClosed: passwordResetDialogRoot.restorePreviousFocus()

    background: Rectangle {
        radius: Theme.radiusLg
        color: Theme.modalBackground
        border.color: Theme.borderStrong
        border.width: Theme.borderWidth
    }

    contentItem: ColumnLayout {
        spacing: Theme.spaceLg

        Text {
            text: qsTr("Reset Password")
            color: Theme.textPrimary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontH2
            font.weight: Font.Bold
        }

        Text {
            Layout.fillWidth: true
            text: qsTr("Enter your account email address and we will open Stremio password recovery in your browser.")
            color: Theme.textSecondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontCaption
            wrapMode: Text.WordWrap
        }

        AppBanner {
            Layout.fillWidth: true
            message: passwordResetDialogRoot.validationError
            severity: "error"
            // No dismiss button: it would sit inside the dialog focus trap
            // and break the loop. The error clears as soon as the user edits.
            dismissible: false
            onDismissed: passwordResetDialogRoot.validationError = ""
        }

        AppTextField {
            id: emailInput

            Layout.fillWidth: true
            label: qsTr("Email address")
            placeholderText: qsTr("you@example.com")
            hasError: passwordResetDialogRoot.validationError.length > 0
            onTextEditedByUser: passwordResetDialogRoot.validationError = ""
            onSubmitted: passwordResetDialogRoot.submitReset()
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spaceMd

            AppButton {
                id: cancelResetButton

                Layout.fillWidth: true
                variant: "secondary"
                text: qsTr("Cancel")
                KeyNavigation.backtab: emailInput.textInputItem
                onClicked: passwordResetDialogRoot.close()
            }

            AppButton {
                id: continueResetButton

                Layout.fillWidth: true
                variant: "primary"
                text: qsTr("Continue")
                Accessible.defaultButton: true
                KeyNavigation.tab: emailInput.textInputItem
                onClicked: passwordResetDialogRoot.submitReset()
            }
        }
    }
}
