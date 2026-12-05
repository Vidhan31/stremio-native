pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import Stremio

Controls.ApplicationWindow {
    id: root

    width: 680
    height: 440
    minimumWidth: 520
    minimumHeight: 360
    visible: true
    title: qsTr("Stremio (Qt QML + CXX Smoke Test)")
    color: "#0f1016"

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 28
        spacing: 18

        Controls.Label {
            text: qsTr("Stremio Native — Qt 6.12 + Rust CXX")
            color: "#f4f5f8"
            font.pixelSize: 22
            font.weight: Font.DemiBold
            Layout.fillWidth: true
        }

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: infoColumn.implicitHeight + 28
            radius: 10
            color: "#181a24"
            border.color: "#2b2f42"
            border.width: 1

            ColumnLayout {
                id: infoColumn
                anchors.fill: parent
                anchors.margins: 14
                spacing: 8

                Controls.Label {
                    text: BridgeClient.greeting
                    color: "#9d86ff"
                    font.pixelSize: 15
                    font.weight: Font.Medium
                    Layout.fillWidth: true
                }

                Controls.Label {
                    text: qsTr("Bridge Version: %1").arg(BridgeClient.bridgeVersion)
                    color: "#c8cbd6"
                    font.pixelSize: 13
                    Layout.fillWidth: true
                }

                Controls.Label {
                    text: qsTr("Rust Target: %1").arg(BridgeClient.rustTarget)
                    color: "#c8cbd6"
                    font.pixelSize: 13
                    Layout.fillWidth: true
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            Controls.TextField {
                id: messageInput
                Layout.fillWidth: true
                placeholderText: qsTr("Type a message to send to Rust...")
                text: qsTr("hello from QML")
                color: "#f4f5f8"
                onAccepted: BridgeClient.ping(messageInput.text)
            }

            Controls.Button {
                text: qsTr("Ping Rust")
                onClicked: BridgeClient.ping(messageInput.text)
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            radius: 10
            color: "#141620"
            border.color: "#2b2f42"
            border.width: 1

            Controls.Label {
                anchors.fill: parent
                anchors.margins: 14
                text: BridgeClient.lastPong
                color: "#8ce99a"
                font.pixelSize: 14
                wrapMode: Text.Wrap
                verticalAlignment: Text.AlignVCenter
            }
        }
    }
}
