pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Item {
    id: boardPageRoot

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.spaceXl
        anchors.rightMargin: Theme.spaceXl
        anchors.topMargin: Theme.spaceSm
        anchors.bottomMargin: Theme.spaceLg
        spacing: Theme.spaceLg

        AppBanner {
            Layout.fillWidth: true
            visible: BoardController.showServerWarning
            severity: "warning"
            message: qsTr("Streaming Server is not running. Install or start Stremio Service to play torrents.")
            primaryActionLabel: qsTr("Download")
            secondaryActionLabel: qsTr("Settings")
            onPrimaryActionTriggered: BoardController.dismissServerWarning()
            onSecondaryActionTriggered: {
                NavigationState.selectTab(NavigationState.SettingsTab);
                BoardController.dismissServerWarningOnOpenSettings();
            }
            onDismissed: BoardController.dismissServerWarningOnReload()
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            ListView {
                id: boardList

                anchors.fill: parent
                spacing: Theme.space2xl
                clip: true
                cacheBuffer: 600
                boundsBehavior: Flickable.StopAtBounds
                model: BoardController.sectionsModel

                T.ScrollBar.vertical: AppScrollBar {}

                header: Item {
                    width: boardList.width
                    height: BoardController.hasContinueWatching ? cwShelf.implicitHeight + Theme.space2xl : 0
                    visible: BoardController.hasContinueWatching

                    CatalogShelf {
                        id: cwShelf

                        index: -1
                        anchors.left: parent.left
                        anchors.right: parent.right
                        sectionTitle: qsTr("Continue Watching")
                        catalogIndex: -1
                        loading: false
                        errorMessage: ""
                        posterShape: "poster"
                        isContinueWatching: true
                        cardsModel: BoardController.continueWatchingModel
                        showSeeAll: true
                        onSeeAllTriggered: BoardController.seeAllContinueWatching()
                        onItemFocused: boardList.positionViewAtBeginning()
                        onItemSelected: (mediaId, mediaType, videoId) => BoardController.selectItem(mediaId, mediaType,
                                                                                                    videoId)
                        onItemPlayed: mediaId => BoardController.playItem(mediaId)
                        onItemDismissed: mediaId => BoardController.removeContinueWatching(mediaId)
                    }
                }

                delegate: CatalogShelf {
                    id: boardShelf

                    width: boardList.width
                    showSeeAll: true
                    onItemFocused: boardList.positionViewAtIndex(boardShelf.index, ListView.Contain)
                    onVisibleTriggered: idx => BoardController.catalogVisible(idx)
                    onSeeAllTriggered: BoardController.seeAllCatalog(boardShelf.catalogIndex)
                    onItemSelected: (mediaId, mediaType, videoId) => BoardController.selectItem(mediaId, mediaType,
                                                                                                videoId)
                    onItemPlayed: mediaId => BoardController.playItem(mediaId)
                }
            }

            ColumnLayout {
                anchors.centerIn: parent
                visible: !BoardController.hasContinueWatching && !BoardController.hasSections
                spacing: Theme.spaceMd

                AppIcon {
                    Layout.alignment: Qt.AlignHCenter
                    iconName: "home-outline"
                    iconSize: 40
                    tintColor: Theme.textMuted
                }

                Text {
                    Layout.alignment: Qt.AlignHCenter
                    text: BoardController.firstSyncComplete ? qsTr("No catalogs found") : qsTr(
                                                                  "Loading your catalogs...")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }
            }
        }
    }
}
