pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Item {
    id: searchPageRoot

    property string lastAnnouncedQuery: ""
    property int lastAnnouncedCount: -1

    Connections {
        target: SearchController

        function onResultsChanged(): void {
            if (!SearchController.loading && SearchController.submittedQuery.length > 0 && (
                        SearchController.submittedQuery !== searchPageRoot.lastAnnouncedQuery
                        || SearchController.catalogCount !== searchPageRoot.lastAnnouncedCount)) {
                searchPageRoot.lastAnnouncedQuery = SearchController.submittedQuery;
                searchPageRoot.lastAnnouncedCount = SearchController.catalogCount;
                // catalogCount is the number of catalogs searched, not a
                // count of matching titles.
                ThemeHelper.announce(searchPageRoot, SearchController.catalogCount === 1 ? qsTr(
                                                                                               "%1 catalog searched").arg(
                                                                                               SearchController.catalogCount) :
                                                                                           qsTr("%1 catalogs searched").arg(
                                                                                               SearchController.catalogCount),
                                     false);
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.spaceXl
        anchors.rightMargin: Theme.spaceXl
        anchors.topMargin: Theme.spaceSm
        anchors.bottomMargin: Theme.spaceLg
        spacing: Theme.spaceLg

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spaceMd

            Text {
                text: SearchController.submittedQuery.length > 0 ? qsTr("Search results for \"%1\"").arg(
                                                                       SearchController.submittedQuery) : qsTr("Search")
                color: Theme.textPrimary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontH1
                font.weight: Font.Bold
            }

            Item {
                id: searchSpinner

                visible: SearchController.loading
                implicitWidth: 20
                implicitHeight: 20

                Rectangle {
                    anchors.fill: parent
                    radius: width / 2
                    color: "transparent"
                    border.color: Theme.border
                    border.width: 2
                }

                Item {
                    anchors.fill: parent

                    Rectangle {
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.top: parent.top
                        width: 6
                        height: 6
                        radius: 3
                        color: Theme.accent
                    }

                    RotationAnimator on rotation {
                        from: 0
                        to: 360
                        duration: 900
                        loops: Animation.Infinite
                        running: searchSpinner.visible && !Theme.reducedMotion
                    }
                }
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            ListView {
                id: searchResultsList

                anchors.fill: parent
                spacing: Theme.space2xl
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                model: SearchController.resultsModel

                T.ScrollBar.vertical: AppScrollBar {}

                delegate: CatalogShelf {
                    id: searchShelf

                    width: searchResultsList.width
                    showSeeAll: false
                    onItemFocused: searchResultsList.positionViewAtIndex(searchShelf.index, ListView.Contain)
                    onVisibleTriggered: idx => SearchController.catalogVisible(idx)
                    onItemSelected: (mediaId, mediaType, videoId) => SearchController.openItem(mediaId, mediaType,
                                                                                               videoId)
                }
            }

            ColumnLayout {
                anchors.centerIn: parent
                visible: SearchController.resultsModel.count === 0 && !SearchController.loading
                spacing: Theme.spaceMd

                AppIcon {
                    Layout.alignment: Qt.AlignHCenter
                    iconName: "search"
                    iconSize: 38
                    tintColor: Theme.textMuted
                }

                Text {
                    text: SearchController.submittedQuery.length > 0 ? qsTr("No matching titles found") : qsTr(
                                                                           "Type a movie, show, or magnet link above")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }
            }
        }
    }
}
