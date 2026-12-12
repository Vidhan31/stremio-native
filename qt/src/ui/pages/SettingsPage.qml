pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Stremio

Item {
    id: settingsPageRoot

    function refreshTextFields(): void {
        if (!httpsEndpointField.textInputItem.activeFocus) {
            httpsEndpointField.text = SettingsController.streamingHttpsEndpoint;
        }
        if (!transcodeProfileField.textInputItem.activeFocus) {
            transcodeProfileField.text = SettingsController.streamingTranscodeProfile;
        }
    }

    Component.onCompleted: settingsPageRoot.refreshTextFields()

    Connections {
        target: SettingsController

        function onSettingsChanged(): void {
            settingsPageRoot.refreshTextFields();
        }
    }

    Flickable {
        anchors.fill: parent
        anchors.margins: Theme.spaceLg
        contentHeight: settingsColumn.implicitHeight
        clip: true

        ColumnLayout {
            id: settingsColumn

            width: parent.width
            spacing: Theme.spaceLg

            Text {
                text: qsTr("Settings")
                color: Theme.textPrimary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontH1
                font.weight: Font.Bold
            }

            // Profile
            Text {
                text: qsTr("Profile")
                color: Theme.textPrimary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontH2
                font.weight: Font.Medium
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                Text {
                    Layout.fillWidth: true
                    text: qsTr("Interface language")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }

                AppComboBox {
                    model: SettingsController.interfaceLanguageOptions
                    currentIndex: Math.max(0, SettingsController.interfaceLanguageOptions.indexOf(
                                               SettingsController.interfaceLanguage))
                    Accessible.name: qsTr("Interface language")
                    onActivated: idx => {
                        if (idx >= 0 && idx < SettingsController.interfaceLanguageOptions.length) {
                            SettingsController.changeInterfaceLanguage(
                                        SettingsController.interfaceLanguageOptions[idx]);
                        }
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                Text {
                    Layout.fillWidth: true
                    text: qsTr("Subtitles language")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }

                AppComboBox {
                    model: SettingsController.interfaceLanguageOptions
                    currentIndex: Math.max(0, SettingsController.interfaceLanguageOptions.indexOf(
                                               SettingsController.subtitlesLanguage))
                    Accessible.name: qsTr("Subtitles language")
                    onActivated: idx => {
                        if (idx >= 0 && idx < SettingsController.interfaceLanguageOptions.length) {
                            SettingsController.changeSubtitlesLanguage(
                                        SettingsController.interfaceLanguageOptions[idx]);
                        }
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                Text {
                    Layout.fillWidth: true
                    text: qsTr("Audio language")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }

                AppComboBox {
                    model: SettingsController.interfaceLanguageOptions
                    currentIndex: Math.max(0, SettingsController.interfaceLanguageOptions.indexOf(
                                               SettingsController.audioLanguage))
                    Accessible.name: qsTr("Audio language")
                    onActivated: idx => {
                        if (idx >= 0 && idx < SettingsController.interfaceLanguageOptions.length) {
                            SettingsController.changeAudioLanguage(SettingsController.interfaceLanguageOptions[idx]);
                        }
                    }
                }
            }

            AppCheckBox {
                text: qsTr("Hardware acceleration")
                checked: SettingsController.hardwareAcceleration
                onToggled: SettingsController.setHardwareAcceleration(checked)
            }

            AppCheckBox {
                text: qsTr("Thumbnail previews")
                checked: SettingsController.thumbnailPreviewsEnabled
                onToggled: SettingsController.setThumbnailPreviews(checked)
            }

            AppCheckBox {
                text: qsTr("Binge watching")
                checked: SettingsController.bingeWatching
                onToggled: SettingsController.setBingeWatching(checked)
            }

            AppCheckBox {
                text: qsTr("Discord rich presence")
                checked: SettingsController.discordRpcEnabled
                onToggled: SettingsController.setDiscordRpcEnabled(checked)
            }

            AppCheckBox {
                text: qsTr("Hide spoilers")
                checked: SettingsController.hideSpoilers
                onToggled: SettingsController.setHideSpoilers(checked)
            }

            AppCheckBox {
                text: qsTr("Gamepad support")
                checked: SettingsController.gamepadSupport
                onToggled: SettingsController.setGamepadSupport(checked)
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                AppButton {
                    variant: "secondary"
                    text: SettingsController.traktAuthenticated ? qsTr("Disconnect Trakt") : qsTr("Connect Trakt")
                    onClicked: SettingsController.toggleTrakt()
                }

                AppButton {
                    variant: "secondary"
                    text: qsTr("Clear search history")
                    onClicked: SettingsController.clearSearchHistory()
                }

                AppButton {
                    variant: "secondary"
                    text: qsTr("Export data")
                    onClicked: SettingsController.exportData()
                }
            }

            Text {
                Layout.fillWidth: true
                visible: AuthController.dataExportMessage.length > 0
                text: AuthController.dataExportMessage
                color: Theme.textSecondary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontCaption
                wrapMode: Text.WordWrap
            }

            // Streaming server
            Text {
                text: qsTr("Streaming server")
                color: Theme.textPrimary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontH2
                font.weight: Font.Medium
            }

            Text {
                visible: SettingsController.serverVersion.length > 0
                text: qsTr("Server version %1").arg(SettingsController.serverVersion)
                color: Theme.textSecondary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontCaption
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                Text {
                    Layout.fillWidth: true
                    text: qsTr("Torrent profile")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }

                AppComboBox {
                    model: SettingsController.torrentProfileOptions
                    currentIndex: Math.max(0, SettingsController.torrentProfileOptions.indexOf(
                                               SettingsController.torrentProfile))
                    Accessible.name: qsTr("Torrent profile")
                    onActivated: idx => {
                        if (idx >= 0 && idx < SettingsController.torrentProfileOptions.length) {
                            SettingsController.changeTorrentProfile(SettingsController.torrentProfileOptions[idx]);
                        }
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                AppTextField {
                    id: httpsEndpointField

                    Layout.fillWidth: true
                    label: qsTr("Remote HTTPS endpoint")
                    placeholderText: qsTr("Disabled")
                    onSubmitted: SettingsController.changeStreamingHttpsEndpoint(text)
                }

                AppTextField {
                    id: transcodeProfileField

                    Layout.fillWidth: true
                    label: qsTr("Transcode profile")
                    placeholderText: qsTr("Disabled")
                    onSubmitted: SettingsController.changeStreamingTranscodeProfile(text)
                }
            }

            AppCheckBox {
                text: qsTr("Seeding")
                checked: SettingsController.seedingEnabled
                onToggled: SettingsController.setSeedingEnabled(checked)
            }

            AppCheckBox {
                text: qsTr("DHT")
                checked: SettingsController.dhtEnabled
                onToggled: SettingsController.setDhtEnabled(checked)
            }

            AppCheckBox {
                text: qsTr("PEX")
                checked: SettingsController.pexEnabled
                onToggled: SettingsController.setPexEnabled(checked)
            }

            AppCheckBox {
                text: qsTr("LSD")
                checked: SettingsController.lsdEnabled
                onToggled: SettingsController.setLsdEnabled(checked)
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                Text {
                    text: qsTr("Cache size: %1").arg(SettingsController.cacheSize)
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }

                AppTextField {
                    id: cacheSizeField

                    Layout.fillWidth: true
                    placeholderText: qsTr("Cache size in GB")
                }

                AppButton {
                    variant: "secondary"
                    text: qsTr("Apply")
                    onClicked: SettingsController.applyCacheSettingsText(cacheSizeField.text)
                }
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceSm

                Text {
                    text: qsTr("Server URLs")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }

                Repeater {
                    model: SettingsController.streamingServerUrls

                    delegate: RowLayout {
                        id: serverUrlRow

                        required property string modelData

                        Layout.fillWidth: true
                        spacing: Theme.spaceMd

                        Text {
                            Layout.fillWidth: true
                            text: serverUrlRow.modelData
                            color: Theme.textPrimary
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.fontBody
                            elide: Text.ElideMiddle
                        }

                        AppIconButton {
                            iconName: "close"
                            iconSize: 16
                            buttonSize: 34
                            tooltipText: qsTr("Remove server URL")
                            accessibleName: qsTr("Remove %1").arg(serverUrlRow.modelData)
                            enabled: SettingsController.streamingServerUrls.length > 1
                            onClicked: SettingsController.deleteStreamingServerUrl(serverUrlRow.modelData)
                        }
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceMd

                    AppTextField {
                        id: newServerUrlField

                        Layout.fillWidth: true
                        placeholderText: qsTr("https://server.example:11470")
                        onSubmitted: {
                            if (text.length > 0) {
                                SettingsController.addStreamingServerUrl(text);
                                text = "";
                            }
                        }
                    }

                    AppButton {
                        variant: "secondary"
                        text: qsTr("Add")
                        onClicked: {
                            if (newServerUrlField.text.length > 0) {
                                SettingsController.addStreamingServerUrl(newServerUrlField.text);
                                newServerUrlField.text = "";
                            }
                        }
                    }
                }
            }

            // Stream ranking defaults
            Text {
                text: qsTr("Stream ranking")
                color: Theme.textPrimary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontH2
                font.weight: Font.Medium
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                Text {
                    Layout.fillWidth: true
                    text: qsTr("Default ranking mode")
                    color: Theme.textSecondary
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontBody
                }

                AppComboBox {
                    model: SettingsController.rankingModeOptions
                    currentIndex: Math.max(0, SettingsController.rankingModeOptions.indexOf(
                                               SettingsController.rankingMode))
                    Accessible.name: qsTr("Default ranking mode")
                    onActivated: idx => {
                        if (idx >= 0 && idx < SettingsController.rankingModeOptions.length) {
                            SettingsController.setRankingMode(SettingsController.rankingModeOptions[idx]);
                        }
                    }
                }
            }

            AppCheckBox {
                text: qsTr("Show filtered streams")
                checked: SettingsController.showFilteredStreams
                onToggled: SettingsController.setShowFilteredStreams(checked)
            }

            // Catalog customization
            Text {
                text: qsTr("Catalogs & streams layout")
                color: Theme.textPrimary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontH2
                font.weight: Font.Medium
            }

            CatalogCustomizationPane {
                Layout.fillWidth: true
            }
        }
    }
}
