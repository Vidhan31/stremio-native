pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Rectangle {
    id: topBarRoot

    property bool showSearchBar: true
    property bool isFullscreen: false

    signal fullscreenToggleRequested
    signal quitRequested

    Connections {
        target: ProfilePickerController

        function onStateChanged(): void {
            if (ProfilePickerController.locked) {
                accountMenu.close();
                suggestionPopup.close();
            }
        }
    }

    function focusSearch(): void {
        if (topBarRoot.showSearchBar) {
            searchField.forceActiveFocus();
        }
    }

    implicitHeight: Theme.topBarHeight
    color: "transparent"

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.spaceXl
        anchors.rightMargin: Theme.spaceXl
        spacing: Theme.spaceMd

        RowLayout {
            spacing: Theme.spaceXs
            visible: NavigationState.canGoBack || NavigationState.canGoForward

            AppIconButton {
                iconName: "chevron-back"
                iconSize: 18
                buttonSize: 36
                enabled: NavigationState.canGoBack
                tooltipText: qsTr("Back")
                accessibleName: qsTr("Back")
                onClicked: NavigationState.back()
            }

            AppIconButton {
                iconName: "chevron-forward"
                iconSize: 18
                buttonSize: 36
                visible: NavigationState.canGoForward
                enabled: NavigationState.canGoForward
                tooltipText: qsTr("Forward")
                accessibleName: qsTr("Forward")
                onClicked: NavigationState.forward()
            }
        }

        Item {
            Layout.fillWidth: true
        }

        Rectangle {
            id: searchPill

            visible: topBarRoot.showSearchBar
            Layout.preferredWidth: 380
            Layout.maximumWidth: 460
            Layout.fillWidth: true
            implicitHeight: Theme.controlHeight
            radius: Theme.radiusPill
            color: searchField.activeFocus ? Theme.surface : Theme.controlBackground
            border.color: searchField.activeFocus ? Theme.focusRing : Theme.borderSubtle
            border.width: searchField.activeFocus ? Theme.focusRingWidth : Theme.borderWidth

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: Theme.spaceLg
                anchors.rightMargin: Theme.spaceMd
                spacing: Theme.spaceSm

                T.TextField {
                    id: searchField

                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    text: SearchController.query
                    color: Theme.textPrimary
                    placeholderText: qsTr("Search or paste link")
                    placeholderTextColor: Theme.textMuted
                    selectionColor: Theme.accentSoft
                    selectedTextColor: Theme.textPrimary
                    verticalAlignment: TextInput.AlignVCenter
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                    Accessible.name: qsTr("Search or paste link")
                    Accessible.searchEdit: true
                    Accessible.expandable: true
                    Accessible.expanded: suggestionPopup.visible
                    onTextEdited: SearchController.editQuery(searchField.text)
                    onAccepted: {
                        suggestionPopup.close();
                        SearchController.submitSearch(searchField.text);
                    }
                    Keys.onEscapePressed: {
                        suggestionPopup.close();
                        searchField.focus = false;
                    }
                }

                AppIconButton {
                    visible: searchField.text.length > 0
                    iconName: "close"
                    iconSize: 13
                    buttonSize: 26
                    iconColor: Theme.textMuted
                    tooltipText: qsTr("Clear search")
                    onClicked: {
                        searchField.clear();
                        SearchController.editQuery("");
                        SearchController.clearSuggestions();
                    }
                }

                AppIconButton {
                    iconName: "search"
                    iconSize: 16
                    buttonSize: 30
                    iconColor: Theme.textSecondary
                    tooltipText: qsTr("Submit search")
                    onClicked: {
                        suggestionPopup.close();
                        SearchController.submitSearch(searchField.text);
                    }
                }
            }

            T.Popup {
                id: suggestionPopup

                parent: searchPill
                x: 0
                y: searchPill.height + 6
                width: searchPill.width
                height: Math.min(260, SearchController.suggestionsModel.count * 58 + 16)
                padding: 8
                visible: topBarRoot.showSearchBar && searchField.activeFocus && SearchController.hasSuggestions
                closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutsideParent

                background: Rectangle {
                    radius: Theme.radiusMd
                    color: Theme.modalBackground
                    border.color: Theme.borderStrong
                    border.width: Theme.borderWidth
                }

                contentItem: ListView {
                    id: suggestionList

                    clip: true
                    spacing: 4
                    model: SearchController.suggestionsModel
                    boundsBehavior: Flickable.StopAtBounds

                    delegate: T.ItemDelegate {
                        id: suggestionItem

                        required property string mediaId
                        required property string mediaType
                        required property string title
                        required property string releaseInfo
                        required property string posterSource

                        width: ListView.view.width
                        implicitHeight: 54
                        hoverEnabled: true
                        onClicked: {
                            suggestionPopup.close();
                            SearchController.openItem(mediaId, mediaType, "");
                        }

                        background: Rectangle {
                            radius: Theme.radiusSm
                            color: suggestionItem.hovered || suggestionItem.visualFocus ? Theme.surfaceHover :
                                                                                          "transparent"
                        }

                        contentItem: RowLayout {
                            spacing: Theme.spaceMd

                            Rectangle {
                                Layout.preferredWidth: 32
                                Layout.preferredHeight: 44
                                radius: 4
                                color: Theme.surface

                                Image {
                                    anchors.fill: parent
                                    source: suggestionItem.posterSource
                                    fillMode: Image.PreserveAspectCrop
                                    asynchronous: true
                                    cache: true
                                    mipmap: false
                                    sourceSize.width: ThemeHelper.cappedLogicalSize(32, Screen.devicePixelRatio, 128)
                                    sourceSize.height: ThemeHelper.cappedLogicalSize(44, Screen.devicePixelRatio, 128)
                                    visible: status === Image.Ready
                                }
                            }

                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 2

                                Text {
                                    Layout.fillWidth: true
                                    text: suggestionItem.title
                                    textFormat: Text.PlainText
                                    color: Theme.textPrimary
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontBody
                                    font.weight: Font.Medium
                                    elide: Text.ElideRight
                                }

                                Text {
                                    Layout.fillWidth: true
                                    visible: suggestionItem.releaseInfo.length > 0 || suggestionItem.mediaType.length
                                             > 0
                                    text: suggestionItem.releaseInfo.length > 0 ? (suggestionItem.mediaType + " • "
                                                                                   + suggestionItem.releaseInfo) :
                                                                                  suggestionItem.mediaType
                                    textFormat: Text.PlainText
                                    color: Theme.textMuted
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontCaption
                                    elide: Text.ElideRight
                                }
                            }
                        }
                    }
                }
            }
        }

        Item {
            Layout.fillWidth: true
        }

        RowLayout {
            spacing: Theme.spaceSm

            AppIconButton {
                iconName: "link"
                iconSize: 17
                buttonSize: 36
                iconColor: Theme.textSecondary
                tooltipText: qsTr("Play stream URL or magnet from clipboard")
                accessibleName: qsTr("Play from clipboard")
                onClicked: BridgeClient.playClipboardUrl()
            }

            AppIconButton {
                iconName: topBarRoot.isFullscreen ? "minimize" : "maximize"
                iconSize: 17
                buttonSize: 36
                iconColor: Theme.textSecondary
                tooltipText: topBarRoot.isFullscreen ? qsTr("Exit Fullscreen") : qsTr("Fullscreen")
                accessibleName: topBarRoot.isFullscreen ? qsTr("Exit Fullscreen") : qsTr("Fullscreen")
                onClicked: topBarRoot.fullscreenToggleRequested()
            }

            T.Button {
                id: accountButton

                implicitWidth: implicitContentWidth + leftPadding + rightPadding
                implicitHeight: 40
                padding: 4
                focusPolicy: Qt.StrongFocus
                Accessible.role: Accessible.Button
                Accessible.name: AuthController.authenticated ? AuthController.email : qsTr("Account Menu")
                Accessible.expandable: true
                Accessible.expanded: accountMenu.opened
                onClicked: accountMenu.opened ? accountMenu.close() : accountMenu.open()

                background: Rectangle {
                    radius: Theme.radiusPill
                    color: accountButton.hovered ? Theme.overlayHover : "transparent"
                    border.color: accountButton.visualFocus ? Theme.focusRingColor : "transparent"
                    border.width: accountButton.visualFocus ? Theme.focusRingWidth : 0
                }

                contentItem: RowLayout {
                    id: accountRow

                    spacing: Theme.spaceXs

                    AppAvatar {
                        avatarSource: ProfilePickerController.activeProfileGravatar.length > 0
                                      ? ProfilePickerController.activeProfileGravatar : AuthController.avatarSource
                        avatarLetter: AuthController.avatarLetter
                        guest: AuthController.guest
                        avatarSize: 32
                    }

                    AppIcon {
                        iconName: "chevron-down"
                        iconSize: 12
                        tintColor: Theme.textSecondary
                    }
                }

                T.Popup {
                    id: accountMenu

                    parent: accountButton
                    x: accountButton.width - width
                    y: accountButton.height + 8
                    width: 240
                    padding: Theme.spaceSm
                    modal: true
                    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

                    background: Rectangle {
                        radius: Theme.radiusMd
                        color: Theme.modalBackground
                        border.color: Theme.borderStrong
                        border.width: Theme.borderWidth
                    }

                    contentItem: ColumnLayout {
                        spacing: Theme.spaceXs

                        ColumnLayout {
                            Layout.fillWidth: true
                            Layout.margins: Theme.spaceSm
                            spacing: 2

                            Text {
                                Layout.fillWidth: true
                                text: AuthController.authenticated ? AuthController.email : qsTr("Guest Session")
                                color: Theme.textPrimary
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontBody
                                font.weight: Font.DemiBold
                                elide: Text.ElideRight
                            }

                            Text {
                                text: {
                                    const accountText = AuthController.authenticated ? qsTr("Signed in") : qsTr(
                                                                                           "Limited guest browsing");
                                    if (ProfilePickerController.activeProfileName.length > 0) {
                                        return ProfilePickerController.activeProfileName + " • " + accountText;
                                    }
                                    return accountText;
                                }
                                color: Theme.textMuted
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontCaption
                                elide: Text.ElideRight
                                Layout.fillWidth: true
                            }
                        }

                        Rectangle {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 1
                            color: Theme.borderSubtle
                        }

                        AppButton {
                            visible: AuthController.authenticated
                            Layout.fillWidth: true
                            variant: "ghost"
                            iconName: "home-outline"
                            text: qsTr("Switch / Manage Profiles")
                            onClicked: {
                                accountMenu.close();
                                ProfilePickerController.openPicker();
                            }
                        }

                        AppButton {
                            visible: AuthController.authenticated && ProfilePickerController.canLockProfile
                            Layout.fillWidth: true
                            variant: "ghost"
                            iconName: "lock"
                            text: qsTr("Lock Profile")
                            onClicked: {
                                accountMenu.close();
                                ProfilePickerController.lockProfile();
                            }
                        }

                        AppButton {
                            Layout.fillWidth: true
                            variant: "ghost"
                            iconName: "sort-up-down"
                            text: qsTr("Sync Now")
                            onClicked: {
                                accountMenu.close();
                                BridgeClient.syncNow();
                            }
                        }

                        AppButton {
                            visible: AuthController.authenticated
                            Layout.fillWidth: true
                            variant: "ghost"
                            iconName: "download"
                            text: AuthController.dataExportLoading ? qsTr("Exporting Data…") : qsTr(
                                                                         "Export Account Data")
                            enabled: !AuthController.dataExportLoading
                            onClicked: {
                                accountMenu.close();
                                AuthController.exportAccountData();
                            }
                        }

                        AppButton {
                            Layout.fillWidth: true
                            variant: "ghost"
                            iconName: "settings-outline"
                            text: qsTr("Settings")
                            onClicked: {
                                accountMenu.close();
                                NavigationState.selectTab(NavigationState.SettingsTab);
                            }
                        }

                        AppButton {
                            Layout.fillWidth: true
                            variant: "ghost"
                            iconName: "exit"
                            text: AuthController.authenticated ? qsTr("Sign out") : qsTr("Sign in")
                            onClicked: {
                                accountMenu.close();
                                AuthController.logout();
                            }
                        }

                        AppButton {
                            Layout.fillWidth: true
                            variant: "ghost"
                            iconName: "close"
                            text: qsTr("Quit Stremio")
                            onClicked: {
                                accountMenu.close();
                                topBarRoot.quitRequested();
                            }
                        }
                    }
                }
            }
        }
    }
}
