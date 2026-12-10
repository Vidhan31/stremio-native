pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.Popup {
    id: addonDetailsDialogRoot

    modal: true
    focus: true
    anchors.centerIn: T.Overlay.overlay
    width: Math.min(540, parent ? parent.width - Theme.spaceXl * 2 : 540)
    height: Math.min(contentItem.implicitHeight + padding * 2, parent ? parent.height - Theme.spaceXl * 2 : contentItem.implicitHeight
                                                                        + padding * 2)
    padding: Theme.spaceXl
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

    property Item previouslyFocusedItem: null

    function capturePreviousFocus(): void {
        const focused = Window.window.activeFocusItem;
        addonDetailsDialogRoot.previouslyFocusedItem = (focused !== null && focused !== addonDetailsDialogRoot
                                                        && focused !== addonDetailsDialogRoot.contentItem) ? focused :
                                                                                                             null;
    }

    // Forward Tab from the manifest input goes to the visible Clear
    // button when the field has text, then to the first enabled action
    // (Load, then Install), or Close when both are disabled, instead of
    // relying on the implicit focus chain. An empty field goes straight
    // to Close, since Clear is not visible then.
    function updateManifestInputTab(): void {
        const nextAction = loadManifestButton.enabled ? loadManifestButton : (installManifestButton.enabled
                                                                              ? installManifestButton :
                                                                                closeAddonButton);
        manifestUrlField.setInputKeyNavigationTab(manifestUrlField.text.length > 0 ? manifestUrlField.clearButtonItem :
                                                                                     nextAction);
        manifestUrlField.clearButtonItem.KeyNavigation.tab = nextAction;
        manifestUrlField.clearButtonItem.KeyNavigation.backtab = manifestUrlField.textInputItem;
    }

    function restorePreviousFocus(): void {
        if (addonDetailsDialogRoot.previouslyFocusedItem !== null) {
            addonDetailsDialogRoot.previouslyFocusedItem.forceActiveFocus();
            addonDetailsDialogRoot.previouslyFocusedItem = null;
        }
    }

    Component.onCompleted: addonDetailsDialogRoot.updateManifestInputTab()

    onOpened: {
        addonDetailsDialogRoot.capturePreviousFocus();
        if (AddonsController.addMode) {
            manifestUrlField.clearInput();
            addonDetailsDialogRoot.updateManifestInputTab();
            manifestUrlField.forceInputFocus();
        } else if (AddonsController.detailsHasAddon) {
            primaryActionButton.forceActiveFocus();
        }
    }

    onClosed: {
        addonDetailsDialogRoot.restorePreviousFocus();
        if (AddonsController.detailsOpen) {
            AddonsController.closeDetails();
        }
    }

    Connections {
        target: AddonsController

        function onDetailsChanged(): void {
            // detailsLoading toggles the Load button's enabled state.
            addonDetailsDialogRoot.updateManifestInputTab();
            if (AddonsController.detailsOpen && !addonDetailsDialogRoot.opened) {
                addonDetailsDialogRoot.open();
            } else if (!AddonsController.detailsOpen && addonDetailsDialogRoot.opened) {
                addonDetailsDialogRoot.close();
            }
        }
    }

    background: Rectangle {
        radius: Theme.radiusLg
        color: Theme.modalBackground
        border.color: Theme.borderStrong
        border.width: Theme.borderWidth
    }

    contentItem: ColumnLayout {
        spacing: Theme.spaceLg

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spaceMd

            Text {
                Layout.fillWidth: true
                text: AddonsController.addMode ? qsTr("Add Addon") : qsTr("Addon Details")
                color: Theme.textPrimary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontH2
                font.weight: Font.Bold
            }

            AppIconButton {
                id: closeAddonButton

                iconName: "close"
                iconSize: 16
                buttonSize: 32
                tooltipText: qsTr("Close")
                KeyNavigation.backtab: AddonsController.addMode ? (installManifestButton.enabled
                                                                   ? installManifestButton :
                                                                     manifestUrlField.textInputItem) :
                                                                  primaryActionButton
                onClicked: addonDetailsDialogRoot.close()
            }
        }

        // Manifest URL entry when opened via "+ Add addon"
        RowLayout {
            visible: AddonsController.addMode
            Layout.fillWidth: true
            spacing: Theme.spaceSm

            AppTextField {
                id: manifestUrlField

                Layout.fillWidth: true
                label: qsTr("Manifest URL")
                leadingIcon: "link"
                clearable: true
                placeholderText: qsTr("https://example.com/manifest.json or stremio://...")
                onTextChanged: addonDetailsDialogRoot.updateManifestInputTab()
                onSubmitted: AddonsController.previewManifestUrl(manifestUrlField.text)
            }

            AppButton {
                id: loadManifestButton

                variant: "secondary"
                text: qsTr("Load")
                KeyNavigation.backtab: manifestUrlField.text.length > 0 ? manifestUrlField.clearButtonItem :
                                                                          manifestUrlField.textInputItem
                KeyNavigation.tab: installManifestButton.enabled ? installManifestButton : closeAddonButton
                enabled: manifestUrlField.text.length > 0 && !AddonsController.detailsLoading
                onClicked: AddonsController.previewManifestUrl(manifestUrlField.text)
            }

            AppButton {
                id: installManifestButton

                variant: "primary"
                text: qsTr("Install")
                Accessible.defaultButton: true
                KeyNavigation.tab: closeAddonButton
                enabled: manifestUrlField.text.length > 0 && AddonsController.canMutateAddons
                onClicked: {
                    AddonsController.installAddon(manifestUrlField.text);
                    addonDetailsDialogRoot.close();
                }
            }
        }

        // Loading indicator
        Text {
            visible: AddonsController.detailsLoading
            Layout.fillWidth: true
            text: qsTr("Loading addon manifest...")
            color: Theme.textSecondary
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontBody
        }

        // Error message
        Text {
            visible: AddonsController.detailsError.length > 0
            Layout.fillWidth: true
            text: AddonsController.detailsError
            color: Theme.danger
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontBody
            wrapMode: Text.WordWrap
        }

        // Addon details preview
        Flickable {
            visible: AddonsController.detailsHasAddon
            Layout.fillWidth: true
            Layout.fillHeight: true
            implicitHeight: Math.min(detailsContent.implicitHeight, 300)
            contentHeight: detailsContent.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds

            ColumnLayout {
                id: detailsContent

                width: parent.width
                spacing: Theme.spaceMd

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceLg

                    Rectangle {
                        Layout.preferredWidth: 64
                        Layout.preferredHeight: 64
                        radius: Theme.radiusMd
                        color: Theme.controlBackground
                        border.color: Theme.border
                        border.width: Theme.borderWidth
                        clip: true

                        Image {
                            id: detailsLogoImage

                            anchors.fill: parent
                            anchors.margins: 6
                            source: AddonsController.detailsLogoSource
                            fillMode: Image.PreserveAspectFit
                            asynchronous: true
                            cache: true
                            mipmap: false
                            sourceSize.width: ThemeHelper.cappedLogicalSize(52, Screen.devicePixelRatio, 128)
                            sourceSize.height: ThemeHelper.cappedLogicalSize(52, Screen.devicePixelRatio, 128)
                        }

                        AppIcon {
                            anchors.centerIn: parent
                            iconName: "addons"
                            iconSize: 28
                            tintColor: Theme.textMuted
                            visible: detailsLogoImage.status !== Image.Ready
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spaceXxs

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.spaceSm

                            Text {
                                text: AddonsController.detailsName
                                textFormat: Text.PlainText
                                color: Theme.textPrimary
                                font.family: Theme.fontFamily
                                font.pixelSize: Theme.fontH2
                                font.weight: Font.Bold
                                elide: Text.ElideRight
                                Layout.maximumWidth: 300
                            }

                            Rectangle {
                                visible: AddonsController.detailsVersion.length > 0
                                implicitWidth: detailsVersionText.implicitWidth + Theme.spaceSm * 2
                                implicitHeight: 22
                                radius: Theme.radiusSm
                                color: Theme.controlBackground
                                border.color: Theme.border
                                border.width: Theme.borderWidth

                                Text {
                                    id: detailsVersionText

                                    anchors.centerIn: parent
                                    text: AddonsController.detailsVersion
                                    textFormat: Text.PlainText
                                    color: Theme.textSecondary
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontMicro
                                    font.weight: Font.Medium
                                }
                            }
                        }

                        Text {
                            Layout.fillWidth: true
                            text: AddonsController.detailsTypesLabel
                            textFormat: Text.PlainText
                            color: Theme.textSecondary
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontCaption
                            elide: Text.ElideRight
                        }
                    }
                }

                Text {
                    Layout.fillWidth: true
                    visible: AddonsController.detailsDescription.length > 0
                    text: AddonsController.detailsDescription
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                    wrapMode: Text.WordWrap
                }

                Rectangle {
                    visible: AddonsController.detailsConfigurationRequired
                    Layout.fillWidth: true
                    implicitHeight: configNoticeText.implicitHeight + Theme.spaceSm * 2
                    radius: Theme.radiusSm
                    color: Theme.surface
                    border.color: Theme.warning
                    border.width: Theme.borderWidth

                    Text {
                        id: configNoticeText

                        anchors.fill: parent
                        anchors.margins: Theme.spaceSm
                        text: qsTr("This addon requires configuration before use.")
                        color: Theme.warning
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontCaption
                        wrapMode: Text.WordWrap
                    }
                }
            }
        }

        Text {
            visible: AddonsController.detailsHasAddon && !AddonsController.canMutateAddons &&
                     !AddonsController.detailsConfigurationRequired
            Layout.fillWidth: true
            text: AddonsController.addonsLocked ? qsTr("Add-ons are locked for this profile.") : qsTr(
                                                      "This profile cannot manage add-ons.")
            color: Theme.warning
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontCaption
            wrapMode: Text.WordWrap
        }

        RowLayout {
            visible: AddonsController.detailsHasAddon
            Layout.fillWidth: true
            spacing: Theme.spaceMd

            AppButton {
                visible: AddonsController.detailsConfigurable
                variant: "secondary"
                iconName: "settings"
                text: qsTr("Configure")
                onClicked: AddonsController.configureAddon(AddonsController.detailsConfigurationUrl)
            }

            Item {
                Layout.fillWidth: true
            }

            AppButton {
                id: primaryActionButton

                variant: AddonsController.detailsIsInstalled ? "danger" : "primary"
                Accessible.defaultButton: true
                KeyNavigation.tab: closeAddonButton
                enabled: (AddonsController.detailsConfigurationRequired && !AddonsController.detailsIsInstalled) || (
                             AddonsController.canMutateAddons && (!AddonsController.detailsIsInstalled ||
                                                                  !AddonsController.detailsProtectedAddon))
                text: AddonsController.detailsIsInstalled ? qsTr("Uninstall") : (
                                                                AddonsController.detailsConfigurationRequired ? qsTr(
                                                                                                                    "Configure") :
                                                                                                                qsTr("Install"))
                onClicked: {
                    if (AddonsController.detailsIsInstalled) {
                        AddonsController.uninstallAddon(AddonsController.detailsTransportUrl);
                    } else if (AddonsController.detailsConfigurationRequired) {
                        AddonsController.configureAddon(AddonsController.detailsConfigurationUrl);
                    } else {
                        AddonsController.installAddon(AddonsController.detailsTransportUrl);
                    }
                }
            }
        }
    }
}
