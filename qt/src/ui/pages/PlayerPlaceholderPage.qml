pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Stremio

// Plain opaque #000000 backdrop with zero rounded corners, blur, or scrolling wrappers
// so Under-QML libmpv playback attaches directly behind transparent controls later.
Rectangle {
    id: playerPlaceholderPageRoot

    color: Theme.playerBackdrop
    focus: true

    Keys.onEscapePressed: NavigationState.back()
    onVisibleChanged: {
        if (visible) {
            forceActiveFocus();
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // Transparent floating top controls bar
        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: Theme.topBarHeight

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: Theme.spaceXl
                anchors.rightMargin: Theme.spaceXl
                spacing: Theme.spaceMd

                AppIconButton {
                    iconName: "chevron-back"
                    iconSize: 18
                    buttonSize: 38
                    fillColor: Theme.scrim
                    tooltipText: qsTr("Close Player")
                    onClicked: NavigationState.back()
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 2

                    Text {
                        Layout.fillWidth: true
                        text: DetailsController.playerOpeningTitle.length > 0 ? DetailsController.playerOpeningTitle :
                                                                                DetailsController.title
                        color: Theme.textPrimary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                    }

                    Text {
                        visible: DetailsController.playerOpeningStream.length > 0
                        Layout.fillWidth: true
                        text: DetailsController.playerOpeningStream
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontCaption
                        elide: Text.ElideRight
                    }
                }
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            ColumnLayout {
                anchors.centerIn: parent
                width: Math.min(parent.width - 48, 460)
                spacing: Theme.spaceMd

                AppIcon {
                    Layout.alignment: Qt.AlignHCenter
                    iconName: "play"
                    iconSize: 40
                    tintColor: Theme.textMuted
                }

                Text {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    text: qsTr("Video player integration pending")
                    color: Theme.textPrimary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontH2
                    font.weight: Font.DemiBold
                }

                Text {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    text: qsTr(
                              "libmpv video rendering is deferred from this first iteration. Press Back or Escape to return.")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                    wrapMode: Text.WordWrap
                }

                AppButton {
                    Layout.alignment: Qt.AlignHCenter
                    variant: "secondary"
                    text: qsTr("Back")
                    onClicked: NavigationState.back()
                }
            }
        }
    }
}
