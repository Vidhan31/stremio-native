pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

ColumnLayout {
    id: catalogShelfRoot

    required property string sectionTitle
    required property int catalogIndex
    required property bool loading
    required property string errorMessage
    required property string posterShape
    required property bool isContinueWatching
    required property MediaCardListModel cardsModel

    property bool showSeeAll: true
    property bool shelfCompleted: false
    // Row index injected by an enclosing ListView when this shelf is a
    // delegate; -1 for header/standalone shelves (set explicitly there).
    required property int index

    signal visibleTriggered(int index)
    signal itemFocused(int index)
    signal seeAllTriggered
    signal itemSelected(string mediaId, string mediaType, string videoId)
    signal itemPlayed(string mediaId)
    signal itemDismissed(string mediaId)

    readonly property bool isLandscape: posterShape === "landscape"
    readonly property bool isSquare: posterShape === "square"
    readonly property int rowHeight: (isLandscape ? Theme.cardLandscapeHeight : (isSquare ? Theme.cardSquareHeight :
                                                                                            Theme.cardPosterHeight))
                                     + 44

    function emitVisibleIfNeeded(): void {
        if (catalogShelfRoot.shelfCompleted && catalogShelfRoot.catalogIndex >= 0 && catalogShelfRoot.cardsModel
                !== null && catalogShelfRoot.cardsModel.count === 0) {
            catalogShelfRoot.visibleTriggered(catalogShelfRoot.catalogIndex);
        }
    }

    spacing: Theme.spaceMd
    Component.onCompleted: {
        catalogShelfRoot.shelfCompleted = true;
        catalogShelfRoot.emitVisibleIfNeeded();
    }
    onCatalogIndexChanged: catalogShelfRoot.emitVisibleIfNeeded()
    onLoadingChanged: {
        if (catalogShelfRoot.loading) {
            catalogShelfRoot.emitVisibleIfNeeded();
        }
    }
    onVisibleChanged: {
        if (catalogShelfRoot.visible) {
            catalogShelfRoot.emitVisibleIfNeeded();
        }
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.spaceMd

        Text {
            Layout.fillWidth: true
            text: catalogShelfRoot.sectionTitle
            textFormat: Text.PlainText
            color: Theme.textPrimary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontH2
            font.weight: Font.DemiBold
            elide: Text.ElideRight
        }

        T.Button {
            id: seeAllButton

            visible: catalogShelfRoot.showSeeAll && catalogShelfRoot.cardsModel !== null
                     && catalogShelfRoot.cardsModel.count > 0
            text: qsTr("See All")
            focusPolicy: Qt.StrongFocus
            padding: 4
            Accessible.role: Accessible.Button
            Accessible.name: qsTr("See All %1").arg(catalogShelfRoot.sectionTitle)
            onClicked: catalogShelfRoot.seeAllTriggered()

            background: Rectangle {
                radius: Theme.radiusSm
                color: seeAllButton.hovered ? Theme.overlayHover : "transparent"
                border.color: seeAllButton.visualFocus ? Theme.focusRingColor : "transparent"
                border.width: seeAllButton.visualFocus ? Theme.focusRingWidth : 0
            }

            contentItem: RowLayout {
                spacing: 4

                Text {
                    text: seeAllButton.text
                    color: seeAllButton.hovered ? Theme.textPrimary : Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontCaption
                    font.weight: Font.Medium
                }

                AppIcon {
                    iconName: "chevron-forward"
                    iconSize: 12
                    tintColor: seeAllButton.hovered ? Theme.textPrimary : Theme.textSecondary
                }
            }
        }
    }

    Text {
        visible: catalogShelfRoot.errorMessage.length > 0 && !catalogShelfRoot.loading
        text: catalogShelfRoot.errorMessage
        color: Theme.danger
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontCaption
        wrapMode: Text.WordWrap
    }

    RowLayout {
        visible: catalogShelfRoot.loading && (catalogShelfRoot.cardsModel === null || catalogShelfRoot.cardsModel.count
                                              === 0)
        spacing: Theme.spaceMd

        Repeater {
            model: 6

            delegate: Rectangle {
                required property int index

                implicitWidth: catalogShelfRoot.isLandscape ? Theme.cardLandscapeWidth : Theme.cardWidth
                implicitHeight: catalogShelfRoot.isLandscape ? Theme.cardLandscapeHeight : Theme.cardPosterHeight
                radius: Theme.radiusMd
                color: Theme.surface
                border.color: Theme.borderSubtle
                border.width: Theme.borderWidth
            }
        }
    }

    ListView {
        id: shelfList

        visible: catalogShelfRoot.cardsModel !== null && catalogShelfRoot.cardsModel.count > 0
        Layout.fillWidth: true
        Layout.preferredHeight: catalogShelfRoot.rowHeight
        orientation: ListView.Horizontal
        spacing: Theme.spaceMd
        clip: true
        cacheBuffer: 400
        boundsBehavior: Flickable.StopAtBounds
        highlightFollowsCurrentItem: true
        model: catalogShelfRoot.cardsModel

        delegate: MediaCard {
            landscape: catalogShelfRoot.isLandscape
            square: catalogShelfRoot.isSquare
            dismissible: catalogShelfRoot.isContinueWatching
            onActiveFocusChanged: {
                if (activeFocus && ListView.view !== null) {
                    ListView.view.currentIndex = index;
                    ListView.view.positionViewAtIndex(index, ListView.Contain);
                    catalogShelfRoot.itemFocused(index);
                }
            }
            onClicked: catalogShelfRoot.itemSelected(mediaId, mediaType, videoId)
            onActivated: catalogShelfRoot.itemSelected(mediaId, mediaType, videoId)
            onPlayRequested: {
                if (catalogShelfRoot.isContinueWatching) {
                    catalogShelfRoot.itemPlayed(mediaId);
                } else {
                    catalogShelfRoot.itemSelected(mediaId, mediaType, videoId);
                }
            }
            onDismissRequested: catalogShelfRoot.itemDismissed(mediaId)
        }
    }
}
