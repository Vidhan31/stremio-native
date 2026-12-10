pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Rectangle {
    id: startupSplashPageRoot

    color: Theme.background

    property string lastAnnouncedError: ""

    Connections {
        target: BridgeClient

        function onSessionStateChanged(): void {
            if (BridgeClient.sessionError.length > 0 && BridgeClient.sessionError
                    !== startupSplashPageRoot.lastAnnouncedError) {
                startupSplashPageRoot.lastAnnouncedError = BridgeClient.sessionError;
                ThemeHelper.announce(startupSplashPageRoot, BridgeClient.sessionError, true);
            } else if (BridgeClient.sessionError.length === 0) {
                startupSplashPageRoot.lastAnnouncedError = "";
            }
        }
    }

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(startupSplashPageRoot.width - 48, 460)
        spacing: Theme.spaceLg

        Image {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: 180
            Layout.preferredHeight: 54
            sourceSize.width: 360
            sourceSize.height: 108
            fillMode: Image.PreserveAspectFit
            source: "qrc:/qt/qml/Stremio/assets/images/stremio-logo.svg"
            Accessible.name: qsTr("Stremio")
        }

        T.BusyIndicator {
            id: splashBusyIndicator

            Layout.alignment: Qt.AlignHCenter
            visible: BridgeClient.sessionError.length === 0
            running: visible && !Theme.reducedMotion
            implicitWidth: 28
            implicitHeight: 28

            contentItem: Rectangle {
                radius: width / 2
                color: "transparent"
                border.color: Theme.accent
                border.width: 3

                RotationAnimator on rotation {
                    from: 0
                    to: 360
                    duration: 900
                    loops: Animation.Infinite
                    running: splashBusyIndicator.visible && !Theme.reducedMotion
                }
            }
        }

        Text {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            text: BridgeClient.sessionError.length > 0 ? qsTr("Could not initialize Stremio session") : qsTr(
                                                             "Preparing your Stremio workspace...")
            color: BridgeClient.sessionError.length > 0 ? Theme.danger : Theme.textSecondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontBody
            wrapMode: Text.WordWrap
        }

        AppBanner {
            Layout.fillWidth: true
            message: BridgeClient.sessionError
            severity: "error"
            dismissible: false
            // Announced by the page-level handler above instead.
            announceOnShow: false
        }

        AppButton {
            Layout.alignment: Qt.AlignHCenter
            visible: BridgeClient.sessionError.length > 0
            variant: "primary"
            text: qsTr("Retry")
            onClicked: BridgeClient.startSession()
        }
    }
}
