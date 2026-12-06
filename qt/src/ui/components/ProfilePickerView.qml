pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Rectangle {
    id: profilePickerViewRoot

    property string pendingProfileId: ""
    property string pendingProfileName: ""
    property bool awaitingPin: false

    visible: ProfilePickerController.open
    color: Theme.scrim
    z: 90

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.AllButtons
    }

    Keys.onEscapePressed: {
        if (profilePickerViewRoot.awaitingPin) {
            profilePickerViewRoot.awaitingPin = false;
            pinInput.clearInput();
            ProfilePickerController.clearError();
        }
    }

    Rectangle {
        anchors.centerIn: parent
        width: Math.min(profilePickerViewRoot.width - 48, 560)
        implicitHeight: dialogCol.implicitHeight + Theme.space2xl * 2
        radius: Theme.radiusLg
        color: Theme.modalBackground
        border.color: Theme.borderStrong
        border.width: 1

        ColumnLayout {
            id: dialogCol

            anchors.fill: parent
            anchors.margins: Theme.space2xl
            spacing: Theme.spaceXl

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceXs

                Text {
                    Layout.alignment: Qt.AlignHCenter
                    text: profilePickerViewRoot.awaitingPin ? qsTr("Enter PIN for %1").arg(
                                                                  profilePickerViewRoot.pendingProfileName) : qsTr(
                                                                  "Who is watching?")
                    color: Theme.textPrimary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontH1
                    font.weight: Font.Bold
                }

                Text {
                    Layout.alignment: Qt.AlignHCenter
                    text: profilePickerViewRoot.awaitingPin ? qsTr("Enter this profile's PIN to continue") : qsTr(
                                                                  "Choose a local profile to launch your session")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }
            }

            AppBanner {
                Layout.fillWidth: true
                message: ProfilePickerController.errorMessage
                severity: "error"
                onDismissed: ProfilePickerController.clearError()
            }

            GridView {
                id: profileGrid

                visible: !profilePickerViewRoot.awaitingPin
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(contentHeight, 280)
                cellWidth: 150
                cellHeight: 136
                clip: true
                model: ProfilePickerController.profiles

                delegate: T.Button {
                    id: profileTile

                    required property string profileId
                    required property string name
                    required property string avatarLetter
                    required property string role
                    required property bool hasPin

                    width: 140
                    height: 126
                    focusPolicy: Qt.StrongFocus
                    Accessible.role: Accessible.Button
                    Accessible.name: profileTile.name
                    onClicked: {
                        ProfilePickerController.clearError();
                        if (profileTile.hasPin) {
                            profilePickerViewRoot.pendingProfileId = profileTile.profileId;
                            profilePickerViewRoot.pendingProfileName = profileTile.name;
                            profilePickerViewRoot.awaitingPin = true;
                            pinInput.clearInput();
                            pinInput.forceInputFocus();
                        } else {
                            ProfilePickerController.selectProfile(profileTile.profileId, "");
                        }
                    }

                    background: Rectangle {
                        radius: Theme.radiusMd
                        color: profileTile.hovered ? Theme.surfaceHover : Theme.surface
                        border.color: profileTile.activeFocus ? Theme.focusRing : (profileTile.profileId
                                                                                   === ProfilePickerController.selectedProfileId
                                                                                   ? Theme.accent : Theme.border)
                        border.width: profileTile.activeFocus ? 2 : 1
                    }

                    contentItem: ColumnLayout {
                        spacing: Theme.spaceSm

                        AppAvatar {
                            Layout.alignment: Qt.AlignHCenter
                            avatarLetter: profileTile.avatarLetter
                            avatarSize: 52
                        }

                        Text {
                            Layout.fillWidth: true
                            text: profileTile.name
                            color: Theme.textPrimary
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontBody
                            font.weight: Font.DemiBold
                            horizontalAlignment: Text.AlignHCenter
                            elide: Text.ElideRight
                        }

                        Text {
                            Layout.alignment: Qt.AlignHCenter
                            text: profileTile.hasPin ? (profileTile.role + " • PIN") : profileTile.role
                            color: Theme.textMuted
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontMicro
                        }
                    }
                }
            }

            ColumnLayout {
                visible: profilePickerViewRoot.awaitingPin
                Layout.fillWidth: true
                spacing: Theme.spaceLg

                AppTextField {
                    id: pinInput

                    Layout.fillWidth: true
                    label: qsTr("Profile PIN")
                    placeholderText: qsTr("Enter PIN")
                    isPassword: true
                    hasError: ProfilePickerController.errorMessage.length > 0
                    onSubmitted: ProfilePickerController.selectProfile(profilePickerViewRoot.pendingProfileId,
                                                                       pinInput.text)
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceMd

                    AppButton {
                        Layout.fillWidth: true
                        variant: "secondary"
                        text: qsTr("Back")
                        onClicked: {
                            profilePickerViewRoot.awaitingPin = false;
                            pinInput.clearInput();
                            ProfilePickerController.clearError();
                        }
                    }

                    AppButton {
                        Layout.fillWidth: true
                        variant: "primary"
                        text: qsTr("Unlock Profile")
                        onClicked: ProfilePickerController.selectProfile(profilePickerViewRoot.pendingProfileId,
                                                                         pinInput.text)
                    }
                }
            }
        }
    }
}
