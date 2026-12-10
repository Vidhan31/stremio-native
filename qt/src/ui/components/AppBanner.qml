pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Stremio

Rectangle {
    id: appBannerRoot

    required property string message
    property string severity: "error" // "error" | "warning" | "info"
    property string primaryActionLabel: ""
    property string secondaryActionLabel: ""
    property bool dismissible: true
    // Pages that announce their errors themselves (auth, startup) opt out
    // here to avoid speaking the same message twice.
    property bool announceOnShow: true
    property string lastAnnouncedMessage: ""

    function announceIfNeeded(): void {
        if (!announceOnShow || !visible || message.length === 0 || message === lastAnnouncedMessage) {
            return;
        }
        lastAnnouncedMessage = message;
        ThemeHelper.announce(appBannerRoot, message, severity === "error");
    }

    signal primaryActionTriggered
    signal secondaryActionTriggered
    signal dismissed

    readonly property color toneColor: {
        if (severity === "warning") {
            return Theme.warning;
        }
        if (severity === "info") {
            return Theme.info;
        }
        return Theme.danger;
    }

    readonly property string severityLabel: severity === "warning" ? qsTr("Warning") : (severity === "info" ? qsTr(
                                                                                                                  "Info") : qsTr(
                                                                                                                  "Error"))

    visible: message.length > 0
    Accessible.role: Accessible.AlertMessage
    Accessible.name: severityLabel
    Accessible.description: message

    onVisibleChanged: {
        if (!visible) {
            lastAnnouncedMessage = "";
        } else {
            announceIfNeeded();
        }
    }
    onMessageChanged: {
        if (message.length === 0) {
            lastAnnouncedMessage = "";
        } else {
            announceIfNeeded();
        }
    }
    radius: Theme.radiusMd
    color: Theme.backgroundElevated
    border.color: toneColor
    border.width: Theme.borderWidth
    implicitHeight: Math.max(46, row.implicitHeight + Theme.spaceMd * 2)

    RowLayout {
        id: row

        anchors.fill: parent
        anchors.leftMargin: Theme.spaceLg
        anchors.rightMargin: Theme.spaceMd
        anchors.topMargin: Theme.spaceSm
        anchors.bottomMargin: Theme.spaceSm
        spacing: Theme.spaceMd

        AppIcon {
            iconName: appBannerRoot.severity === "info" ? "checkmark" : "warning"
            iconSize: 18
            tintColor: appBannerRoot.toneColor
            Layout.alignment: Qt.AlignVCenter
        }

        Text {
            text: appBannerRoot.severityLabel
            color: appBannerRoot.toneColor
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontCaption
            font.weight: Font.Bold
            Layout.alignment: Qt.AlignVCenter
        }

        Text {
            Layout.fillWidth: true
            text: appBannerRoot.message
            textFormat: Text.PlainText
            color: Theme.textPrimary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontCaption
            wrapMode: Text.WordWrap
            Layout.alignment: Qt.AlignVCenter
        }

        AppButton {
            visible: appBannerRoot.primaryActionLabel.length > 0
            text: appBannerRoot.primaryActionLabel
            variant: "secondary"
            implicitHeight: 32
            onClicked: appBannerRoot.primaryActionTriggered()
        }

        AppButton {
            visible: appBannerRoot.secondaryActionLabel.length > 0
            text: appBannerRoot.secondaryActionLabel
            variant: "ghost"
            implicitHeight: 32
            onClicked: appBannerRoot.secondaryActionTriggered()
        }

        AppIconButton {
            visible: appBannerRoot.dismissible
            iconName: "close"
            iconSize: 14
            buttonSize: 28
            iconColor: Theme.textSecondary
            tooltipText: qsTr("Dismiss")
            onClicked: appBannerRoot.dismissed()
        }
    }
}
