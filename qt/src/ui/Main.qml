pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.ApplicationWindow {
    id: window

    readonly property bool startupPending: !BridgeClient.sessionReady || !AuthController.authReady
    readonly property bool workspaceActive: !startupPending && (AuthController.authenticated || AuthController.guest)
    // The cloud profile picker only ever shows for a signed-in account:
    // never for guests or while unauthenticated on the auth page.
    readonly property bool profilePickerActive: ProfilePickerController.open && AuthController.authenticated
    readonly property bool inPlayerRoute: workspaceActive && NavigationState.showPlayer
    readonly property bool inDetailsRoute: workspaceActive && !inPlayerRoute && NavigationState.showDetails

    // No real playback is integrated yet (PlayerPlaceholderPage), so the
    // playback-active flag stays false; wire it to actual playback state
    // when libmpv playback lands, not to the player route.

    Connections {
        target: ProfilePickerController

        function onStateChanged(): void {
            if (ProfilePickerController.locked) {
                addonDetailsDialog.close();
                ContentSettingsController.close();
            }
        }
    }

    readonly property bool inUnportedTab: workspaceActive && !NavigationState.showDetails &&
                                          !NavigationState.showPlayer && NavigationState.activeTab
                                          !== NavigationState.BoardTab && NavigationState.activeTab
                                          !== NavigationState.DiscoverTab && NavigationState.activeTab
                                          !== NavigationState.LibraryTab && NavigationState.activeTab
                                          !== NavigationState.AddonsTab && NavigationState.activeTab
                                          !== NavigationState.CalendarTab && NavigationState.activeTab
                                          !== NavigationState.SearchTab && NavigationState.activeTab
                                          !== NavigationState.SettingsTab

    readonly property string unportedTabTitle: qsTr("Coming Soon")

    readonly property string unportedTabIcon: "discover-outline"

    width: 1280
    height: 800
    minimumWidth: 920
    minimumHeight: 620
    visible: true
    color: Theme.background
    title: qsTr("Stremio")

    // RTL mirroring for the whole shell (no-op under LTR)
    contentItem.LayoutMirroring.enabled: ThemeHelper.systemRightToLeft
    contentItem.LayoutMirroring.childrenInherit: true

    Shortcut {
        sequences: [StandardKey.Find]
        enabled: window.workspaceActive && !window.inDetailsRoute && !window.inPlayerRoute &&
                 !window.profilePickerActive && !addonDetailsDialog.opened && !ContentSettingsController.dialogOpen
        onActivated: topBar.focusSearch()
    }

    Shortcut {
        sequences: ["Alt+Left"]
        enabled: window.workspaceActive && !window.profilePickerActive && !addonDetailsDialog.opened &&
                 !ContentSettingsController.dialogOpen
        onActivated: NavigationState.back()
    }

    Shortcut {
        sequences: ["Alt+Right"]
        enabled: window.workspaceActive && !window.profilePickerActive && !addonDetailsDialog.opened &&
                 !ContentSettingsController.dialogOpen
        onActivated: NavigationState.forward()
    }

    Component.onCompleted: {
        BridgeClient.startSession();
    }

    onClosing: Qt.quit()

    onActiveChanged: {
        if (window.active && BridgeClient.sessionReady) {
            BridgeClient.dispatchFocusSync();
        }
    }

    Connections {
        target: BridgeClient

        function onSessionStateChanged(): void {
            if (BridgeClient.sessionReady && window.active) {
                BridgeClient.dispatchFocusSync();
            }
        }
    }

    // Instantiated only while startup is pending so its bindings and
    // connections cost nothing once the session is up.
    Loader {
        anchors.fill: parent
        active: window.startupPending
        enabled: !window.profilePickerActive

        sourceComponent: Component {
            StartupSplashPage {
                objectName: "startupSplashPage"
                anchors.fill: parent
                enabled: !window.profilePickerActive
            }
        }
    }

    AuthPage {
        objectName: "authPage"
        anchors.fill: parent
        visible: !window.startupPending && !AuthController.authenticated && !AuthController.guest
        enabled: !window.profilePickerActive
    }

    // Main authenticated shell (Board, Discover, Search, Details, unported tabs)
    RowLayout {
        objectName: "workspaceRow"
        anchors.fill: parent
        spacing: 0
        visible: window.workspaceActive && !window.inPlayerRoute
        enabled: !window.profilePickerActive

        NavRail {
            Layout.fillHeight: true
            visible: !window.inDetailsRoute
            activeFocusOnTab: true
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            TopBar {
                id: topBar

                Layout.fillWidth: true
                activeFocusOnTab: true
                showSearchBar: !window.inDetailsRoute
                isFullscreen: window.visibility === Window.FullScreen
                onFullscreenToggleRequested: {
                    window.visibility = (window.visibility === Window.FullScreen) ? Window.Windowed : Window.FullScreen;
                }
                onQuitRequested: window.close()
            }

            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true

                BoardPage {
                    anchors.fill: parent
                    visible: !window.inDetailsRoute && NavigationState.activeTab === NavigationState.BoardTab
                }

                DiscoverPage {
                    anchors.fill: parent
                    visible: !window.inDetailsRoute && NavigationState.activeTab === NavigationState.DiscoverTab
                }

                LibraryPage {
                    objectName: "libraryPage"
                    anchors.fill: parent
                    visible: !window.inDetailsRoute && NavigationState.activeTab === NavigationState.LibraryTab
                }

                AddonsPage {
                    objectName: "addonsPage"
                    anchors.fill: parent
                    visible: !window.inDetailsRoute && NavigationState.activeTab === NavigationState.AddonsTab
                }

                CalendarPage {
                    objectName: "calendarPage"
                    anchors.fill: parent
                    visible: !window.inDetailsRoute && NavigationState.activeTab === NavigationState.CalendarTab
                }

                SearchPage {
                    anchors.fill: parent
                    visible: !window.inDetailsRoute && NavigationState.activeTab === NavigationState.SearchTab
                }

                SettingsPage {
                    anchors.fill: parent
                    visible: window.workspaceActive && !window.inDetailsRoute && NavigationState.activeTab
                             === NavigationState.SettingsTab
                }

                PlaceholderTabPage {
                    anchors.fill: parent
                    visible: window.inUnportedTab
                    sectionTitle: window.unportedTabTitle
                    iconName: window.unportedTabIcon
                }

                DetailsPage {
                    anchors.fill: parent
                    visible: window.inDetailsRoute
                }
            }
        }
    }

    // Plain opaque #000000 player route outside scroll/blur/radius containers for Under-QML video
    PlayerPlaceholderPage {
        anchors.fill: parent
        visible: window.inPlayerRoute
        enabled: !window.profilePickerActive
    }

    // Post-login / in-session cloud profile switcher (opened from the
    // top bar, or automatically when signed in with multiple profiles)
    ProfilePickerView {
        anchors.fill: parent
        canDismiss: BridgeClient.sessionReady && AuthController.authenticated && !ProfilePickerController.locked
    }

    AddonDetailsDialog {
        id: addonDetailsDialog
    }

    // Catalog customization dialog: instantiated only while open so the
    // closed state costs no scene-graph resources.
    Loader {
        anchors.fill: parent
        active: ContentSettingsController.dialogOpen
        sourceComponent: Component {
            CatalogCustomizationDialog {}
        }
    }

    // Global error / status banner overlay
    Item {
        id: bannerOverlay

        anchors.fill: parent
        z: 100
        enabled: !window.profilePickerActive

        AppBanner {
            x: Theme.spaceXl
            y: Math.max(Theme.spaceXl, bannerOverlay.height - height - Theme.spaceXl)
            width: Math.max(0, bannerOverlay.width - Theme.spaceXl * 2)
            message: BridgeClient.globalError.length > 0 ? BridgeClient.globalError : AuthController.dataExportMessage
            severity: BridgeClient.globalError.length > 0 ? "error" : "info"
            onDismissed: {
                if (BridgeClient.globalError.length > 0) {
                    BridgeClient.clearGlobalError();
                } else {
                    AuthController.clearDataExportMessage();
                }
            }
        }
    }
}
