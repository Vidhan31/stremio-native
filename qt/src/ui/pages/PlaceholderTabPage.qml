pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Stremio

Item {
    id: placeholderTabPageRoot

    required property string sectionTitle
    required property string iconName

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(placeholderTabPageRoot.width - 48, 420)
        spacing: Theme.spaceLg

        Rectangle {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: 68
            Layout.preferredHeight: 68
            radius: 34
            color: Theme.surface
            border.color: Theme.border
            border.width: Theme.borderWidth

            AppIcon {
                anchors.centerIn: parent
                iconName: placeholderTabPageRoot.iconName
                iconSize: 30
                tintColor: Theme.accentHover
            }
        }

        Text {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            text: placeholderTabPageRoot.sectionTitle
            color: Theme.textPrimary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontH1
            font.weight: Font.Bold
        }

        Text {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            text: qsTr(
                      "This section is scheduled for an upcoming Qt QML iteration. Board, Discover, Search, Details, and Authentication are live.")
            color: Theme.textSecondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontBody
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            spacing: Theme.spaceMd

            AppButton {
                variant: "primary"
                text: qsTr("Go to Board")
                onClicked: NavigationState.selectTab(NavigationState.BoardTab)
            }

            AppButton {
                variant: "secondary"
                text: qsTr("Discover")
                onClicked: NavigationState.selectTab(NavigationState.DiscoverTab)
            }

            AppButton {
                visible: NavigationState.activeTab === NavigationState.SettingsTab
                variant: "ghost"
                text: AuthController.authenticated ? qsTr("Sign out") : qsTr("Sign in")
                onClicked: AuthController.logout()
            }
        }
    }
}
