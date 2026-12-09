pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Rectangle {
    id: metaPreviewPaneRoot

    implicitWidth: Theme.previewDrawerWidth
    radius: Theme.radiusLg
    color: Theme.surface
    border.color: Theme.border
    border.width: 1
    clip: true

    Image {
        anchors.fill: parent
        source: DetailsController.backgroundSource.length > 0 ? DetailsController.backgroundSource :
                                                                DetailsController.posterSource
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: false
        retainWhileLoading: true
        sourceSize.width: ThemeHelper.cappedLogicalSize(360, Screen.devicePixelRatio, 720)
        sourceSize.height: ThemeHelper.cappedLogicalSize(540, Screen.devicePixelRatio, 1080)
        opacity: (status === Image.Ready || (status === Image.Loading && paintedWidth > 0)) ? 0.24 : 0.0
    }

    Rectangle {
        anchors.fill: parent
        gradient: Gradient {
            GradientStop {
                position: 0.0
                color: "#cc151322"
            }
            GradientStop {
                position: 0.45
                color: "#e613111c"
            }
            GradientStop {
                position: 1.0
                color: "#f50e0c18"
            }
        }
    }

    ColumnLayout {
        anchors.centerIn: parent
        visible: DetailsController.loading
        spacing: Theme.spaceMd

        T.BusyIndicator {
            Layout.alignment: Qt.AlignHCenter
            running: DetailsController.loading && !Theme.reducedMotion
            implicitWidth: 32
            implicitHeight: 32
        }

        Text {
            Layout.alignment: Qt.AlignHCenter
            text: qsTr("Loading preview...")
            color: Theme.textSecondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontCaption
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.spaceXl
        spacing: Theme.spaceLg
        visible: !DetailsController.loading && DetailsController.hasContent

        Flickable {
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: width
            contentHeight: contentColumn.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds

            T.ScrollBar.vertical: AppScrollBar {}

            ColumnLayout {
                id: contentColumn

                width: parent.width
                spacing: Theme.spaceLg

                Item {
                    Layout.fillWidth: true
                    Layout.preferredHeight: logoImg.visible ? 76 : titleLabel.implicitHeight

                    Image {
                        id: logoImg

                        anchors.horizontalCenter: parent.horizontalCenter
                        width: parent.width
                        height: 76
                        source: DetailsController.logoSource
                        fillMode: Image.PreserveAspectFit
                        asynchronous: true
                        cache: true
                        retainWhileLoading: true
                        sourceSize.width: ThemeHelper.cappedLogicalSize(260, Screen.devicePixelRatio, 520)
                        sourceSize.height: ThemeHelper.cappedLogicalSize(76, Screen.devicePixelRatio, 152)
                        visible: DetailsController.logoSource.length > 0 && (status === Image.Ready || (status
                                                                                                        === Image.Loading
                                                                                                        && paintedWidth
                                                                                                        > 0))
                    }

                    Text {
                        id: titleLabel

                        anchors.left: parent.left
                        anchors.right: parent.right
                        visible: !logoImg.visible
                        text: DetailsController.title
                        color: Theme.textPrimary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontH1
                        font.weight: Font.Bold
                        font.capitalization: Font.AllUppercase
                        font.letterSpacing: 1.8
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.WordWrap
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceMd

                    Text {
                        visible: DetailsController.year.length > 0
                        text: DetailsController.year
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
                        font.weight: Font.Medium
                    }

                    Text {
                        visible: DetailsController.runtime.length > 0
                        text: DetailsController.runtime
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
                        font.weight: Font.Medium
                    }

                    Item {
                        Layout.fillWidth: true
                    }

                    RowLayout {
                        visible: DetailsController.rating.length > 0
                        spacing: Theme.spaceXs

                        Text {
                            text: DetailsController.rating
                            color: Theme.textPrimary
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontBody
                            font.weight: Font.DemiBold
                        }

                        Rectangle {
                            radius: 3
                            color: Theme.imdbYellow
                            implicitWidth: imdbText.implicitWidth + 8
                            implicitHeight: imdbText.implicitHeight + 4

                            Text {
                                id: imdbText

                                anchors.centerIn: parent
                                text: "IMDb"
                                color: Theme.textOnLight
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontMicro
                                font.weight: Font.Black
                            }
                        }
                    }
                }

                Text {
                    Layout.fillWidth: true
                    visible: DetailsController.description.length > 0
                    text: DetailsController.description
                    color: Theme.textPrimary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontCaption
                    lineHeight: 1.45
                    wrapMode: Text.WordWrap
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    visible: DetailsController.genres.length > 0
                    spacing: Theme.spaceSm

                    Text {
                        text: qsTr("GENRES")
                        color: Theme.textMuted
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontMicro
                        font.weight: Font.Bold
                        font.letterSpacing: 1.0
                    }

                    Flow {
                        Layout.fillWidth: true
                        spacing: Theme.spaceSm

                        Repeater {
                            model: DetailsController.genres

                            delegate: AppChip {
                                required property string modelData
                                text: modelData
                                onClicked: DetailsController.openLink("genre", modelData)
                            }
                        }
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    visible: DetailsController.cast.length > 0
                    spacing: Theme.spaceSm

                    Text {
                        text: qsTr("CAST")
                        color: Theme.textMuted
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontMicro
                        font.weight: Font.Bold
                        font.letterSpacing: 1.0
                    }

                    Flow {
                        Layout.fillWidth: true
                        spacing: Theme.spaceSm

                        Repeater {
                            model: DetailsController.cast

                            delegate: AppChip {
                                required property string modelData
                                text: modelData
                                onClicked: DetailsController.openLink("cast", modelData)
                            }
                        }
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    visible: DetailsController.directors.length > 0
                    spacing: Theme.spaceSm

                    Text {
                        text: qsTr("DIRECTORS")
                        color: Theme.textMuted
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontMicro
                        font.weight: Font.Bold
                        font.letterSpacing: 1.0
                    }

                    Flow {
                        Layout.fillWidth: true
                        spacing: Theme.spaceSm

                        Repeater {
                            model: DetailsController.directors

                            delegate: AppChip {
                                required property string modelData
                                text: modelData
                                onClicked: DetailsController.openLink("director", modelData)
                            }
                        }
                    }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spaceSm

            AppIconButton {
                visible: DetailsController.hasTrailer
                enabled: DetailsController.trailerSelectionId.length > 0
                iconName: "trailer"
                iconSize: 18
                buttonSize: Theme.controlHeight
                fillColor: Theme.controlBackground
                tooltipText: qsTr("Watch Trailer")
                onClicked: DetailsController.playTrailer()
            }

            Rectangle {
                implicitHeight: Theme.controlHeight
                implicitWidth: previewActionRow.implicitWidth + 8
                radius: Theme.radiusPill
                color: Theme.controlBackground
                border.color: Theme.border
                border.width: 1

                RowLayout {
                    id: previewActionRow

                    anchors.centerIn: parent
                    spacing: 2

                    AppIconButton {
                        iconName: DetailsController.isInLibrary ? "remove-from-library" : "add-to-library"
                        iconSize: 16
                        buttonSize: 34
                        iconColor: DetailsController.isInLibrary ? Theme.accent : Theme.textPrimary
                        tooltipText: DetailsController.isInLibrary ? qsTr("Remove from Library") : qsTr(
                                                                         "Add to Library")
                        onClicked: DiscoverController.toggleLibraryPreview(DetailsController.mediaId)
                    }

                    AppIconButton {
                        iconName: DetailsController.isWatched ? "eye-off" : "eye"
                        iconSize: 16
                        buttonSize: 34
                        iconColor: DetailsController.isWatched ? Theme.accent : Theme.textPrimary
                        tooltipText: DetailsController.isWatched ? qsTr("Mark Unwatched") : qsTr("Mark Watched")
                        onClicked: DetailsController.toggleWatched()
                    }
                }
            }

            Item {
                Layout.fillWidth: true
            }

            AppButton {
                variant: "primary"
                iconName: "play"
                text: qsTr("Show")
                buttonRadius: Theme.radiusPill
                onClicked: DiscoverController.playPreview()
            }
        }
    }
}
