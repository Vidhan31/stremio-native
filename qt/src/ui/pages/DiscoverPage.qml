pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Item {
    id: discoverPageRoot

    readonly property bool showPreviewPane: DetailsController.hasContent && (DetailsController.isPreview
                                                                             || NavigationState.discoverPreviewId.length
                                                                             > 0)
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
                    currentIndex: Math.max(0, DiscoverController.catalogs.indexOf(DiscoverController.activeCatalog))
                    Accessible.name: qsTr("Catalog")
                    onActivated: idx => {
                        if (idx >= 0 && idx < DiscoverController.catalogs.length) {
                            DiscoverController.setCatalog(DiscoverController.catalogs[idx]);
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
                            required property string optionValue
                            required property string label
                            required property bool optionSelected

                            text: label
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

                    readonly property int cols: Math.max(1, Math.floor((width + Theme.spaceMd) / (Theme.cardWidth
                                                                                                  + Theme.spaceMd)))

                    anchors.fill: parent
                    clip: true
                    cacheBuffer: 600
                    boundsBehavior: Flickable.StopAtBounds
                    cellWidth: Math.floor(width / cols)
                    cellHeight: Theme.cardPosterHeight + 56
                    model: DiscoverController.itemsModel

                    T.ScrollBar.vertical: AppScrollBar {}

                    onContentYChanged: {
                        if (DiscoverController.hasNextPage && contentHeight > 0 && contentY + height >= contentHeight
                                - 360) {
                            DiscoverController.loadNextPage();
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
                            selected: NavigationState.discoverPreviewId === discoverCell.mediaId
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

                ColumnLayout {
                    anchors.centerIn: parent
                    visible: DiscoverController.itemsModel.count === 0
                    spacing: Theme.spaceMd

                    AppIcon {
                        Layout.alignment: Qt.AlignHCenter
                        iconName: "discover-outline"
                        iconSize: 40
                        tintColor: Theme.textMuted
                    }

                    Text {
                        text: qsTr("No catalog items available")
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
