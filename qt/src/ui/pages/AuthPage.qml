pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Rectangle {
    id: authPageRoot

    property bool registerMode: false
    property bool tosAccepted: false
    property bool privacyAccepted: false
    property bool marketingAccepted: false
    property string localValidationError: ""

    color: Theme.background

    function clearFormSecrets(): void {
        passwordField.clearInput();
        confirmPasswordField.clearInput();
    }

    function submitActiveForm(): void {
        if (AuthController.loading) {
            return;
        }
        if (authPageRoot.registerMode) {
            if (passwordField.text !== confirmPasswordField.text) {
                AuthController.clearError();
                authPageRoot.localValidationError = qsTr("Passwords do not match");
                return;
            }
            authPageRoot.localValidationError = "";
            AuthController.submitRegister(emailField.text, passwordField.text, authPageRoot.tosAccepted,
                                          authPageRoot.privacyAccepted, authPageRoot.marketingAccepted);
        } else {
            authPageRoot.localValidationError = "";
            AuthController.submitLogin(emailField.text, passwordField.text);
        }
    }

    onLocalValidationErrorChanged: {
        if (localValidationError.length > 0) {
            ThemeHelper.announce(authPageRoot, localValidationError, true);
        }
    }

    Connections {
        target: AuthController

        function onAuthErrorChanged(): void {
            if (AuthController.errorMessage.length > 0) {
                ThemeHelper.announce(authPageRoot, AuthController.errorMessage, true);
            }
        }

        function onSubmissionCompleted(): void {
            authPageRoot.localValidationError = "";
            authPageRoot.clearFormSecrets();
            authPageRoot.tosAccepted = false;
            authPageRoot.privacyAccepted = false;
            authPageRoot.marketingAccepted = false;
        }
    }

    Image {
        anchors.fill: parent
        source: "qrc:/qt/qml/Stremio/assets/images/intro-background.png"
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: false
        sourceSize.width: 1920
        sourceSize.height: 1080
        opacity: status === Image.Ready ? 0.35 : 0.0
    }

    Rectangle {
        anchors.fill: parent
        gradient: Gradient {
            GradientStop {
                position: 0.0
                color: "#d90c0b11"
            }
            GradientStop {
                position: 0.5
                color: "#e60c0b11"
            }
            GradientStop {
                position: 1.0
                color: "#f80c0b11"
            }
        }
    }

    Flickable {
        anchors.fill: parent
        contentWidth: width
        contentHeight: Math.max(height, cardWrapper.implicitHeight + Theme.space2xl * 2)
        boundsBehavior: Flickable.StopAtBounds

        T.ScrollBar.vertical: AppScrollBar {}

        Item {
            id: cardWrapper

            width: parent.width
            implicitHeight: authCard.implicitHeight
            height: Math.max(parent.height, authCard.implicitHeight + Theme.space2xl)

            Rectangle {
                id: authCard

                anchors.centerIn: parent
                width: Math.min(authPageRoot.width - 40, 440)
                implicitHeight: cardCol.implicitHeight + Theme.space2xl * 2
                radius: Theme.radiusLg
                color: Theme.backgroundElevated
                border.color: Theme.border
                border.width: Theme.borderWidth

                ColumnLayout {
                    id: cardCol

                    anchors.fill: parent
                    anchors.margins: Theme.space2xl
                    spacing: Theme.spaceLg

                    Image {
                        Layout.alignment: Qt.AlignHCenter
                        Layout.preferredWidth: 148
                        Layout.preferredHeight: 44
                        sourceSize.width: 296
                        sourceSize.height: 88
                        fillMode: Image.PreserveAspectFit
                        source: "qrc:/qt/qml/Stremio/assets/images/stremio-logo.svg"
                        Accessible.name: qsTr("Stremio")
                    }

                    Text {
                        Layout.fillWidth: true
                        horizontalAlignment: Text.AlignHCenter
                        text: authPageRoot.registerMode ? qsTr("Create your Stremio account") : qsTr(
                                                              "Sign in to Stremio")
                        color: Theme.textPrimary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontH2
                        font.weight: Font.Bold
                    }

                    // Mode switcher
                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: 42
                        radius: Theme.radiusMd
                        color: Theme.railBackground
                        border.color: Theme.borderSubtle
                        border.width: Theme.borderWidth

                        RowLayout {
                            anchors.fill: parent
                            anchors.margins: 4
                            spacing: 4

                            AppButton {
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                variant: !authPageRoot.registerMode ? "primary" : "ghost"
                                text: qsTr("Sign in")
                                onClicked: {
                                    authPageRoot.registerMode = false;
                                    authPageRoot.localValidationError = "";
                                    AuthController.clearError();
                                }
                            }

                            AppButton {
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                variant: authPageRoot.registerMode ? "primary" : "ghost"
                                text: qsTr("Sign up")
                                onClicked: {
                                    authPageRoot.registerMode = true;
                                    authPageRoot.localValidationError = "";
                                    AuthController.clearError();
                                }
                            }
                        }
                    }

                    AppBanner {
                        Layout.fillWidth: true
                        message: authPageRoot.localValidationError.length > 0 ? authPageRoot.localValidationError :
                                                                                AuthController.errorMessage
                        severity: "error"
                        // Announced by the page-level handlers above instead.
                        announceOnShow: false
                        onDismissed: {
                            authPageRoot.localValidationError = "";
                            AuthController.clearError();
                        }
                    }

                    AppTextField {
                        id: emailField

                        Layout.fillWidth: true
                        label: qsTr("Email")
                        placeholderText: qsTr("you@example.com")
                        inputEnabled: !AuthController.loading
                        hasError: AuthController.errorMessage.length > 0
                        onTextEditedByUser: {
                            authPageRoot.localValidationError = "";
                            AuthController.clearError();
                        }
                        onSubmitted: passwordField.forceInputFocus()
                    }

                    AppTextField {
                        id: passwordField

                        Layout.fillWidth: true
                        label: qsTr("Password")
                        placeholderText: qsTr("Enter your password")
                        isPassword: true
                        inputEnabled: !AuthController.loading
                        hasError: AuthController.errorMessage.length > 0 || authPageRoot.localValidationError.length > 0
                        onTextEditedByUser: {
                            authPageRoot.localValidationError = "";
                            AuthController.clearError();
                        }
                        onSubmitted: {
                            if (authPageRoot.registerMode) {
                                confirmPasswordField.forceInputFocus();
                            } else {
                                authPageRoot.submitActiveForm();
                            }
                        }
                    }

                    AppTextField {
                        id: confirmPasswordField

                        visible: authPageRoot.registerMode
                        Layout.fillWidth: true
                        label: qsTr("Confirm password")
                        placeholderText: qsTr("Re-enter your password")
                        isPassword: true
                        inputEnabled: !AuthController.loading
                        hasError: authPageRoot.localValidationError.length > 0
                        onTextEditedByUser: authPageRoot.localValidationError = ""
                        onSubmitted: authPageRoot.submitActiveForm()
                    }

                    ColumnLayout {
                        visible: authPageRoot.registerMode
                        Layout.fillWidth: true
                        spacing: Theme.spaceXs

                        AppCheckBox {
                            Layout.fillWidth: true
                            text: qsTr("I accept the")
                            linkText: qsTr("Terms & Conditions")
                            checked: authPageRoot.tosAccepted
                            enabled: !AuthController.loading
                            onToggled: {
                                authPageRoot.tosAccepted = checked;
                                AuthController.clearError();
                            }
                            onLinkClicked: BridgeClient.openExternalUrl("https://www.stremio.com/tos")
                        }

                        AppCheckBox {
                            Layout.fillWidth: true
                            text: qsTr("I accept the")
                            linkText: qsTr("Privacy Policy")
                            checked: authPageRoot.privacyAccepted
                            enabled: !AuthController.loading
                            onToggled: {
                                authPageRoot.privacyAccepted = checked;
                                AuthController.clearError();
                            }
                            onLinkClicked: BridgeClient.openExternalUrl("https://www.stremio.com/privacy")
                        }

                        AppCheckBox {
                            Layout.fillWidth: true
                            text: qsTr("Receive product news and updates")
                            checked: authPageRoot.marketingAccepted
                            enabled: !AuthController.loading
                            onToggled: authPageRoot.marketingAccepted = checked
                        }
                    }

                    RowLayout {
                        visible: !authPageRoot.registerMode
                        Layout.fillWidth: true

                        Item {
                            Layout.fillWidth: true
                        }

                        AppButton {
                            id: forgotBtn

                            variant: "ghost"
                            implicitHeight: 28
                            leftPadding: Theme.spaceSm
                            rightPadding: Theme.spaceSm
                            text: qsTr("Forgot password?")
                            enabled: !AuthController.loading
                            onClicked: passwordResetDialog.open()
                        }
                    }

                    AppButton {
                        Layout.fillWidth: true
                        variant: "primary"
                        implicitHeight: Theme.controlHeightLg
                        busy: AuthController.loading
                        enabled: !AuthController.loading
                        text: authPageRoot.registerMode ? qsTr("Create account") : qsTr("Sign in")
                        Accessible.defaultButton: true
                        onClicked: authPageRoot.submitActiveForm()
                    }

                    AppButton {
                        visible: AuthController.loading
                        Layout.fillWidth: true
                        variant: "secondary"
                        text: qsTr("Cancel authentication")
                        onClicked: AuthController.cancelAuth()
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spaceMd

                        Rectangle {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 1
                            color: Theme.borderSubtle
                        }

                        Text {
                            text: qsTr("OR")
                            color: Theme.textMuted
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontMicro
                            font.weight: Font.Bold
                        }

                        Rectangle {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 1
                            color: Theme.borderSubtle
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spaceSm

                        AppButton {
                            Layout.fillWidth: true
                            variant: "facebook"
                            iconName: "facebook"
                            text: qsTr("Facebook")
                            enabled: !AuthController.loading
                            onClicked: AuthController.facebookLogin()
                        }

                        AppButton {
                            Layout.fillWidth: true
                            variant: "apple"
                            iconName: "macos"
                            text: qsTr("Apple")
                            enabled: !AuthController.loading
                            onClicked: AuthController.appleLogin()
                        }
                    }

                    AppButton {
                        Layout.fillWidth: true
                        variant: "ghost"
                        text: qsTr("Continue as Guest")
                        enabled: !AuthController.loading
                        onClicked: {
                            authPageRoot.localValidationError = "";
                            AuthController.guestLogin();
                        }
                    }
                }
            }
        }
    }

    PasswordResetDialog {
        id: passwordResetDialog

        initialEmail: emailField.text
    }
}
