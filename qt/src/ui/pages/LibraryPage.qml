pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Item {
    id: libraryPageRoot

    property string lastSyncedSearch: ""

    Timer {
        id: librarySearchDebounce

        interval: 250
        repeat: false
        onTriggered: {
            libraryPageRoot.lastSyncedSearch = librarySearchField.text;
            LibraryController.setSearch(librarySearchField.text);
        }
    }

    Connections {
        target: LibraryController

        function onSearchQueryChanged(): void {
            if (LibraryController.searchQuery !== libraryPageRoot.lastSyncedSearch) {
                libraryPageRoot.lastSyncedSearch = LibraryController.searchQuery;
                librarySearchField.text = LibraryController.searchQuery;
            }
            libraryGrid.checkPagination();
        }

        function onLibraryChanged(): void {
            libraryGrid.checkPagination();
        }

        function onResetScrollRequested(): void {
            libraryGrid.positionViewAtBeginning();
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.spaceXl
        anchors.rightMargin: Theme.spaceXl
        anchors.topMargin: Theme.spaceSm
        anchors.bottomMargin: Theme.spaceLg
        spacing: Theme.spaceLg

        // Top filter / sort / search toolbar
        RowLayout {
            visible: LibraryController.authenticated || LibraryController.continueWatchingMode
                     || LibraryController.itemsModel.count > 0
            Layout.fillWidth: true
            spacing: Theme.spaceMd

            // Continue Watching mode header
            RowLayout {
                visible: LibraryController.continueWatchingMode
                spacing: Theme.spaceMd

                AppButton {
                    variant: "secondary"
                    iconName: "chevron-back"
                    text: qsTr("All Library")
                    onClicked: LibraryController.exitContinueWatchingMode()
                }

                Text {
                    text: qsTr("Continue Watching")
                    color: Theme.textPrimary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontH2
                    font.weight: Font.Bold
                }
            }

            // Type dropdown (All / Movies / Series / Others)
            AppComboBox {
                visible: !LibraryController.continueWatchingMode
                model: LibraryController.types
                currentIndex: Math.max(0, LibraryController.types.indexOf(LibraryController.activeType))
                Accessible.name: qsTr("Library Type")
                onActivated: idx => {
                    if (idx >= 0 && idx < LibraryController.types.length) {
                        LibraryController.setType(LibraryController.types[idx]);
                    }
                }
            }

            // 6 Sort pills (Last Watched, A-Z, Z-A, Most Watched, Watched, Not Watched)
            Flickable {
                visible: !LibraryController.continueWatchingMode
                Layout.fillWidth: true
                Layout.preferredHeight: 34
                contentWidth: sortRow.implicitWidth
                contentHeight: 34
                clip: true

                Row {
                    id: sortRow

                    spacing: Theme.spaceSm

                    Repeater {
                        model: LibraryController.sortOptions

                        delegate: AppChip {
                            required property string modelData

                            text: modelData
                            selected: modelData === LibraryController.activeSort
                            onClicked: LibraryController.setSort(modelData)
                        }
                    }
                }
            }

            Item {
                visible: LibraryController.continueWatchingMode
                Layout.fillWidth: true
            }

            // In-library search
            AppTextField {
                id: librarySearchField

                Layout.preferredWidth: 260
                Layout.maximumWidth: 320
                leadingIcon: "search"
                clearable: true
                searchEdit: true
                placeholderText: LibraryController.continueWatchingMode ? qsTr("Search continue watching...") : qsTr(
                                                                              "Search library...")
                onTextEditedByUser: val => {
                    if (val.length === 0) {
                        librarySearchDebounce.stop();
                        libraryPageRoot.lastSyncedSearch = "";
                        LibraryController.setSearch("");
                    } else {
                        librarySearchDebounce.restart();
                    }
                }
                onSubmitted: {
                    librarySearchDebounce.stop();
                    libraryPageRoot.lastSyncedSearch = librarySearchField.text;
                    LibraryController.setSearch(librarySearchField.text);
                }
                onCleared: {
                    librarySearchDebounce.stop();
                    libraryPageRoot.lastSyncedSearch = "";
                    LibraryController.setSearch("");
                }
            }
        }

        // Grid + empty states
        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            GridView {
                id: libraryGrid

                readonly property int cols: Math.max(1, Math.floor((width + Theme.spaceMd) / (Theme.cardWidth
                                                                                              + Theme.spaceMd)))

                anchors.fill: parent
                clip: true
                cacheBuffer: 600
                boundsBehavior: Flickable.StopAtBounds
                cellWidth: Math.floor(width / cols)
                cellHeight: Theme.cardPosterHeight + 56
                highlightFollowsCurrentItem: true
                model: LibraryController.itemsModel
                visible: LibraryController.itemsModel.count > 0

                T.ScrollBar.vertical: AppScrollBar {}

                function checkPagination(): void {
                    if (!LibraryController.hasNextPage) {
                        return;
                    }
                    if (contentHeight <= height || contentY + height >= contentHeight - 360) {
                        LibraryController.loadNextPage();
                    }
                }

                onContentYChanged: checkPagination()
                onContentHeightChanged: checkPagination()
                onCountChanged: checkPagination()

                delegate: Item {
                    id: libraryCell

                    required property int index
                    required property string mediaId
                    required property string mediaType
                    required property string videoId
                    required property string title
                    required property string posterSource
                    required property string description
                    required property bool showCheckmark
                    required property bool showProgress
                    required property real progressValue
                    required property int newVideos
                    required property bool canPlay

                    width: libraryGrid.cellWidth
                    height: libraryGrid.cellHeight

                    MediaCard {
                        anchors.horizontalCenter: parent.horizontalCenter
                        index: libraryCell.index
                        mediaId: libraryCell.mediaId
                        mediaType: libraryCell.mediaType
                        videoId: libraryCell.videoId
                        title: libraryCell.title
                        posterSource: libraryCell.posterSource
                        description: libraryCell.description
                        showCheckmark: libraryCell.showCheckmark
                        showProgress: libraryCell.showProgress
                        progressValue: libraryCell.progressValue
                        newVideos: libraryCell.newVideos
                        canPlay: libraryCell.canPlay
                        dismissible: LibraryController.continueWatchingMode
                        libraryActionsEnabled: !LibraryController.continueWatchingMode
                        onActiveFocusChanged: {
                            if (activeFocus) {
                                libraryGrid.currentIndex = libraryCell.index;
                                libraryGrid.positionViewAtIndex(libraryCell.index, GridView.Contain);
                            }
                        }
                        onClicked: LibraryController.selectItem(libraryCell.mediaId, libraryCell.mediaType,
                                                                libraryCell.videoId)
                        onActivated: LibraryController.selectItem(libraryCell.mediaId, libraryCell.mediaType,
                                                                  libraryCell.videoId)
                        onPlayRequested: LibraryController.playItem(libraryCell.mediaId)
                        onDismissRequested: LibraryController.dismissItem(libraryCell.mediaId)
                        onToggleWatchedRequested: LibraryController.setWatched(libraryCell.mediaId,
                                                                               !libraryCell.showCheckmark)
                        onRemoveRequested: LibraryController.removeItem(libraryCell.mediaId)
                    }
                }
            }

            // Empty / signed-out state
            ColumnLayout {
                anchors.centerIn: parent
                width: Math.min(parent.width - 48, 420)
                visible: LibraryController.itemsModel.count === 0
                spacing: Theme.spaceMd

                AppIcon {
                    Layout.alignment: Qt.AlignHCenter
                    iconName: "library-outline"
                    iconSize: 44
                    tintColor: Theme.textMuted
                }

                Text {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    text: {
                        if (!LibraryController.authenticated) {
                            return qsTr("Sign in to sync your library");
                        }
                        if (LibraryController.searchQuery.length > 0) {
                            return qsTr("No matching items in your library");
                        }
                        if (LibraryController.continueWatchingMode) {
                            return qsTr("Nothing in Continue Watching");
                        }
                        return qsTr("Your library is empty");
                    }
                    color: Theme.textPrimary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontH2
                    font.weight: Font.Bold
                    wrapMode: Text.WordWrap
                }

                Text {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    text: {
                        if (!LibraryController.authenticated) {
                            return qsTr("Your movies, series, and watch progress will appear here once you sign in.");
                        }
                        if (LibraryController.searchQuery.length > 0) {
                            return qsTr("Try clearing or adjusting your search query.");
                        }
                        if (LibraryController.continueWatchingMode) {
                            return qsTr("Start watching something from your library or discover catalogs.");
                        }
                        return qsTr("Add movies and series from Discover or Search to build your library.");
                    }
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                    wrapMode: Text.WordWrap
                }

                RowLayout {
                    Layout.alignment: Qt.AlignHCenter
                    spacing: Theme.spaceMd

                    AppButton {
                        visible: !LibraryController.authenticated
                        variant: "primary"
                        text: qsTr("Sign in")
                        onClicked: AuthController.logout()
                    }

                    AppButton {
                        visible: LibraryController.authenticated && LibraryController.searchQuery.length > 0
                        variant: "secondary"
                        text: qsTr("Clear search")
                        onClicked: {
                            librarySearchDebounce.stop();
                            librarySearchField.text = "";
                            libraryPageRoot.lastSyncedSearch = "";
                            LibraryController.setSearch("");
                        }
                    }

                    AppButton {
                        visible: LibraryController.authenticated && LibraryController.continueWatchingMode
                                 && LibraryController.searchQuery.length === 0
                        variant: "secondary"
                        text: qsTr("All Library")
                        onClicked: LibraryController.exitContinueWatchingMode()
                    }

                    AppButton {
                        visible: LibraryController.authenticated && !LibraryController.continueWatchingMode
                                 && LibraryController.searchQuery.length === 0
                        variant: "primary"
                        text: qsTr("Discover")
                        onClicked: NavigationState.selectTab(NavigationState.DiscoverTab)
                    }
                }
            }
        }
    }
}
