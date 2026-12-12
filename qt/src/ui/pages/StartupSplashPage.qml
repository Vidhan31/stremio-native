pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Stremio

Rectangle {
    id: startupSplashPageRoot

    color: Theme.background

    property string lastAnnouncedError: ""

    // Application-data directory creation fails in qt-bridge before the
    // logger is initialized, so that failure has no log record to point
    // at; it gets its own path-free recovery instruction. Other startup
    // errors keep the generic message. The raw error is never shown or
    // announced: it can contain the full local application-data path.
    // BridgeClient identifies the data-folder failure because string
    // searching does not compile under strict AOT.
    readonly property string startupErrorMessage: BridgeClient.sessionError.length === 0 ? "" : (
                                                                                               BridgeClient.sessionErrorIsDataFolderFailure
                                                                                               ? qsTr("Stremio could not create its application data folder. Check that there is enough free disk space and that your account can write to your local data folder, then try again.") :
                                                                                                 qsTr("Stremio could not initialize. Try again, or check the log file if the problem continues."))

    Connections {
        target: BridgeClient

        function onSessionStateChanged(): void {
            if (BridgeClient.sessionError.length > 0 && BridgeClient.sessionError
                    !== startupSplashPageRoot.lastAnnouncedError) {
                startupSplashPageRoot.lastAnnouncedError = BridgeClient.sessionError;
                ThemeHelper.announce(startupSplashPageRoot, BridgeClient.sessionErrorIsDataFolderFailure ? qsTr(
                                                                                                               "Stremio could not create its application data folder. Check that there is enough free disk space and that your account can write to your local data folder, then try again.") :
                                                                                                           qsTr("Stremio could not initialize. Try again, or check the log file if the problem continues."),
                                     true);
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

        AppBusyIndicator {
            Layout.alignment: Qt.AlignHCenter
            visible: BridgeClient.sessionError.length === 0
            implicitWidth: 28
            implicitHeight: 28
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
            // Sanitized summary only: the raw session error (which is also
            // the banner's accessible description) can expose local paths.
            message: startupSplashPageRoot.startupErrorMessage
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
