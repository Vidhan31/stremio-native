pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Item {
    id: discoverPageRoot

    readonly property bool showPreviewPane: DiscoverController.itemsModel.count > 0
                                            && NavigationState.discoverPreviewId.length > 0 && (
                                                DetailsController.hasContent || DetailsController.loading)
    property string lastSyncedSearch: ""

    Timer {
        id: discoverSearchDebounce

        interval: 350
        repeat: false
        onTriggered: {
            discoverPageRoot.lastSyncedSearch = discoverSearchField.text;
            DiscoverController.setSearch(discoverSearchField.text);
        }
    }

    Connections {
        target: DiscoverController

        function onDiscoverChanged(): void {
            if (DiscoverController.activeSearch !== discoverPageRoot.lastSyncedSearch) {
                discoverPageRoot.lastSyncedSearch = DiscoverController.activeSearch;
                discoverSearchField.text = DiscoverController.activeSearch;
            }
        }

        function onResetScrollRequested(): void {
            discoverGrid.positionViewAtBeginning();
        }
    }

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.spaceXl
        anchors.rightMargin: Theme.spaceXl
        anchors.topMargin: Theme.spaceSm
        anchors.bottomMargin: Theme.spaceLg
        spacing: Theme.spaceXl

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Theme.spaceLg

            // Filter controls row matching Movie / Popular / Genre pill selectors
            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                AppComboBox {
                    visible: DiscoverController.types.length > 0
                    model: DiscoverController.types
                    currentIndex: Math.max(0, DiscoverController.types.indexOf(DiscoverController.activeType))
                    Accessible.name: qsTr("Type")
                    onActivated: idx => {
                        if (idx >= 0 && idx < DiscoverController.types.length) {
                            DiscoverController.setType(DiscoverController.types[idx]);
                        }
                    }
                }

                AppComboBox {
                    visible: DiscoverController.catalogs.length > 0
                    model: DiscoverController.catalogs
                    currentIndex: DiscoverController.activeCatalogIndex >= 0 ? DiscoverController.activeCatalogIndex :
                                                                               Math.max(0,
                                                                                        DiscoverController.catalogs.indexOf(
                                                                                            DiscoverController.activeCatalog))
                    Accessible.name: qsTr("Catalog")
                    onActivated: idx => {
                        if (idx >= 0 && idx < DiscoverController.catalogs.length) {
                            DiscoverController.setCatalogAt(idx);
                        }
                    }
                }

                AppComboBox {
                    visible: DiscoverController.genres.length > 0
                    model: DiscoverController.genres
                    currentIndex: Math.max(0, DiscoverController.genres.indexOf(DiscoverController.activeGenre))
                    Accessible.name: qsTr("Genre")
                    onActivated: idx => {
                        if (idx >= 0 && idx < DiscoverController.genres.length) {
                            DiscoverController.setGenre(DiscoverController.genres[idx]);
                        }
                    }
                }

                Item {
                    Layout.fillWidth: true
                }

                AppButton {
                    visible: !DiscoverController.selectedAddonInstalled && DiscoverController.selectedAddonName.length
                             > 0
                    variant: "primary"
                    iconName: "addons"
                    text: qsTr("Install %1").arg(DiscoverController.selectedAddonName)
                    onClicked: DiscoverController.installSelectedAddon()
                }
            }

            // In-catalog search for searchable discover catalogs
            RowLayout {
                visible: DiscoverController.supportsSearch
                Layout.fillWidth: true
                spacing: Theme.spaceSm

                AppTextField {
                    id: discoverSearchField

                    Layout.fillWidth: true
                    Layout.maximumWidth: 380
                    leadingIcon: "search"
                    clearable: true
                    searchEdit: true
                    placeholderText: DiscoverController.activeCatalog.length > 0 ? qsTr("Search in %1...").arg(
                                                                                       DiscoverController.activeCatalog) :
                                                                                   qsTr("Search catalog...")
                    onTextEditedByUser: val => {
                        if (val.length === 0) {
                            discoverSearchDebounce.stop();
                            discoverPageRoot.lastSyncedSearch = "";
                            DiscoverController.setSearch("");
                        } else {
                            discoverSearchDebounce.restart();
                        }
                    }
                    onSubmitted: {
                        discoverSearchDebounce.stop();
                        discoverPageRoot.lastSyncedSearch = discoverSearchField.text;
                        DiscoverController.setSearch(discoverSearchField.text);
                    }
                    onCleared: {
                        discoverSearchDebounce.stop();
                        discoverPageRoot.lastSyncedSearch = "";
                        DiscoverController.setSearch("");
                    }
                }
            }

            // Optional dynamic catalog extra filters
            Flickable {
                visible: DiscoverController.extraOptionsModel.count > 0
                Layout.fillWidth: true
                Layout.preferredHeight: 34
                contentWidth: extraRow.implicitWidth
                contentHeight: 34
                clip: true

                Row {
                    id: extraRow

                    spacing: Theme.spaceSm

                    Repeater {
                        model: DiscoverController.extraOptionsModel

                        delegate: AppChip {
                            required property string extraName
                            required property string extraLabel
                            required property string optionValue
                            required property string label
                            required property bool optionSelected

                            text: label === "All" && extraLabel.length > 0 ? (extraLabel + ": " + label) : label
                            selected: optionSelected
                            onClicked: DiscoverController.setExtra(extraName, optionValue)
                        }
                    }
                }
            }

            Item {
                id: gridHost

                Layout.fillWidth: true
                Layout.fillHeight: true

                GridView {
                    id: discoverGrid

                    readonly property bool isLandscape: DiscoverController.posterShape === "landscape"
                    readonly property bool isSquare: DiscoverController.posterShape === "square"
                    readonly property int cardTargetWidth: isLandscape ? Theme.cardLandscapeWidth : Theme.cardWidth
                    readonly property int cardTargetHeight: isLandscape ? Theme.cardLandscapeHeight : (isSquare ? Theme.cardSquareHeight :
                                                                                                                  Theme.cardPosterHeight)
                    readonly property int cols: Math.max(1, Math.floor((width + Theme.spaceMd) / (cardTargetWidth
                                                                                                  + Theme.spaceMd)))

                    function checkPagination(): void {
                        if (DiscoverController.hasNextPage && !DiscoverController.loadingNextPage && contentHeight > 0
                                && (contentHeight <= height || contentY + height >= contentHeight - 360)) {
                            DiscoverController.loadNextPage();
                        }
                    }

                    anchors.fill: parent
                    visible: !DiscoverController.loading && DiscoverController.errorMessage.length === 0
                             && DiscoverController.itemsModel.count > 0
                    clip: true
                    cacheBuffer: 600
                    boundsBehavior: Flickable.StopAtBounds
                    cellWidth: Math.floor(width / cols)
                    cellHeight: cardTargetHeight + 56
                    highlightFollowsCurrentItem: true
                    model: DiscoverController.itemsModel

                    T.ScrollBar.vertical: AppScrollBar {}

                    onContentYChanged: checkPagination()
                    onContentHeightChanged: checkPagination()

                    footer: Item {
                        id: loadingMoreFooter

                        width: discoverGrid.width
                        height: DiscoverController.loadingNextPage ? 56 : 0
                        visible: DiscoverController.loadingNextPage

                        RowLayout {
                            anchors.centerIn: parent
                            spacing: Theme.spaceSm

                            T.BusyIndicator {
                                running: loadingMoreFooter.visible && !Theme.reducedMotion
                                implicitWidth: 20
                                implicitHeight: 20
                            }

                            Text {
                                text: qsTr("Loading more...")
                                color: Theme.textSecondary
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontCaption
                            }
                        }
                    }

                    delegate: Item {
                        id: discoverCell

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

                        width: discoverGrid.cellWidth
                        height: discoverGrid.cellHeight

                        MediaCard {
                            anchors.horizontalCenter: parent.horizontalCenter
                            index: discoverCell.index
                            mediaId: discoverCell.mediaId
                            mediaType: discoverCell.mediaType
                            videoId: discoverCell.videoId
                            title: discoverCell.title
                            posterSource: discoverCell.posterSource
                            description: discoverCell.description
                            showCheckmark: discoverCell.showCheckmark
                            showProgress: discoverCell.showProgress
                            progressValue: discoverCell.progressValue
                            newVideos: discoverCell.newVideos
                            canPlay: discoverCell.canPlay
                            landscape: discoverGrid.isLandscape
                            square: discoverGrid.isSquare
                            selected: NavigationState.discoverPreviewId === discoverCell.mediaId
                            Accessible.selected: NavigationState.discoverPreviewId === discoverCell.mediaId
                            onActiveFocusChanged: {
                                if (activeFocus) {
                                    discoverGrid.currentIndex = discoverCell.index;
                                    discoverGrid.positionViewAtIndex(discoverCell.index, GridView.Contain);
                                }
                            }
                            onClicked: DiscoverController.selectItem(discoverCell.mediaId, discoverCell.mediaType,
                                                                     discoverCell.videoId)
                            onActivated: DiscoverController.activateItem(discoverCell.mediaId, discoverCell.mediaType,
                                                                         discoverCell.videoId)
                            onPlayRequested: DiscoverController.activateItem(discoverCell.mediaId,
                                                                             discoverCell.mediaType,
                                                                             discoverCell.videoId)
                        }
                    }
                }

                // Loading state
                ColumnLayout {
                    id: catalogLoadingState

                    anchors.centerIn: parent
                    visible: DiscoverController.loading && DiscoverController.itemsModel.count === 0
                    spacing: Theme.spaceMd

                    T.BusyIndicator {
                        Layout.alignment: Qt.AlignHCenter
                        running: catalogLoadingState.visible && !Theme.reducedMotion
                        implicitWidth: 36
                        implicitHeight: 36
                    }

                    Text {
                        Layout.alignment: Qt.AlignHCenter
                        text: qsTr("Loading catalog...")
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
                    }
                }

                // Error state
                ColumnLayout {
                    anchors.centerIn: parent
                    width: Math.min(parent.width - Theme.space2xl * 2, 420)
                    visible: !DiscoverController.loading && DiscoverController.errorMessage.length > 0
                    spacing: Theme.spaceMd

                    AppIcon {
                        Layout.alignment: Qt.AlignHCenter
                        iconName: "discover-outline"
                        iconSize: 40
                        tintColor: Theme.danger
                    }

                    Text {
                        Layout.fillWidth: true
                        horizontalAlignment: Text.AlignHCenter
                        text: DiscoverController.errorMessage
                        textFormat: Text.PlainText
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
                        wrapMode: Text.WordWrap
                    }

                    AppButton {
                        Layout.alignment: Qt.AlignHCenter
                        visible: !DiscoverController.selectedAddonInstalled
                                 && DiscoverController.selectedAddonName.length > 0
                        variant: "primary"
                        iconName: "addons"
                        text: qsTr("Install %1").arg(DiscoverController.selectedAddonName)
                        onClicked: DiscoverController.installSelectedAddon()
                    }
                }

                // Empty state
                ColumnLayout {
                    anchors.centerIn: parent
                    visible: !DiscoverController.loading && DiscoverController.errorMessage.length === 0
                             && DiscoverController.itemsModel.count === 0
                    spacing: Theme.spaceMd

                    AppIcon {
                        Layout.alignment: Qt.AlignHCenter
                        iconName: "discover-outline"
                        iconSize: 40
                        tintColor: Theme.textMuted
                    }

                    Text {
                        Layout.alignment: Qt.AlignHCenter
                        text: DiscoverController.activeSearch.length > 0 ? qsTr("No results for \"%1\"").arg(
                                                                               DiscoverController.activeSearch) : qsTr(
                                                                               "No catalog items available")
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
                    }
                }
            }
        }

        MetaPreviewPane {
            visible: discoverPageRoot.showPreviewPane
            Layout.fillHeight: true
            Layout.preferredWidth: Theme.previewDrawerWidth
        }
    }
}
