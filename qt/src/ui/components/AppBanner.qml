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

    visible: message.length > 0
    radius: Theme.radiusMd
    color: Theme.backgroundElevated
    border.color: toneColor
    border.width: 1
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
            iconName: "warning"
            iconSize: 18
            tintColor: appBannerRoot.toneColor
            Layout.alignment: Qt.AlignVCenter
        }

        Text {
            Layout.fillWidth: true
            text: appBannerRoot.message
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
