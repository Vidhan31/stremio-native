pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.Popup {
    id: passwordResetDialogRoot

    property string initialEmail: ""
    property string validationError: ""

    modal: true
    anchors.centerIn: T.Overlay.overlay
    width: 400
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    padding: Theme.spaceXl
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

    function submitReset(): void {
        if (!AuthController.requestPasswordReset(emailInput.text)) {
            passwordResetDialogRoot.validationError = qsTr("Please enter a valid email address");
            return;
        }
        passwordResetDialogRoot.validationError = "";
        passwordResetDialogRoot.close();
    }

    onOpened: {
        passwordResetDialogRoot.validationError = "";
        emailInput.text = passwordResetDialogRoot.initialEmail;
        emailInput.forceInputFocus();
    }

    background: Rectangle {
        radius: Theme.radiusLg
        color: Theme.modalBackground
        border.color: Theme.borderStrong
        border.width: 1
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
                Layout.fillWidth: true
                variant: "secondary"
                text: qsTr("Cancel")
                onClicked: passwordResetDialogRoot.close()
            }

            AppButton {
                Layout.fillWidth: true
                variant: "primary"
                text: qsTr("Continue")
                onClicked: passwordResetDialogRoot.submitReset()
            }
        }
    }
}
