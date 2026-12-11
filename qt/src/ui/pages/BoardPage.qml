pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Item {
    id: boardPageRoot

    readonly property bool allBoardHidden: !BoardController.hasContinueWatching && !BoardController.hasSections
                                           && ContentSettingsController.boardCount > 0
                                           && ContentSettingsController.boardVisibleCount === 0

    // Re-request pages for shelves currently in the viewport whose cards
    // have not loaded yet (e.g. after unhiding or reordering catalogs in
    // the customization dialog), instead of waiting for scroll movement.
    function requestVisibleCatalogs(): void {
        if (!BoardController.hasSections || boardList.height <= 0) {
            return;
        }
        const firstRow = boardList.indexAt(10, boardList.contentY + 10);
        if (firstRow < 0) {
            return;
        }
        const lastRow = Math.min(boardList.indexAt(10, boardList.contentY + boardList.height - 10),
                                 BoardController.sectionsModel.count - 1);
        for (let row = firstRow; row <= lastRow; ++row) {
            const catalogIndex = BoardController.sectionsModel.data(BoardController.sectionsModel.index(row, 0),
                                                                    BoardSectionModel.CatalogIndexRole);
            if (catalogIndex >= 0) {
                BoardController.catalogVisible(catalogIndex);
            }
        }
    }

    Connections {
        target: BoardController.sectionsModel

        function onCountChanged(): void {
            boardPageRoot.requestVisibleCatalogs();
        }

        function onDataChanged(): void {
            boardPageRoot.requestVisibleCatalogs();
        }
    }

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

        RowLayout {
            visible: ContentSettingsController.canCustomize
            Layout.fillWidth: true

            Item {
                Layout.fillWidth: true
            }

            AppButton {
                variant: "ghost"
                iconName: "sort-up-down"
                text: qsTr("Customize")
                implicitHeight: 36
                onClicked: ContentSettingsController.openForGroup("Board")
            }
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
                    text: boardPageRoot.allBoardHidden ? qsTr("All Board catalogs are hidden") : (
                                                             BoardController.firstSyncComplete ? qsTr(
                                                                                                     "No catalogs found") :
                                                                                                 qsTr("Loading your catalogs..."))
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }

                Text {
                    visible: boardPageRoot.allBoardHidden
                    Layout.alignment: Qt.AlignHCenter
                    text: qsTr("Show or reorder catalogs to bring them back to your home screen.")
                    color: Theme.textMuted
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontCaption
                }

                AppButton {
                    visible: boardPageRoot.allBoardHidden
                    Layout.alignment: Qt.AlignHCenter
                    variant: "primary"
                    iconName: "sort-up-down"
                    text: qsTr("Customize Catalogs")
                    onClicked: ContentSettingsController.openForGroup("Board")
                }
            }
        }
    }
}
