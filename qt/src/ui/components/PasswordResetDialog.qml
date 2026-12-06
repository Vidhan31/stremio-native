pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.Popup {
    id: passwordResetDialogRoot

    property string initialEmail: ""

    modal: true
    anchors.centerIn: T.Overlay.overlay
    width: 400
    padding: Theme.spaceXl
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

    onOpened: {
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

        AppTextField {
            id: emailInput

            Layout.fillWidth: true
            label: qsTr("Email address")
            placeholderText: qsTr("you@example.com")
            onSubmitted: {
                AuthController.requestPasswordReset(emailInput.text);
                passwordResetDialogRoot.close();
            }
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
                onClicked: {
                    AuthController.requestPasswordReset(emailInput.text);
                    passwordResetDialogRoot.close();
                }
            }
        }
    }
}
