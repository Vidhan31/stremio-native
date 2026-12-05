pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Templates as T
import QtQuick.Layouts
import Stremio

T.ApplicationWindow {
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

        Text {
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

                Text {
                    text: BridgeClient.greeting
                    color: "#9d86ff"
                    font.pixelSize: 15
                    font.weight: Font.Medium
                    Layout.fillWidth: true
                }

                Text {
                    text: qsTr("Bridge Version: %1").arg(BridgeClient.bridgeVersion)
                    color: "#c8cbd6"
                    font.pixelSize: 13
                    Layout.fillWidth: true
                }

                Text {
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

            T.TextField {
                id: messageInput
                Layout.fillWidth: true
                implicitHeight: 40
                leftPadding: 12
                rightPadding: 12
                verticalAlignment: TextInput.AlignVCenter
                text: qsTr("hello from QML")
                color: "#f4f5f8"
                selectionColor: "#7b5bf5"
                selectedTextColor: "#ffffff"
                font.pixelSize: 14
                onAccepted: BridgeClient.ping(messageInput.text)

                background: Rectangle {
                    radius: 8
                    color: "#181a24"
                    border.color: messageInput.activeFocus ? "#7b5bf5" : "#2b2f42"
                    border.width: 1
                }

                Text {
                    anchors.fill: parent
                    anchors.leftMargin: 12
                    anchors.rightMargin: 12
                    text: qsTr("Type a message to send to Rust...")
                    color: "#71768c"
                    font.pixelSize: 14
                    verticalAlignment: Text.AlignVCenter
                    visible: messageInput.text.length === 0
                }
            }

            T.Button {
                id: pingButton
                implicitWidth: 112
                implicitHeight: 40
                onClicked: BridgeClient.ping(messageInput.text)

                background: Rectangle {
                    radius: 8
                    color: pingButton.down ? "#6444df" : (pingButton.hovered ? "#8c70ff" : "#7b5bf5")
                }

                contentItem: Text {
                    text: qsTr("Ping Rust")
                    color: "#ffffff"
                    font.pixelSize: 14
                    font.weight: Font.Medium
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            radius: 10
            color: "#141620"
            border.color: "#2b2f42"
            border.width: 1

            Text {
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
