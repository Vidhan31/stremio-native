pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

// Self-contained customization surface (group selector, search, sync error,
// reorder / rename / visibility list). Intentionally not tied to a dialog
// so future settings screens can embed it directly.
ColumnLayout {
    id: paneRoot

    property string editingKey: ""
    property string pendingMoveKey: ""
    property string pendingMoveName: ""
    property string lastSyncedSearch: ContentSettingsController.searchQuery

    Component.onCompleted: {
        // The controller's query survives the pane (it is only cleared on
        // profile reset), and the model is already filtered by it: seed
        // the field from it so the restored text matches the list.
        paneRoot.lastSyncedSearch = ContentSettingsController.searchQuery;
        searchField.text = ContentSettingsController.searchQuery;
    }

    readonly property bool signedOut: !ContentSettingsController.authenticated
    readonly property bool notEntitled: ContentSettingsController.authenticated &&
                                        !ContentSettingsController.canCustomize
    readonly property bool groupEmpty: ContentSettingsController.canCustomize
                                       && ContentSettingsController.itemsModel.count === 0
    readonly property bool showStatePanel: paneRoot.signedOut || paneRoot.notEntitled || paneRoot.groupEmpty

    readonly property string stateTitle: {
        if (paneRoot.signedOut) {
            return qsTr("Sign in required");
        }
        if (paneRoot.notEntitled) {
            return qsTr("Not enabled for this account");
        }
        return ContentSettingsController.searchQuery.length > 0 ? qsTr("No matches") : qsTr("Nothing to customize yet");
    }

    readonly property string stateMessage: {
        if (paneRoot.signedOut) {
            return qsTr("Catalog customization requires a Stremio account so your layout syncs across your devices.");
        }
        if (paneRoot.notEntitled) {
            return qsTr(
                        "Catalog customization is not enabled for this account yet. Your catalogs will keep their default order.");
        }
        if (ContentSettingsController.searchQuery.length > 0) {
            return qsTr("No items match your search.");
        }
        if (ContentSettingsController.activeGroup === "Streams") {
            return qsTr("Install addons that provide streams to customize stream order.");
        }
        if (ContentSettingsController.activeGroup === "Search") {
            return qsTr("Install addons with searchable catalogs to customize search results.");
        }
        return qsTr("Install addons with Board catalogs to customize your home screen.");
    }

    function focusSearchField(): void {
        searchField.forceInputFocus();
    }

    spacing: Theme.spaceLg

    Connections {
        target: ContentSettingsController

        function onSearchQueryChanged(): void {
            if (ContentSettingsController.searchQuery !== paneRoot.lastSyncedSearch) {
                paneRoot.lastSyncedSearch = ContentSettingsController.searchQuery;
                searchField.text = ContentSettingsController.searchQuery;
            }
        }

        function onActiveGroupChanged(): void {
            paneRoot.editingKey = "";
        }

        function onStateChanged(): void {
            // A move that does not land (rejected or already in place)
            // must not leave the follow-focus pending forever.
            pendingMoveClearTimer.restart();
        }
    }

    Timer {
        id: pendingMoveClearTimer

        interval: 1000
        repeat: false
        onTriggered: paneRoot.pendingMoveKey = ""
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.spaceMd

        AppChip {
            text: qsTr("Board %1/%2").arg(ContentSettingsController.boardVisibleCount).arg(
                      ContentSettingsController.boardCount)
            selected: ContentSettingsController.activeGroup === "Board"
            selectionControl: true
            onClicked: ContentSettingsController.setActiveGroup("Board")
        }

        AppChip {
            text: qsTr("Search %1/%2").arg(ContentSettingsController.searchVisibleCount).arg(
                      ContentSettingsController.searchCount)
            selected: ContentSettingsController.activeGroup === "Search"
            selectionControl: true
            onClicked: ContentSettingsController.setActiveGroup("Search")
        }

        AppChip {
            text: qsTr("Streams %1/%2").arg(ContentSettingsController.streamsVisibleCount).arg(
                      ContentSettingsController.streamsCount)
            selected: ContentSettingsController.activeGroup === "Streams"
            selectionControl: true
            onClicked: ContentSettingsController.setActiveGroup("Streams")
        }

        Item {
            Layout.fillWidth: true
        }

        AppTextField {
            id: searchField

            Layout.preferredWidth: 240
            leadingIcon: "search"
            clearable: true
            searchEdit: true
            placeholderText: qsTr("Search catalogs")
            onTextEditedByUser: value => {
                paneRoot.lastSyncedSearch = value;
                ContentSettingsController.setSearchQuery(value);
            }
        }
    }

    AppBanner {
        Layout.fillWidth: true
        message: ContentSettingsController.syncError
        severity: "error"
        primaryActionLabel: qsTr("Retry")
        secondaryActionLabel: qsTr("Dismiss")
        onPrimaryActionTriggered: ContentSettingsController.retrySync()
        onSecondaryActionTriggered: ContentSettingsController.dismissSyncError()
        onDismissed: ContentSettingsController.dismissSyncError()
    }

    Text {
        visible: ContentSettingsController.activeGroup === "Streams" && ContentSettingsController.canCustomize
        Layout.fillWidth: true
        text: qsTr(
                  "Hidden stream addons are excluded everywhere. Stream addon order applies in Addon Order mode; Ranked mode sorts by your ranking rules.")
        textFormat: Text.PlainText
        color: Theme.textMuted
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontCaption
        wrapMode: Text.WordWrap
    }

    ColumnLayout {
        visible: paneRoot.showStatePanel
        Layout.fillWidth: true
        Layout.fillHeight: true
        spacing: Theme.spaceMd

        AppIcon {
            Layout.alignment: Qt.AlignHCenter
            iconName: paneRoot.groupEmpty && !paneRoot.signedOut && !paneRoot.notEntitled ? "addons-outline" : "lock"
            iconSize: 40
            tintColor: Theme.textMuted
        }

        Text {
            Layout.alignment: Qt.AlignHCenter
            Layout.maximumWidth: 420
            horizontalAlignment: Text.AlignHCenter
            text: paneRoot.stateTitle
            textFormat: Text.PlainText
            color: Theme.textPrimary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontBody
            font.weight: Font.DemiBold
            wrapMode: Text.WordWrap
        }

        Text {
            Layout.alignment: Qt.AlignHCenter
            Layout.maximumWidth: 420
            horizontalAlignment: Text.AlignHCenter
            text: paneRoot.stateMessage
            textFormat: Text.PlainText
            color: Theme.textSecondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontCaption
            wrapMode: Text.WordWrap
        }
    }

    ListView {
        id: customizationList

        visible: !paneRoot.showStatePanel
        Layout.fillWidth: true
        Layout.fillHeight: true
        spacing: Theme.spaceSm
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        model: ContentSettingsController.itemsModel
        Accessible.name: qsTr("Catalog customization items")

        T.ScrollBar.vertical: AppScrollBar {}

        delegate: Rectangle {
            id: itemRow

            required property int index
            required property string key
            required property string group
            required property int position
            required property bool itemVisible
            required property string customTitle
            required property string defaultTitle
            required property string effectiveTitle
            required property string addonName
            required property string catalogType
            required property string catalogId
            required property string transportUrl
            required property bool canMoveUp
            required property bool canMoveDown
            required property bool hasCustomTitle

            readonly property bool editing: paneRoot.editingKey === itemRow.key
            readonly property bool dimmed: !itemRow.itemVisible

            function moveUp(): void {
                if (!itemRow.canMoveUp) {
                    return;
                }
                paneRoot.pendingMoveKey = itemRow.key;
                paneRoot.pendingMoveName = itemRow.effectiveTitle;
                ContentSettingsController.moveItemUp(itemRow.key);
            }

            function moveDown(): void {
                if (!itemRow.canMoveDown) {
                    return;
                }
                paneRoot.pendingMoveKey = itemRow.key;
                paneRoot.pendingMoveName = itemRow.effectiveTitle;
                ContentSettingsController.moveItemDown(itemRow.key);
            }

            function saveEdit(): void {
                ContentSettingsController.setItemTitle(itemRow.key, renameField.text);
                paneRoot.editingKey = "";
            }

            function cancelEdit(): void {
                paneRoot.editingKey = "";
            }

            width: customizationList.width
            implicitHeight: rowLayout.implicitHeight + Theme.spaceMd * 2
            radius: Theme.radiusMd
            color: itemRow.dimmed ? Theme.controlBackground : Theme.surface
            border.color: itemRow.activeFocus ? Theme.focusRingColor : Theme.borderSubtle
            border.width: itemRow.activeFocus ? Theme.focusRingWidth : Theme.borderWidth
            focus: true
            activeFocusOnTab: true
            Accessible.role: Accessible.ListItem
            Accessible.name: itemRow.effectiveTitle
            Accessible.description: itemRow.addonName + (itemRow.catalogType.length > 0 ? ", " + itemRow.catalogType :
                                                                                          "")

            onEditingChanged: {
                if (itemRow.editing) {
                    renameField.text = itemRow.customTitle;
                    renameField.forceInputFocus();
                    renameField.textInputItem.selectAll();
                }
            }

            onIndexChanged: {
                // Follow the moved row so keyboard focus and scroll stay
                // with the item instead of the numeric slot it left.
                if (paneRoot.pendingMoveKey.length > 0 && paneRoot.pendingMoveKey === itemRow.key) {
                    const movedName = paneRoot.pendingMoveName;
                    paneRoot.pendingMoveKey = "";
                    paneRoot.pendingMoveName = "";
                    customizationList.currentIndex = itemRow.index;
                    customizationList.positionViewAtIndex(itemRow.index, ListView.Contain);
                    itemRow.forceActiveFocus();
                    ThemeHelper.announce(itemRow, qsTr("Moved %1 to position %2 of %3").arg(movedName).arg(
                                             itemRow.index + 1).arg(customizationList.count), false);
                }
            }

            Keys.priority: Keys.BeforeItem

            Keys.onEscapePressed: event => {
                if (itemRow.editing) {
                    itemRow.cancelEdit();
                    event.accepted = true;
                }
            }

            Keys.onPressed: event => {
                if ((event.key === Qt.Key_Up || event.key === Qt.Key_Down) && (event.modifiers & Qt.ControlModifier)
                        !== 0) {
                    if (event.key === Qt.Key_Up) {
                        itemRow.moveUp();
                    } else {
                        itemRow.moveDown();
                    }
                    event.accepted = true;
                }
            }

            MouseArea {
                anchors.fill: parent
                onClicked: {
                    customizationList.currentIndex = itemRow.index;
                    itemRow.forceActiveFocus();
                }
            }

            RowLayout {
                id: rowLayout

                anchors.fill: parent
                anchors.margins: Theme.spaceMd
                spacing: Theme.spaceMd

                ColumnLayout {
                    spacing: Theme.spaceXxs
                    Layout.alignment: Qt.AlignVCenter

                    AppIconButton {
                        iconName: "chevron-up"
                        iconSize: 16
                        buttonSize: 36
                        enabled: ContentSettingsController.canCustomize && itemRow.canMoveUp
                        tooltipText: qsTr("Move %1 up").arg(itemRow.effectiveTitle)
                        accessibleName: qsTr("Move %1 up").arg(itemRow.effectiveTitle)
                        onClicked: itemRow.moveUp()
                    }

                    AppIconButton {
                        iconName: "chevron-down"
                        iconSize: 16
                        buttonSize: 36
                        enabled: ContentSettingsController.canCustomize && itemRow.canMoveDown
                        tooltipText: qsTr("Move %1 down").arg(itemRow.effectiveTitle)
                        accessibleName: qsTr("Move %1 down").arg(itemRow.effectiveTitle)
                        onClicked: itemRow.moveDown()
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceXs

                    ColumnLayout {
                        visible: !itemRow.editing
                        Layout.fillWidth: true
                        spacing: Theme.spaceXxs

                        Text {
                            Layout.fillWidth: true
                            text: itemRow.effectiveTitle
                            textFormat: Text.PlainText
                            color: itemRow.dimmed ? Theme.textMuted : Theme.textPrimary
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontBody
                            font.weight: Font.DemiBold
                            elide: Text.ElideRight
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.spaceSm

                            Text {
                                text: itemRow.addonName
                                textFormat: Text.PlainText
                                color: Theme.textMuted
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontCaption
                                elide: Text.ElideRight
                            }

                            Rectangle {
                                visible: itemRow.catalogType.length > 0
                                implicitWidth: catalogTypeText.implicitWidth + Theme.spaceSm * 2
                                implicitHeight: 20
                                radius: Theme.radiusSm
                                color: Theme.controlBackground
                                border.color: Theme.borderSubtle
                                border.width: Theme.borderWidth

                                Text {
                                    id: catalogTypeText

                                    anchors.centerIn: parent
                                    text: itemRow.catalogType
                                    textFormat: Text.PlainText
                                    color: Theme.textSecondary
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontMicro
                                    font.weight: Font.Medium
                                }
                            }

                            Text {
                                visible: itemRow.hasCustomTitle
                                text: qsTr("Default: %1").arg(itemRow.defaultTitle)
                                textFormat: Text.PlainText
                                color: Theme.textMuted
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontCaption
                                elide: Text.ElideRight
                            }
                        }
                    }

                    RowLayout {
                        visible: itemRow.editing
                        Layout.fillWidth: true
                        spacing: Theme.spaceSm

                        AppTextField {
                            id: renameField

                            Layout.fillWidth: true
                            placeholderText: itemRow.defaultTitle
                            Accessible.name: qsTr("Custom title for %1").arg(itemRow.effectiveTitle)
                            onSubmitted: itemRow.saveEdit()
                        }

                        AppButton {
                            variant: "primary"
                            text: qsTr("Save")
                            implicitHeight: 36
                            Accessible.defaultButton: true
                            onClicked: itemRow.saveEdit()
                        }

                        AppButton {
                            variant: "ghost"
                            text: qsTr("Cancel")
                            implicitHeight: 36
                            onClicked: itemRow.cancelEdit()
                        }

                        AppButton {
                            visible: itemRow.hasCustomTitle
                            variant: "ghost"
                            text: qsTr("Reset")
                            implicitHeight: 36
                            onClicked: {
                                ContentSettingsController.resetItemTitle(itemRow.key);
                                paneRoot.editingKey = "";
                            }
                        }
                    }
                }

                AppButton {
                    visible: !itemRow.editing && ContentSettingsController.canCustomize
                    variant: "ghost"
                    text: qsTr("Rename")
                    implicitHeight: 36
                    Layout.alignment: Qt.AlignVCenter
                    onClicked: paneRoot.editingKey = itemRow.key
                }

                AppCheckBox {
                    checked: itemRow.itemVisible
                    enabled: ContentSettingsController.canCustomize
                    Layout.alignment: Qt.AlignVCenter
                    Accessible.name: qsTr("Visible: %1").arg(itemRow.effectiveTitle)
                    onToggled: ContentSettingsController.setItemVisible(itemRow.key, checked)
                }
            }
        }
    }
}
