pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Item {
    id: detailsPageRoot

    property bool showEpisodesTab: DetailsController.isSeries
    property int manualSeason: 1
    property int manualEpisode: 1
    readonly property list<string> rankingModes: ["Smart", "Quality", "Smallest", "Seeders", "Original"]
    property string trackedUserRatingMediaId: ""
    property string announcedUserRating: ""
    property string announcedUserRatingError: ""
    property bool userRatingInitialized: false

    Connections {
        target: DetailsController

        function onDetailsChanged(): void {
            if (DetailsController.routeReset && DetailsController.mediaId.length > 0) {
                detailsPageRoot.showEpisodesTab = DetailsController.isSeries;
                episodeSearchField.clearInput();
            }
            if (DetailsController.activeSeason >= 0) {
                detailsPageRoot.manualSeason = DetailsController.activeSeason;
            }
        }

        function onSeasonChanged(): void {
            if (DetailsController.activeSeason >= 0) {
                detailsPageRoot.manualSeason = DetailsController.activeSeason;
            }
        }

        function onUserRatingChanged(): void {
            if (DetailsController.mediaId !== detailsPageRoot.trackedUserRatingMediaId) {
                detailsPageRoot.trackedUserRatingMediaId = DetailsController.mediaId;
                detailsPageRoot.userRatingInitialized = false;
                detailsPageRoot.announcedUserRating = "";
                detailsPageRoot.announcedUserRatingError = "";
            }
            if (DetailsController.userRatingLoading) {
                // A request is in flight: its projected status is blank,
                // so announcing here would claim the old rating was
                // removed before the outcome is known. The loading edge
                // also re-arms error announcement for this request, so a
                // retry failing with the same text announces again.
                detailsPageRoot.announcedUserRatingError = "";
                return;
            }
            if (!DetailsController.userRatingSupported) {
                // Support loss (sign-out, profile switch, closed rating
                // gate) blanks the projected status; that is not a user
                // clear, so reset announcement state (re-seeded on the
                // next supported load) and return without announcing
                // "Rating removed".
                detailsPageRoot.userRatingInitialized = false;
                detailsPageRoot.announcedUserRating = "";
                detailsPageRoot.announcedUserRatingError = "";
                return;
            }
            if (!detailsPageRoot.userRatingInitialized) {
                detailsPageRoot.userRatingInitialized = DetailsController.userRatingSupported;
                if (detailsPageRoot.userRatingInitialized) {
                    detailsPageRoot.announcedUserRating = DetailsController.userRating;
                }
                return;
            }
            if (DetailsController.userRatingError.length > 0) {
                // Full details syncs re-emit this signal while the error
                // persists; announce a given failure only once. The
                // announced rating stays untouched on failure.
                if (DetailsController.userRatingError !== detailsPageRoot.announcedUserRatingError) {
                    detailsPageRoot.announcedUserRatingError = DetailsController.userRatingError;
                    ThemeHelper.announce(detailsPageRoot, DetailsController.userRatingError);
                }
                return;
            }
            detailsPageRoot.announcedUserRatingError = "";
            if (DetailsController.userRating !== detailsPageRoot.announcedUserRating) {
                const previousRating = detailsPageRoot.announcedUserRating;
                detailsPageRoot.announcedUserRating = DetailsController.userRating;
                if (DetailsController.userRating === "liked") {
                    ThemeHelper.announce(detailsPageRoot, qsTr("Marked as Liked"));
                } else if (DetailsController.userRating === "loved") {
                    ThemeHelper.announce(detailsPageRoot, qsTr("Marked as Loved"));
                } else if (previousRating === "liked" || previousRating === "loved" || previousRating === "watched") {
                    ThemeHelper.announce(detailsPageRoot, qsTr("Rating removed"));
                }
            }
        }
    }

    // Full-bleed atmospheric backdrop matching screenshot 3
    Image {
        anchors.fill: parent
        source: DetailsController.backgroundSource.length > 0 ? DetailsController.backgroundSource :
                                                                DetailsController.posterSource
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: false
        retainWhileLoading: true
        sourceSize.width: ThemeHelper.cappedLogicalSize(1920, Screen.devicePixelRatio, 1920)
        sourceSize.height: ThemeHelper.cappedLogicalSize(1080, Screen.devicePixelRatio, 1080)
        opacity: (status === Image.Ready || (status === Image.Loading && paintedWidth > 0)) ? 0.62 : 0.0

        Behavior on opacity {
            enabled: !Theme.reducedMotion
            NumberAnimation {
                duration: Theme.animNormal
            }
        }
    }

    // Left-to-right & bottom scrim guaranteeing readable text contrast >= 4.5:1
    Rectangle {
        anchors.fill: parent
        gradient: Gradient {
            orientation: Gradient.Horizontal
            GradientStop {
                position: 0.0
                color: "#f20c0b11"
            }
            GradientStop {
                position: 0.45
                color: "#b30c0b11"
            }
            GradientStop {
                position: 1.0
                color: "#660c0b11"
            }
        }
    }

    Rectangle {
        anchors.fill: parent
        gradient: Gradient {
            GradientStop {
                position: 0.0
                color: "#730c0b11"
            }
            GradientStop {
                position: 0.4
                color: "transparent"
            }
            GradientStop {
                position: 1.0
                color: "#e60c0b11"
            }
        }
    }

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.space2xl
        anchors.rightMargin: Theme.space2xl
        anchors.topMargin: Theme.spaceMd
        anchors.bottomMargin: Theme.space2xl
        spacing: Theme.space2xl

        // Left metadata & actions column
        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            Flickable {
                anchors.fill: parent
                visible: DetailsController.hasContent
                contentWidth: width
                contentHeight: leftMetaCol.implicitHeight
                clip: true
                boundsBehavior: Flickable.StopAtBounds

                T.ScrollBar.vertical: AppScrollBar {}

                ColumnLayout {
                    id: leftMetaCol

                    width: Math.min(parent.width, 540)
                    spacing: Theme.spaceXl

                    Item {
                        Layout.fillWidth: true
                        Layout.preferredHeight: heroLogo.visible ? 120 : heroTitle.implicitHeight

                        Image {
                            id: heroLogo

                            anchors.left: parent.left
                            width: Math.min(parent.width, 400)
                            height: 120
                            source: DetailsController.logoSource
                            fillMode: Image.PreserveAspectFit
                            horizontalAlignment: Image.AlignLeft
                            asynchronous: true
                            cache: true
                            retainWhileLoading: false
                            sourceSize.width: ThemeHelper.cappedLogicalSize(400, Screen.devicePixelRatio, 800)
                            sourceSize.height: ThemeHelper.cappedLogicalSize(120, Screen.devicePixelRatio, 240)
                            visible: DetailsController.logoSource.length > 0 && status === Image.Ready
                        }

                        Text {
                            id: heroTitle

                            anchors.left: parent.left
                            anchors.right: parent.right
                            visible: !heroLogo.visible
                            text: DetailsController.title
                            textFormat: Text.PlainText
                            color: Theme.textPrimary
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontDisplay
                            font.weight: Font.Bold
                            font.capitalization: Font.AllUppercase
                            font.letterSpacing: 3.0
                            wrapMode: Text.WordWrap
                        }
                    }

                    Item {
                        Layout.preferredHeight: Theme.spaceLg
                    }

                    // Meta info line: year, runtime, IMDb, third-party ratings
                    Flow {
                        Layout.fillWidth: true
                        spacing: Theme.spaceLg

                        Text {
                            visible: DetailsController.year.length > 0
                            text: DetailsController.year
                            color: Theme.textPrimary
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontBody
                            font.weight: Font.Medium
                        }

                        Text {
                            visible: DetailsController.runtime.length > 0
                            text: DetailsController.runtime
                            color: Theme.textPrimary
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontBody
                            font.weight: Font.Medium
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
                                implicitWidth: imdbTag.implicitWidth + 8
                                implicitHeight: imdbTag.implicitHeight + 4

                                Text {
                                    id: imdbTag

                                    anchors.centerIn: parent
                                    text: "IMDb"
                                    color: Theme.textOnLight
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontMicro
                                    font.weight: Font.Black
                                }
                            }
                        }

                        AppChip {
                            visible: DetailsController.rottenTomatoes.length > 0
                            text: "RT " + DetailsController.rottenTomatoes
                            enabled: false
                        }

                        AppChip {
                            visible: DetailsController.metacritic.length > 0
                            text: "MC " + DetailsController.metacritic
                            enabled: false
                        }

                        AppChip {
                            visible: DetailsController.letterboxd.length > 0
                            text: "LB " + DetailsController.letterboxd
                            enabled: false
                        }

                        AppChip {
                            visible: DetailsController.anilist.length > 0
                            text: qsTr("AniList %1").arg(DetailsController.anilist)
                            enabled: false
                        }

                        AppChip {
                            visible: DetailsController.kitsu.length > 0
                            text: qsTr("Kitsu %1").arg(DetailsController.kitsu)
                            enabled: false
                        }
                    }

                    Text {
                        Layout.fillWidth: true
                        visible: DetailsController.description.length > 0
                        text: DetailsController.description
                        textFormat: Text.PlainText
                        color: Theme.textPrimary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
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

                    // Bottom action row: Trailer, Library, Watched, Notifications, Share
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spaceMd

                        AppButton {
                            visible: DetailsController.hasTrailer
                            enabled: DetailsController.trailerSelectionId.length > 0
                            variant: "secondary"
                            iconName: "trailer"
                            text: qsTr("Trailer")
                            buttonRadius: Theme.radiusPill
                            onClicked: DetailsController.playTrailer()
                        }

                        Rectangle {
                            implicitHeight: Theme.controlHeight
                            implicitWidth: actionGroupRow.implicitWidth + 12
                            radius: Theme.radiusPill
                            color: Theme.controlBackground
                            border.color: Theme.border
                            border.width: Theme.borderWidth

                            RowLayout {
                                id: actionGroupRow

                                anchors.centerIn: parent
                                spacing: 4

                                AppIconButton {
                                    iconName: DetailsController.isInLibrary ? "remove-from-library" : "add-to-library"
                                    iconSize: 16
                                    buttonSize: 34
                                    iconColor: DetailsController.isInLibrary ? Theme.accent : Theme.textPrimary
                                    tooltipText: DetailsController.isInLibrary ? qsTr("Remove from Library") : qsTr(
                                                                                     "Add to Library")
                                    onClicked: DetailsController.toggleLibrary()
                                }

                                AppIconButton {
                                    iconName: DetailsController.isWatched ? "eye-off" : "eye"
                                    iconSize: 16
                                    buttonSize: 34
                                    iconColor: DetailsController.isWatched ? Theme.accent : Theme.textPrimary
                                    tooltipText: DetailsController.isWatched ? qsTr("Mark Unwatched") : qsTr(
                                                                                   "Mark Watched")
                                    onClicked: DetailsController.toggleWatched()
                                }

                                AppIconButton {
                                    visible: DetailsController.isSeries && DetailsController.isInLibrary
                                    iconName: DetailsController.notificationsEnabled ? "notifications" :
                                                                                       "notifications-outline"
                                    iconSize: 16
                                    buttonSize: 34
                                    iconColor: DetailsController.notificationsEnabled ? Theme.accent : Theme.textPrimary
                                    tooltipText: DetailsController.notificationsEnabled ? qsTr("Disable notifications") :
                                                                                          qsTr("Enable notifications")
                                    onClicked: DetailsController.setNotificationsEnabled(
                                                   !DetailsController.notificationsEnabled)
                                }
                            }
                        }

                        Rectangle {
                            visible: DetailsController.userRatingSupported
                            implicitHeight: Theme.controlHeight
                            implicitWidth: userRatingRow.implicitWidth + 12
                            radius: Theme.radiusPill
                            color: Theme.controlBackground
                            border.color: Theme.border
                            border.width: Theme.borderWidth

                            RowLayout {
                                id: userRatingRow

                                anchors.centerIn: parent
                                spacing: 4

                                AppIconButton {
                                    iconName: DetailsController.userRating === "liked" ? "thumbs-up" :
                                                                                         "thumbs-up-outline"
                                    iconSize: 16
                                    buttonSize: 34
                                    enabled: !DetailsController.userRatingLoading
                                    iconColor: DetailsController.userRating === "liked" ? Theme.accent :
                                                                                          Theme.textPrimary
                                    tooltipText: DetailsController.userRating === "liked" ? qsTr("Remove like") : qsTr(
                                                                                                "Like")
                                    Accessible.checkable: true
                                    Accessible.checked: DetailsController.userRating === "liked"
                                    onClicked: DetailsController.toggleUserRating("liked")
                                }

                                AppIconButton {
                                    iconName: DetailsController.userRating === "loved" ? "heart" : "heart-outline"
                                    iconSize: 16
                                    buttonSize: 34
                                    enabled: !DetailsController.userRatingLoading
                                    iconColor: DetailsController.userRating === "loved" ? Theme.accent :
                                                                                          Theme.textPrimary
                                    tooltipText: DetailsController.userRating === "loved" ? qsTr("Remove love") : qsTr(
                                                                                                "Love")
                                    Accessible.checkable: true
                                    Accessible.checked: DetailsController.userRating === "loved"
                                    onClicked: DetailsController.toggleUserRating("loved")
                                }
                            }
                        }

                        AppIconButton {
                            visible: DetailsController.shareUrl.length > 0
                            iconName: "share"
                            iconSize: 16
                            buttonSize: Theme.controlHeight
                            fillColor: Theme.controlBackground
                            tooltipText: qsTr("Share")
                            onClicked: shareDialog.open()
                        }
                    }

                    Text {
                        visible: DetailsController.userRatingError.length > 0
                        Layout.fillWidth: true
                        text: DetailsController.userRatingError
                        color: Theme.danger
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontCaption
                        wrapMode: Text.Wrap
                    }
                }
            }

            ColumnLayout {
                anchors.centerIn: parent
                width: Math.min(parent.width - Theme.space2xl, 420)
                visible: !DetailsController.hasContent
                spacing: Theme.spaceMd

                AppIcon {
                    Layout.alignment: Qt.AlignHCenter
                    iconName: DetailsController.loading ? "play" : "library-outline"
                    iconSize: 36
                    tintColor: DetailsController.loading ? Theme.accent : Theme.textMuted
                }

                Text {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    text: DetailsController.loading ? qsTr("Loading details...") : qsTr("Details unavailable")
                    color: Theme.textPrimary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontH2
                    font.weight: Font.DemiBold
                }

                Text {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.WordWrap
                    text: DetailsController.loading ? qsTr("Fetching title metadata and episode information...") : qsTr(
                                                          "Metadata could not be loaded for this title. Any available addon streams still appear on the right.")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }
            }
        }

        // Right-side streams / episodes drawer matching screenshot 3
        Rectangle {
            Layout.fillHeight: true
            Layout.preferredWidth: Theme.detailsStreamsWidth
            radius: Theme.radiusLg
            color: Theme.panelScrim
            border.color: Theme.border
            border.width: Theme.borderWidth
            clip: true

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: Theme.spaceLg
                spacing: Theme.spaceMd

                // Episodes vs Streams mode toggle for series
                RowLayout {
                    visible: DetailsController.isSeries
                    Layout.fillWidth: true
                    spacing: Theme.spaceSm

                    AppButton {
                        id: episodesTabButton

                        Layout.fillWidth: true
                        variant: detailsPageRoot.showEpisodesTab ? "primary" : "secondary"
                        iconName: "episodes"
                        text: qsTr("Episodes")
                        implicitHeight: 36
                        Accessible.role: Accessible.PageTab
                        Accessible.selectable: true
                        Accessible.selected: detailsPageRoot.showEpisodesTab
                        Accessible.checkable: true
                        Accessible.checked: detailsPageRoot.showEpisodesTab
                        Accessible.onPressAction: episodesTabButton.click()
                        onClicked: detailsPageRoot.showEpisodesTab = true
                    }

                    AppButton {
                        id: streamsTabButton

                        Layout.fillWidth: true
                        variant: !detailsPageRoot.showEpisodesTab ? "primary" : "secondary"
                        iconName: "play"
                        text: qsTr("Streams")
                        implicitHeight: 36
                        Accessible.role: Accessible.PageTab
                        Accessible.selectable: true
                        Accessible.selected: !detailsPageRoot.showEpisodesTab
                        Accessible.checkable: true
                        Accessible.checked: !detailsPageRoot.showEpisodesTab
                        Accessible.onPressAction: streamsTabButton.click()
                        onClicked: detailsPageRoot.showEpisodesTab = false
                    }
                }

                // Series episodes view
                ColumnLayout {
                    visible: DetailsController.isSeries && detailsPageRoot.showEpisodesTab
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: Theme.spaceMd

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spaceXs

                        AppIconButton {
                            iconName: "chevron-back"
                            iconSize: 14
                            buttonSize: 32
                            tooltipText: qsTr("Previous season")
                            onClicked: DetailsController.stepSeason(-1)
                        }

                        Flickable {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 32
                            contentWidth: seasonRow.implicitWidth
                            contentHeight: 32
                            clip: true

                            Row {
                                id: seasonRow

                                spacing: Theme.spaceXs

                                Repeater {
                                    model: DetailsController.seasons

                                    delegate: AppChip {
                                        required property int modelData

                                        text: modelData === 0 ? qsTr("Specials") : qsTr("S%1").arg(modelData)
                                        selected: DetailsController.activeSeason === modelData
                                        selectionControl: true
                                        onClicked: DetailsController.selectSeason(modelData)
                                    }
                                }
                            }
                        }

                        AppIconButton {
                            iconName: "chevron-forward"
                            iconSize: 14
                            buttonSize: 32
                            tooltipText: qsTr("Next season")
                            onClicked: DetailsController.stepSeason(1)
                        }

                        AppIconButton {
                            iconName: "checkmark"
                            iconSize: 14
                            buttonSize: 32
                            tooltipText: qsTr("Toggle season watched")
                            onClicked: DetailsController.toggleSeasonWatched(DetailsController.activeSeason)
                        }
                    }

                    AppTextField {
                        id: episodeSearchField

                        Layout.fillWidth: true
                        placeholderText: qsTr("Filter episodes...")
                        leadingIcon: "search"
                        searchEdit: true
                        onTextEditedByUser: val => DetailsController.setEpisodeSearch(val)
                    }

                    ListView {
                        id: episodesList

                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        spacing: Theme.spaceSm
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds
                        model: DetailsController.episodesModel

                        T.ScrollBar.vertical: AppScrollBar {}

                        delegate: T.Button {
                            id: epItem

                            required property int index
                            required property string episodeId
                            required property string title
                            required property string released
                            required property string thumbnailSource
                            required property int episodeNum
                            required property bool isUpcoming
                            required property bool isWatched
                            required property real progress

                            width: episodesList.width
                            implicitHeight: 68
                            focusPolicy: Qt.StrongFocus

                            readonly property string accessibleDescription: {
                                var text = epItem.released;
                                if (epItem.isWatched) {
                                    text = text.length > 0 ? text + ", " + qsTr("Watched") : qsTr("Watched");
                                }
                                if (epItem.isUpcoming) {
                                    text = text.length > 0 ? text + ", " + qsTr("Upcoming") : qsTr("Upcoming");
                                }
                                if (epItem.progress > 0.0) {
                                    const progressText = qsTr("Progress %1%").arg(Math.round(epItem.progress * 100));
                                    text = text.length > 0 ? text + ", " + progressText : progressText;
                                }
                                return text;
                            }

                            Accessible.role: Accessible.Button
                            Accessible.name: qsTr("Episode %1: %2").arg(epItem.episodeNum).arg(epItem.title)
                            Accessible.description: epItem.accessibleDescription
                            Accessible.selectable: true
                            Accessible.selected: DetailsController.activeEpisodeId === epItem.episodeId
                            onClicked: {
                                DetailsController.selectEpisode(epItem.episodeId);
                                detailsPageRoot.showEpisodesTab = false;
                            }

                            background: Rectangle {
                                radius: Theme.radiusMd
                                color: (DetailsController.activeEpisodeId === epItem.episodeId) ? Theme.accentSoft : (
                                                                                                      epItem.hovered
                                                                                                      ? Theme.surfaceHover :
                                                                                                        Theme.surface)
                                border.color: epItem.visualFocus ? Theme.focusRingColor : (
                                                                       DetailsController.activeEpisodeId
                                                                       === epItem.episodeId ? Theme.accent :
                                                                                              Theme.borderSubtle)
                                border.width: epItem.visualFocus ? Theme.focusRingWidth : Theme.borderWidth
                            }

                            contentItem: RowLayout {
                                spacing: Theme.spaceMd

                                Rectangle {
                                    Layout.preferredWidth: 84
                                    Layout.preferredHeight: 50
                                    radius: 6
                                    color: Theme.controlBackground

                                    Image {
                                        anchors.fill: parent
                                        source: epItem.thumbnailSource
                                        fillMode: Image.PreserveAspectCrop
                                        asynchronous: true
                                        cache: true
                                        mipmap: false
                                        sourceSize.width: ThemeHelper.cappedLogicalSize(84, Screen.devicePixelRatio,
                                                                                        512)
                                        sourceSize.height: ThemeHelper.cappedLogicalSize(50, Screen.devicePixelRatio,
                                                                                         512)
                                        visible: status === Image.Ready
                                    }

                                    Rectangle {
                                        visible: epItem.progress > 0.0
                                        anchors.left: parent.left
                                        anchors.right: parent.right
                                        anchors.bottom: parent.bottom
                                        height: 3
                                        color: Theme.scrim

                                        Rectangle {
                                            width: parent.width * Math.min(1.0, Math.max(0.0, epItem.progress))
                                            height: parent.height
                                            color: Theme.accent
                                        }
                                    }
                                }

                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 2

                                    Text {
                                        Layout.fillWidth: true
                                        text: qsTr("%1. %2").arg(epItem.episodeNum).arg(epItem.title)
                                        textFormat: Text.PlainText
                                        color: Theme.textPrimary
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontCaption
                                        font.weight: Font.Medium
                                        elide: Text.ElideRight
                                    }

                                    Text {
                                        visible: epItem.released.length > 0 || epItem.isUpcoming
                                        text: epItem.isUpcoming ? qsTr("Upcoming • %1").arg(epItem.released) :
                                                                  epItem.released

                                        textFormat: Text.PlainText
                                        color: Theme.textMuted
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                    }
                                }

                                AppIconButton {
                                    iconName: epItem.isWatched ? "checkmark" : "eye"
                                    iconSize: 14
                                    buttonSize: 30
                                    iconColor: epItem.isWatched ? Theme.success : Theme.textMuted
                                    tooltipText: qsTr("Toggle episode watched")
                                    accessibleName: qsTr("Toggle watched for episode %1").arg(epItem.episodeNum)
                                    onClicked: DetailsController.toggleEpisodeWatched(epItem.episodeId)
                                }
                            }
                        }
                    }
                }

                // Streams view
                ColumnLayout {
                    visible: !DetailsController.isSeries || !detailsPageRoot.showEpisodesTab
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: Theme.spaceMd

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spaceSm

                        Text {
                            Layout.fillWidth: true
                            text: DetailsController.streamLoadingCount > 0 ? qsTr("Loading %1 addons...").arg(
                                                                                 DetailsController.streamLoadingCount) :
                                                                             qsTr("STREAMS")
                            color: Theme.textMuted
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontMicro
                            font.weight: Font.Bold
                            font.letterSpacing: 1.0
                        }

                        AppIconButton {
                            iconName: "filters"
                            iconSize: 14
                            buttonSize: 28
                            iconColor: DetailsController.showFilteredStreams ? Theme.accent : Theme.textSecondary
                            tooltipText: qsTr("Show filtered streams")
                            onClicked: DetailsController.setShowFilteredStreams(!DetailsController.showFilteredStreams)
                        }

                        AppIconButton {
                            visible: ContentSettingsController.canCustomize
                            iconName: "settings-outline"
                            iconSize: 14
                            buttonSize: 28
                            iconColor: Theme.textSecondary
                            tooltipText: qsTr("Manage Stream Addons")
                            accessibleName: qsTr("Manage Stream Addons")
                            onClicked: ContentSettingsController.openForGroup("Streams")
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spaceSm

                        AppComboBox {
                            visible: DetailsController.providers.length > 0
                            Layout.fillWidth: true
                            Layout.minimumWidth: 110
                            prefixText: qsTr("Addon")
                            model: DetailsController.providers
                            currentIndex: Math.max(0, DetailsController.providers.indexOf(
                                                       DetailsController.activeProvider))
                            Accessible.name: qsTr("Filter streams by addon")
                            onActivated: idx => {
                                if (idx >= 0 && idx < DetailsController.providers.length) {
                                    DetailsController.setActiveProvider(DetailsController.providers[idx]);
                                }
                            }
                        }

                        AppComboBox {
                            Layout.fillWidth: true
                            Layout.minimumWidth: 110
                            prefixText: qsTr("Sort")
                            model: detailsPageRoot.rankingModes
                            currentIndex: Math.max(0, detailsPageRoot.rankingModes.indexOf(
                                                       DetailsController.rankingMode))
                            Accessible.name: qsTr("Stream ranking mode")
                            onActivated: idx => {
                                if (idx >= 0 && idx < detailsPageRoot.rankingModes.length) {
                                    DetailsController.setRankingMode(detailsPageRoot.rankingModes[idx]);
                                }
                            }
                        }
                    }

                    ListView {
                        id: streamsList

                        visible: DetailsController.streamsModel.count > 0
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        spacing: Theme.spaceSm
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds
                        model: DetailsController.streamsModel

                        T.ScrollBar.vertical: AppScrollBar {}

                        delegate: T.Button {
                            id: streamDelegate

                            required property string streamId
                            required property string name
                            required property string description
                            required property string provider
                            required property int score
                            required property string scoreSummary
                            required property bool filtered

                            width: streamsList.width
                            implicitHeight: Math.max(88, streamCol.implicitHeight + Theme.spaceMd * 2)
                            padding: Theme.spaceMd
                            focusPolicy: Qt.StrongFocus
                            Accessible.role: Accessible.Button
                            Accessible.name: qsTr("%1 stream: %2").arg(streamDelegate.provider).arg(streamDelegate.name)
                            Accessible.description: {
                                var text = streamDelegate.description;
                                if (streamDelegate.scoreSummary.length > 0) {
                                    text = text.length > 0 ? text + ", " + streamDelegate.scoreSummary :
                                                             streamDelegate.scoreSummary;
                                }
                                if (streamDelegate.filtered) {
                                    text = text.length > 0 ? text + ", " + qsTr("Filtered") : qsTr("Filtered");
                                }
                                return text;
                            }
                            onClicked: DetailsController.playStream(streamDelegate.streamId)

                            background: Rectangle {
                                radius: Theme.radiusMd
                                color: streamDelegate.down ? Theme.surfacePressed : (streamDelegate.hovered
                                                                                     ? Theme.surfaceHover :
                                                                                       Theme.surface)
                                border.color: streamDelegate.visualFocus ? Theme.focusRingColor : Theme.borderSubtle
                                border.width: streamDelegate.visualFocus ? Theme.focusRingWidth : Theme.borderWidth
                            }

                            contentItem: ColumnLayout {
                                id: streamCol

                                spacing: Theme.spaceXs

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: Theme.spaceSm

                                    Text {
                                        text: streamDelegate.provider
                                        textFormat: Text.PlainText
                                        color: Theme.textPrimary
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                        font.weight: Font.Bold
                                        elide: Text.ElideRight
                                    }

                                    Text {
                                        Layout.fillWidth: true
                                        text: streamDelegate.name
                                        textFormat: Text.PlainText
                                        color: Theme.accentHover
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                        font.weight: Font.Medium
                                        elide: Text.ElideRight
                                    }

                                    Text {
                                        visible: streamDelegate.filtered
                                        text: qsTr("Filtered")
                                        color: Theme.warning
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                        font.weight: Font.Bold
                                    }

                                    Text {
                                        visible: DetailsController.rankingMode !== "Original"
                                        text: (streamDelegate.score >= 0 ? "+" : "") + streamDelegate.score
                                        color: streamDelegate.score >= 0 ? Theme.success : Theme.textMuted
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                        font.weight: Font.Bold
                                    }
                                }

                                Text {
                                    Layout.fillWidth: true
                                    visible: streamDelegate.description.length > 0
                                    text: streamDelegate.description
                                    textFormat: Text.PlainText
                                    color: Theme.textPrimary
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontCaption
                                    wrapMode: Text.WordWrap
                                    maximumLineCount: 3
                                    elide: Text.ElideRight
                                }

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: Theme.spaceXs

                                    Text {
                                        Layout.fillWidth: true
                                        text: streamDelegate.scoreSummary
                                        textFormat: Text.PlainText
                                        color: Theme.textMuted
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                        elide: Text.ElideRight
                                    }

                                    AppIconButton {
                                        iconName: "link"
                                        iconSize: 13
                                        buttonSize: 26
                                        iconColor: Theme.textSecondary
                                        tooltipText: qsTr("Copy stream link")
                                        accessibleName: qsTr("Copy stream link for %1").arg(streamDelegate.name)
                                        onClicked: {
                                            if (DetailsController.copyStreamLink(streamDelegate.streamId)) {
                                                ThemeHelper.announce(detailsPageRoot, qsTr("Stream link copied"),
                                                                     false);
                                            }
                                        }
                                    }

                                    AppIconButton {
                                        iconName: "magnet-link"
                                        iconSize: 13
                                        buttonSize: 26
                                        iconColor: Theme.textSecondary
                                        tooltipText: qsTr("Copy magnet link")
                                        accessibleName: qsTr("Copy magnet link for %1").arg(streamDelegate.name)
                                        onClicked: {
                                            if (DetailsController.copyMagnetLink(streamDelegate.streamId)) {
                                                ThemeHelper.announce(detailsPageRoot, qsTr("Magnet link copied"),
                                                                     false);
                                            }
                                        }
                                    }

                                    AppIconButton {
                                        iconName: "download"
                                        iconSize: 13
                                        buttonSize: 26
                                        iconColor: Theme.textSecondary
                                        tooltipText: qsTr("Download stream")
                                        accessibleName: qsTr("Download %1").arg(streamDelegate.name)
                                        onClicked: DetailsController.downloadStream(streamDelegate.streamId)
                                    }

                                    AppIconButton {
                                        iconName: "external-player"
                                        iconSize: 13
                                        buttonSize: 26
                                        iconColor: Theme.textSecondary
                                        tooltipText: qsTr("Play stream")
                                        accessibleName: qsTr("Play %1").arg(streamDelegate.name)
                                        onClicked: DetailsController.playStream(streamDelegate.streamId)
                                    }
                                }
                            }
                        }
                    }

                    // Empty stream state matching WatchHub + manual episode lookup + "Install addons"
                    Item {
                        visible: DetailsController.streamsModel.count === 0
                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        ColumnLayout {
                            anchors.centerIn: parent
                            width: parent.width - Theme.spaceXl
                            spacing: Theme.spaceMd

                            Text {
                                Layout.fillWidth: true
                                text: {
                                    if (DetailsController.activeProvider !== "All") {
                                        return qsTr("No streams from %1").arg(DetailsController.activeProvider);
                                    }
                                    return DetailsController.streamLoadingCount > 0 ? qsTr(
                                                                                          "Searching addons for streams...") :
                                                                                      qsTr("No streams found for this item");
                                }
                                color: Theme.textSecondary
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontBody
                                horizontalAlignment: Text.AlignHCenter
                                wrapMode: Text.WordWrap
                            }

                            AppButton {
                                Layout.alignment: Qt.AlignHCenter
                                visible: DetailsController.activeProvider !== "All"
                                variant: "secondary"
                                text: qsTr("Show all addons")
                                buttonRadius: Theme.radiusPill
                                onClicked: DetailsController.setActiveProvider("All")
                            }

                            ColumnLayout {
                                visible: DetailsController.isSeries && DetailsController.activeProvider === "All"
                                Layout.fillWidth: true
                                spacing: Theme.spaceSm

                                RowLayout {
                                    Layout.alignment: Qt.AlignHCenter
                                    spacing: Theme.spaceMd

                                    RowLayout {
                                        spacing: Theme.spaceXxs

                                        Text {
                                            text: qsTr("S")
                                            color: Theme.textMuted
                                            font.family: Theme.fontFamily
                                            font.pixelSize: Theme.fontCaption
                                            font.weight: Font.Bold
                                        }

                                        AppIconButton {
                                            iconName: "chevron-back"
                                            iconSize: 12
                                            buttonSize: 28
                                            fillColor: Theme.controlBackground
                                            enabled: detailsPageRoot.manualSeason > 0
                                            tooltipText: qsTr("Decrease season")
                                            onClicked: detailsPageRoot.manualSeason = Math.max(0,
                                                                                               detailsPageRoot.manualSeason
                                                                                               - 1)
                                        }

                                        Text {
                                            Layout.minimumWidth: 24
                                            horizontalAlignment: Text.AlignHCenter
                                            text: qsTr("%1").arg(detailsPageRoot.manualSeason)
                                            color: Theme.textPrimary
                                            font.family: Theme.fontFamily
                                            font.pixelSize: Theme.fontBody
                                            font.weight: Font.DemiBold
                                        }

                                        AppIconButton {
                                            iconName: "chevron-forward"
                                            iconSize: 12
                                            buttonSize: 28
                                            fillColor: Theme.controlBackground
                                            tooltipText: qsTr("Increase season")
                                            onClicked: detailsPageRoot.manualSeason += 1
                                        }
                                    }

                                    RowLayout {
                                        spacing: Theme.spaceXxs

                                        Text {
                                            text: qsTr("E")
                                            color: Theme.textMuted
                                            font.family: Theme.fontFamily
                                            font.pixelSize: Theme.fontCaption
                                            font.weight: Font.Bold
                                        }

                                        AppIconButton {
                                            iconName: "chevron-back"
                                            iconSize: 12
                                            buttonSize: 28
                                            fillColor: Theme.controlBackground
                                            enabled: detailsPageRoot.manualEpisode > 1
                                            tooltipText: qsTr("Decrease episode")
                                            onClicked: detailsPageRoot.manualEpisode = Math.max(1,
                                                                                                detailsPageRoot.manualEpisode
                                                                                                - 1)
                                        }

                                        Text {
                                            Layout.minimumWidth: 24
                                            horizontalAlignment: Text.AlignHCenter
                                            text: qsTr("%1").arg(detailsPageRoot.manualEpisode)
                                            color: Theme.textPrimary
                                            font.family: Theme.fontFamily
                                            font.pixelSize: Theme.fontBody
                                            font.weight: Font.DemiBold
                                        }

                                        AppIconButton {
                                            iconName: "chevron-forward"
                                            iconSize: 12
                                            buttonSize: 28
                                            fillColor: Theme.controlBackground
                                            tooltipText: qsTr("Increase episode")
                                            onClicked: detailsPageRoot.manualEpisode += 1
                                        }
                                    }
                                }

                                AppButton {
                                    Layout.alignment: Qt.AlignHCenter
                                    variant: "primary"
                                    iconName: "play"
                                    text: qsTr("Show streams")
                                    buttonRadius: Theme.radiusPill
                                    onClicked: DetailsController.selectManualEpisode(detailsPageRoot.manualSeason,
                                                                                     detailsPageRoot.manualEpisode)
                                }
                            }

                            AppButton {
                                Layout.alignment: Qt.AlignHCenter
                                visible: DetailsController.streamLoadingCount === 0 && DetailsController.activeProvider
                                         === "All"
                                variant: "secondary"
                                iconName: "addons"
                                text: qsTr("Install addons")
                                buttonRadius: Theme.radiusPill
                                onClicked: NavigationState.selectTab(NavigationState.AddonsTab)
                            }
                        }
                    }
                }
            }
        }
    }

    ShareDialog {
        id: shareDialog
    }
}
