pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Item {
    id: addonsPageRoot

    property string lastSyncedSearch: ""
    // Identity of the addon being reordered; the delegate that receives
    // this transportUrl after the model sync reclaims focus (the model
    // reuses delegate objects per row, so focus would otherwise stay on
    // the row's new occupant).
    property string pendingReorderTransportUrl: ""
    property string pendingReorderName: ""

    Timer {
        id: pendingReorderClearTimer

        interval: 0
        repeat: false
        onTriggered: {
            addonsPageRoot.pendingReorderTransportUrl = "";
            addonsPageRoot.pendingReorderName = "";
        }
    }

    Timer {
        id: addonsSearchDebounce

        interval: 250
        repeat: false
        onTriggered: {
            addonsPageRoot.lastSyncedSearch = addonsSearchField.text;
            AddonsController.setSearch(addonsSearchField.text);
        }
    }

    Connections {
        target: AddonsController

        function onSearchQueryChanged(): void {
            if (AddonsController.searchQuery !== addonsPageRoot.lastSyncedSearch) {
                addonsPageRoot.lastSyncedSearch = AddonsController.searchQuery;
                addonsSearchField.text = AddonsController.searchQuery;
            }
        }

        function onAddonsChanged(): void {
            // Clear any stale pending reorder after the sync turn, so a
            // failed reorder cannot make a later data change steal focus.
            // A delegate that matched during setItems has already cleared
            // and announced by then.
            pendingReorderClearTimer.restart();
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.spaceXl
        anchors.rightMargin: Theme.spaceXl
        anchors.topMargin: Theme.spaceSm
        anchors.bottomMargin: Theme.spaceLg
        spacing: Theme.spaceLg

        // Top filter / action / search toolbar
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spaceMd

            AppComboBox {
                id: sourceComboBox

                model: AddonsController.sources
                currentIndex: Math.max(0, AddonsController.sources.indexOf(AddonsController.activeSource))
                Accessible.name: qsTr("Addon Source")
                onActivated: idx => {
                    if (idx >= 0 && idx < AddonsController.sources.length) {
                        AddonsController.setSource(AddonsController.sources[idx]);
                    }
                }
            }

            AppComboBox {
                id: typeComboBox

                model: AddonsController.types
                currentIndex: Math.max(0, AddonsController.types.indexOf(AddonsController.activeType))
                Accessible.name: qsTr("Addon Type")
                onActivated: idx => {
                    if (idx >= 0 && idx < AddonsController.types.length) {
                        AddonsController.setType(AddonsController.types[idx]);
                    }
                }
            }

            AppComboBox {
                id: communitySortComboBox

                visible: AddonsController.activeSource === "Community"
                model: AddonsController.communitySortOptions
                currentIndex: Math.max(0, AddonsController.communitySortOptions.indexOf(
                                           AddonsController.activeCommunitySort))
                Accessible.name: qsTr("Community Sort")
                onActivated: idx => {
                    if (idx >= 0 && idx < AddonsController.communitySortOptions.length) {
                        AddonsController.setCommunitySort(AddonsController.communitySortOptions[idx]);
                    }
                }
            }

            AppButton {
                visible: ContentSettingsController.canCustomize && AddonsController.activeSource === "Installed"
                variant: "secondary"
                iconName: "sort-up-down"
                text: qsTr("Customize Catalogs")
                onClicked: ContentSettingsController.openForGroup("Board")
            }

            AppButton {
                id: addAddonButton

                variant: "primary"
                iconName: "add-to-library"
                text: qsTr("+ Add addon")
                enabled: AddonsController.canMutateAddons
                onClicked: AddonsController.openAddAddonModal()
            }

            Item {
                Layout.fillWidth: true
            }

            AppTextField {
                id: addonsSearchField

                Layout.preferredWidth: 260
                leadingIcon: "search"
                clearable: true
                searchEdit: true
                placeholderText: qsTr("Search addons")
                onTextEditedByUser: value => {
                    addonsSearchDebounce.restart();
                }
                onCleared: {
                    addonsSearchDebounce.stop();
                    addonsPageRoot.lastSyncedSearch = "";
                    AddonsController.setSearch("");
                }
                onSubmitted: {
                    addonsSearchDebounce.stop();
                    addonsPageRoot.lastSyncedSearch = addonsSearchField.text;
                    AddonsController.setSearch(addonsSearchField.text);
                }
            }
        }

        // Add-on mutation lock notice (restricted sub-profile)
        Rectangle {
            visible: !AddonsController.canMutateAddons
            Layout.fillWidth: true
            implicitHeight: addonsLockedRow.implicitHeight + Theme.spaceMd * 2
            radius: Theme.radiusMd
            color: Theme.surface
            border.color: Theme.warning
            border.width: Theme.borderWidth

            RowLayout {
                id: addonsLockedRow

                anchors.fill: parent
                anchors.margins: Theme.spaceMd
                spacing: Theme.spaceMd

                AppIcon {
                    iconName: "lock"
                    iconSize: 18
                    tintColor: Theme.warning
                }

                Text {
                    Layout.fillWidth: true
                    text: AddonsController.addonsLocked ? qsTr("Add-ons are locked for this profile.") : qsTr(
                                                              "This profile cannot manage add-ons.")
                    color: Theme.textPrimary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                    wrapMode: Text.WordWrap
                }
            }
        }

        // Community unavailable notice
        Rectangle {
            visible: AddonsController.activeSource === "Community" && !AddonsController.communityAvailable
            Layout.fillWidth: true
            implicitHeight: communityErrorRow.implicitHeight + Theme.spaceMd * 2
            radius: Theme.radiusMd
            color: Theme.surface
            border.color: Theme.warning
            border.width: Theme.borderWidth

            RowLayout {
                id: communityErrorRow

                anchors.fill: parent
                anchors.margins: Theme.spaceMd
                spacing: Theme.spaceMd

                AppIcon {
                    iconName: "warning"
                    iconSize: 18
                    tintColor: Theme.warning
                }

                Text {
                    Layout.fillWidth: true
                    text: AddonsController.communityError.length > 0 ? AddonsController.communityError : qsTr(
                                                                           "Community addons directory is temporarily unavailable.")
                    color: Theme.textPrimary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                    wrapMode: Text.WordWrap
                }

                AppButton {
                    variant: "secondary"
                    text: qsTr("Open Directory")
                    onClicked: AddonsController.openCommunityDirectory()
                }
            }
        }

        // Addons list or empty/loading state
        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            ListView {
                id: addonsListView

                anchors.fill: parent
                visible: addonsListView.count > 0 || AddonsController.hasNextPage
                model: AddonsController.itemsModel
                spacing: Theme.spaceMd
                clip: true

                onAtYEndChanged: {
                    if (addonsListView.atYEnd && AddonsController.hasNextPage) {
                        AddonsController.loadNextPage();
                    }
                }

                T.ScrollBar.vertical: AppScrollBar {}

                footer: Item {
                    width: addonsListView.width
                    height: AddonsController.hasNextPage ? 56 : 0
                    visible: AddonsController.hasNextPage

                    AppButton {
                        anchors.centerIn: parent
                        variant: "secondary"
                        text: AddonsController.communityLoading ? qsTr("Loading...") : qsTr("Load more")
                        enabled: !AddonsController.communityLoading
                        onClicked: AddonsController.loadNextPage()
                    }
                }

                delegate: Rectangle {
                    id: addonCard

                    required property int index
                    required property string addonId
                    required property string name
                    required property string version
                    required property string description
                    required property string logoUrl
                    required property string logoSource
                    required property bool isInstalled
                    required property string transportUrl
                    required property string configurationUrl
                    required property string typesLabel
                    required property bool configurable
                    required property bool configurationRequired
                    required property bool supportsMovie
                    required property bool supportsSeries
                    required property bool supportsAnime
                    required property bool supportsTv
                    required property bool adult
                    required property bool p2p
                    required property bool official
                    required property bool protectedAddon

                    width: addonsListView.width - 14
                    implicitHeight: Math.max(96, cardRow.implicitHeight + Theme.spaceLg * 2)
                    radius: Theme.radiusLg
                    color: cardMouseArea.containsMouse ? Theme.surfaceHover : Theme.surface
                    border.color: addonCard.activeFocus ? Theme.focusRingColor : (cardMouseArea.containsMouse
                                                                                  ? Theme.borderStrong : Theme.border)
                    border.width: addonCard.activeFocus ? Theme.focusRingWidth : Theme.borderWidth
                    focus: true
                    activeFocusOnTab: true
                    Accessible.role: Accessible.Button
                    Accessible.name: qsTr("Addon %1").arg(addonCard.name)
                    Accessible.description: addonCard.description.length > 0 ? addonCard.typesLabel + ", "
                                                                               + addonCard.description :
                                                                               addonCard.typesLabel
                    Accessible.onPressAction: AddonsController.openDetails(addonCard.transportUrl)

                    onTransportUrlChanged: {
                        if (addonsPageRoot.pendingReorderTransportUrl.length > 0 && addonCard.transportUrl
                                === addonsPageRoot.pendingReorderTransportUrl) {
                            const movedName = addonsPageRoot.pendingReorderName;
                            const movedIndex = addonCard.index;
                            addonsPageRoot.pendingReorderTransportUrl = "";
                            addonsPageRoot.pendingReorderName = "";
                            addonsListView.currentIndex = movedIndex;
                            addonsListView.positionViewAtIndex(movedIndex, ListView.Contain);
                            addonCard.forceActiveFocus();
                            ThemeHelper.announce(addonCard, qsTr("%1 moved to position %2 of %3").arg(movedName).arg(
                                                     movedIndex + 1).arg(AddonsController.itemsModel.count), false);
                        }
                    }

                    function moveUp(): void {
                        if (addonCard.index > 0 && AddonsController.canReorder) {
                            addonsPageRoot.pendingReorderTransportUrl = addonCard.transportUrl;
                            addonsPageRoot.pendingReorderName = addonCard.name;
                            AddonsController.moveAddonUp(addonCard.index);
                        }
                    }

                    function moveDown(): void {
                        if (addonCard.index + 1 < AddonsController.itemsModel.count && AddonsController.canReorder) {
                            addonsPageRoot.pendingReorderTransportUrl = addonCard.transportUrl;
                            addonsPageRoot.pendingReorderName = addonCard.name;
                            AddonsController.moveAddonDown(addonCard.index);
                        }
                    }

                    Keys.onReturnPressed: AddonsController.openDetails(addonCard.transportUrl)
                    Keys.onEnterPressed: AddonsController.openDetails(addonCard.transportUrl)
                    Keys.onSpacePressed: AddonsController.openDetails(addonCard.transportUrl)
                    Keys.onPressed: event => {
                        if ((event.key === Qt.Key_Up || event.key === Qt.Key_Down) && (event.modifiers
                                                                                       & Qt.ControlModifier) !== 0) {
                            if (event.key === Qt.Key_Up) {
                                addonCard.moveUp();
                            } else {
                                addonCard.moveDown();
                            }
                            event.accepted = true;
                        }
                    }

                    MouseArea {
                        id: cardMouseArea

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            addonCard.forceActiveFocus();
                            AddonsController.openDetails(addonCard.transportUrl);
                        }
                    }

                    RowLayout {
                        id: cardRow

                        anchors.fill: parent
                        anchors.margins: Theme.spaceLg
                        spacing: Theme.spaceLg

                        // Addon logo
                        Rectangle {
                            Layout.preferredWidth: 56
                            Layout.preferredHeight: 56
                            Layout.alignment: Qt.AlignTop
                            radius: Theme.radiusMd
                            color: Theme.controlBackground
                            border.color: Theme.border
                            border.width: Theme.borderWidth
                            clip: true

                            Image {
                                id: addonLogoImage

                                anchors.fill: parent
                                anchors.margins: 6
                                source: addonCard.logoSource
                                fillMode: Image.PreserveAspectFit
                                asynchronous: true
                                cache: true
                                mipmap: false
                                sourceSize.width: ThemeHelper.cappedLogicalSize(44, Screen.devicePixelRatio, 128)
                                sourceSize.height: ThemeHelper.cappedLogicalSize(44, Screen.devicePixelRatio, 128)
                            }

                            AppIcon {
                                anchors.centerIn: parent
                                iconName: "addons"
                                iconSize: 26
                                tintColor: Theme.textMuted
                                visible: addonLogoImage.status !== Image.Ready
                            }
                        }

                        // Name, version, types, description
                        ColumnLayout {
                            Layout.fillWidth: true
                            Layout.alignment: Qt.AlignVCenter
                            spacing: Theme.spaceXxs

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Theme.spaceSm

                                Text {
                                    text: addonCard.name
                                    textFormat: Text.PlainText
                                    color: Theme.textPrimary
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontH2
                                    font.weight: Font.Bold
                                    elide: Text.ElideRight
                                    Layout.maximumWidth: 360
                                }

                                Rectangle {
                                    visible: addonCard.version.length > 0
                                    implicitWidth: versionLabel.implicitWidth + Theme.spaceSm * 2
                                    implicitHeight: 22
                                    radius: Theme.radiusSm
                                    color: Theme.controlBackground
                                    border.color: Theme.border
                                    border.width: Theme.borderWidth

                                    Text {
                                        id: versionLabel

                                        anchors.centerIn: parent
                                        text: addonCard.version
                                        textFormat: Text.PlainText
                                        color: Theme.textSecondary
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                        font.weight: Font.Medium
                                    }
                                }

                                Rectangle {
                                    visible: addonCard.official
                                    implicitWidth: officialBadgeText.implicitWidth + Theme.spaceSm * 2
                                    implicitHeight: 22
                                    radius: Theme.radiusSm
                                    color: Theme.accentSoft

                                    Text {
                                        id: officialBadgeText

                                        anchors.centerIn: parent
                                        text: qsTr("Official")
                                        color: Theme.accentHover
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                        font.weight: Font.DemiBold
                                    }
                                }

                                Item {
                                    Layout.fillWidth: true
                                }
                            }

                            Text {
                                Layout.fillWidth: true
                                text: addonCard.typesLabel
                                textFormat: Text.PlainText
                                color: Theme.textSecondary
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontCaption
                                font.weight: Font.Medium
                                elide: Text.ElideRight
                            }

                            Text {
                                Layout.fillWidth: true
                                visible: addonCard.description.length > 0
                                text: addonCard.description
                                textFormat: Text.PlainText
                                color: Theme.textMuted
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontBody
                                wrapMode: Text.WordWrap
                                maximumLineCount: 2
                                elide: Text.ElideRight
                            }
                        }

                        // Action buttons
                        RowLayout {
                            Layout.alignment: Qt.AlignVCenter
                            spacing: Theme.spaceSm

                            AppIconButton {
                                visible: AddonsController.canReorder
                                enabled: addonCard.index > 0
                                iconName: "chevron-up"
                                iconSize: 16
                                buttonSize: 34
                                tooltipText: qsTr("Move up")
                                accessibleName: qsTr("Move %1 up").arg(addonCard.name)
                                onClicked: addonCard.moveUp()
                            }

                            AppIconButton {
                                visible: AddonsController.canReorder
                                enabled: addonCard.index + 1 < AddonsController.itemsModel.count
                                iconName: "chevron-down"
                                iconSize: 16
                                buttonSize: 34
                                tooltipText: qsTr("Move down")
                                accessibleName: qsTr("Move %1 down").arg(addonCard.name)
                                onClicked: addonCard.moveDown()
                            }

                            AppIconButton {
                                visible: addonCard.configurable
                                iconName: "settings"
                                iconSize: 18
                                buttonSize: 38
                                iconColor: Theme.textOnAccent
                                fillColor: Theme.success
                                hoverColor: "#28c973"
                                pressedColor: "#1d9956"
                                tooltipText: qsTr("Configure")
                                accessibleName: qsTr("Configure %1").arg(addonCard.name)
                                onClicked: AddonsController.configureAddon(addonCard.configurationUrl)
                            }

                            AppButton {
                                variant: addonCard.isInstalled ? "secondary" : "primary"
                                enabled: (!addonCard.isInstalled && addonCard.configurationRequired) || (
                                             AddonsController.canMutateAddons && (!addonCard.isInstalled ||
                                                                                  !addonCard.protectedAddon))
                                Accessible.name: addonCard.isInstalled ? qsTr("Uninstall %1").arg(addonCard.name) : (
                                                                             addonCard.configurationRequired ? qsTr(
                                                                                                                   "Configure %1").arg(
                                                                                                                   addonCard.name) :
                                                                                                               qsTr("Install %1").arg(
                                                                                                                   addonCard.name))
                                text: {
                                    if (addonCard.isInstalled) {
                                        return qsTr("Uninstall");
                                    }
                                    if (addonCard.configurationRequired) {
                                        return qsTr("Configure");
                                    }
                                    return qsTr("Install");
                                }
                                onClicked: {
                                    if (addonCard.isInstalled) {
                                        AddonsController.uninstallAddon(addonCard.transportUrl);
                                    } else if (addonCard.configurationRequired) {
                                        AddonsController.configureAddon(addonCard.configurationUrl);
                                    } else {
                                        AddonsController.installAddon(addonCard.transportUrl);
                                    }
                                }
                            }

                            AppIconButton {
                                iconName: "share"
                                iconSize: 18
                                buttonSize: 38
                                tooltipText: qsTr("Share addon")
                                accessibleName: qsTr("Share %1").arg(addonCard.name)
                                onClicked: {
                                    addonShareDialog.shareUrl = addonCard.transportUrl;
                                    addonShareDialog.titleText = qsTr("Share %1").arg(addonCard.name);
                                    addonShareDialog.open();
                                }
                            }
                        }
                    }
                }
            }

            // Empty / loading placeholder
            ColumnLayout {
                anchors.centerIn: parent
                visible: addonsListView.count === 0
                spacing: Theme.spaceMd

                AppIcon {
                    Layout.alignment: Qt.AlignHCenter
                    iconName: "addons-outline"
                    iconSize: 48
                    tintColor: Theme.textMuted
                }

                Text {
                    Layout.alignment: Qt.AlignHCenter
                    text: (AddonsController.activeSource === "Community" && AddonsController.communityLoading) ? qsTr(
                                                                                                                     "Loading community addons...") :
                                                                                                                 qsTr("No addons found")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontH2
                    font.weight: Font.DemiBold
                }

                Text {
                    Layout.alignment: Qt.AlignHCenter
                    visible: AddonsController.searchQuery.length > 0
                    text: qsTr("Try clearing your search or switching filters.")
                    color: Theme.textMuted
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }
            }
        }
    }

    ShareDialog {
        id: addonShareDialog

        useCustomHandlers: true
        onCopyRequested: addonShareDialog.copySucceeded = AddonsController.shareAddon(addonShareDialog.shareUrl)
        onSocialShareRequested: platform => AddonsController.shareSocial(platform, addonShareDialog.shareUrl)
    }
}
