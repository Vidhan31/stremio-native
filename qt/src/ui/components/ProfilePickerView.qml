pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

Rectangle {
    id: profilePickerViewRoot

    property bool canDismiss: false
    property string mode: "pick" // "pick" | "pin" | "create" | "edit"
    property string pendingProfileId: ""
    property string pendingProfileName: ""
    property int pendingProfileAvatar: 0
    property bool pendingProfileHasPin: false
    property bool pendingProfileCanManageAddons: true
    property bool pendingProfileIsMaster: false
    property int createAvatarIndex: 0
    property int editAvatarIndex: 0
    property double activeManagerOperationId: 0
    property Item previouslyFocusedItem: null
    // Display colors for the upstream avatar presets (indices 0..7); the
    // presets themselves are server-defined, these only label the choices.
    readonly property list<string> avatarColors: ["#7b5bf5", "#e5484d", "#f5a623", "#22b365", "#3b82f6", "#ec5fa8",
        "#14b8a6", "#f5c518"]
    readonly property list<int> autoLockPresetValues: [0, 300000, 900000, 1800000, 3600000, 14400000]
    property bool lockAnnounced: false

    Connections {
        target: ProfilePickerController

        function onStateChanged(): void {
            if (ProfilePickerController.locked) {
                if (!profilePickerViewRoot.lockAnnounced) {
                    profilePickerViewRoot.lockAnnounced = true;
                    ThemeHelper.announce(profilePickerViewRoot, qsTr("Profile Locked"));
                }
            } else {
                profilePickerViewRoot.lockAnnounced = false;
            }
        }
    }

    // Combo labels (presets + optional custom entry) are computed in
    // ProfilePickerController from the same snapshot; the preset values
    // here only map indices back to timeouts.
    function autoLockCurrentIndex(): int {
        const presetIndex = profilePickerViewRoot.autoLockPresetValues.indexOf(
                  ProfilePickerController.profileLockTimeoutMs);
        return presetIndex >= 0 ? presetIndex : profilePickerViewRoot.autoLockPresetValues.length;
    }

    visible: ProfilePickerController.open && AuthController.authenticated
    color: Theme.scrim
    z: 90

    // Main disables the splash/auth/workspace/player/banner layers while
    // the picker is open, so the tab chain cannot escape behind the
    // scrim; capture runs before those bindings settle and restore is
    // deferred until they have re-enabled.
    onVisibleChanged: {
        if (visible) {
            profilePickerViewRoot.capturePreviousFocus();
            initialFocusTimer.restart();
        } else if (profilePickerViewRoot.previouslyFocusedItem !== null) {
            restoreFocusTimer.restart();
        }
    }

    function capturePreviousFocus(): void {
        const focused = Window.window.activeFocusItem;
        profilePickerViewRoot.previouslyFocusedItem = (focused !== null && focused !== profilePickerViewRoot) ? focused :
                                                                                                                null;
    }

    function restorePreviousFocus(): void {
        if (profilePickerViewRoot.previouslyFocusedItem !== null) {
            profilePickerViewRoot.previouslyFocusedItem.forceActiveFocus();
            profilePickerViewRoot.previouslyFocusedItem = null;
        }
    }

    function focusFirstProfileTile(): void {
        if (!profilePickerViewRoot.visible || profilePickerViewRoot.mode !== "pick") {
            return;
        }
        const tile = profileGrid.itemAtIndex(0);
        if (tile !== null) {
            tile.forceActiveFocus();
        } else if (pickerCloseButton.visible) {
            pickerCloseButton.forceActiveFocus();
        }
    }

    function resetToPick(): void {
        profilePickerViewRoot.mode = "pick";
        profilePickerViewRoot.activeManagerOperationId = 0;
        pinInput.clearInput();
        createNameInput.clearInput();
        createPinInput.clearInput();
        createCloneAddonsCheck.checked = true;
        createCanManageCheck.checked = true;
        profilePickerViewRoot.createAvatarIndex = 0;
        editNameInput.clearInput();
        editNewPinInput.clearInput();
        editRemovePinCheck.checked = false;
        profilePickerViewRoot.editAvatarIndex = 0;
        editCanManageCheck.checked = true;
        ProfilePickerController.clearError();
        initialFocusTimer.restart();
    }

    function enterMode(nextMode: string): void {
        profilePickerViewRoot.activeManagerOperationId = 0;
        profilePickerViewRoot.mode = nextMode;
    }

    function submitCreateProfile(): void {
        // No gravatar_hash is collected: the server returns a full gravatar
        // URL, but creation takes a hash, and the raw field encouraged
        // pasting the URL. An empty hash leaves the new profile gravatar-free
        // until proper avatar support is built.
        ProfilePickerController.createProfile(createNameInput.text, createCloneAddonsCheck.checked, createPinInput.text,
                                              createCanManageCheck.checked, profilePickerViewRoot.createAvatarIndex,
                                              "");
        const operationId = ProfilePickerController.lastSubmittedOperationId;
        if (operationId !== 0) {
            profilePickerViewRoot.activeManagerOperationId = operationId;
        }
    }

    function submitUpdateProfile(): void {
        // As in create, no gravatar_hash is sent (empty keeps the existing
        // gravatar), so editing never overwrites it with its own URL.
        ProfilePickerController.updateProfile(profilePickerViewRoot.pendingProfileId, editNameInput.text,
                                              editNewPinInput.text, editRemovePinCheck.checked,
                                              editCanManageCheck.checked, profilePickerViewRoot.editAvatarIndex, "");
        const operationId = ProfilePickerController.lastSubmittedOperationId;
        if (operationId !== 0) {
            profilePickerViewRoot.activeManagerOperationId = operationId;
        }
    }

    function submitDeleteProfile(): void {
        ProfilePickerController.deleteProfile(profilePickerViewRoot.pendingProfileId);
        const operationId = ProfilePickerController.lastSubmittedOperationId;
        if (operationId !== 0) {
            profilePickerViewRoot.activeManagerOperationId = operationId;
        }
    }

    Timer {
        id: initialFocusTimer

        interval: 0
        repeat: false
        onTriggered: profilePickerViewRoot.focusFirstProfileTile()
    }

    Timer {
        id: restoreFocusTimer

        interval: 0
        repeat: false
        onTriggered: {
            if (!profilePickerViewRoot.visible) {
                profilePickerViewRoot.restorePreviousFocus();
            }
        }
    }

    Connections {
        target: ProfilePickerController

        function onStateChanged(): void {
            if (!ProfilePickerController.open) {
                profilePickerViewRoot.resetToPick();
                ProfilePickerController.clearManagerMessage();
            }
        }

        function onManagerOperationCompleted(operationId: double): void {
            // The submitted operation's own success acknowledgment
            // resets the matching form; a profiles snapshot alone
            // (which arrives for many reasons) never signals success.
            if (operationId !== 0 && operationId === profilePickerViewRoot.activeManagerOperationId && (
                        profilePickerViewRoot.mode === "create" || profilePickerViewRoot.mode === "edit")) {
                profilePickerViewRoot.resetToPick();
            }
        }
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.AllButtons
    }

    Keys.onEscapePressed: {
        if (profilePickerViewRoot.mode !== "pick") {
            profilePickerViewRoot.resetToPick();
            ProfilePickerController.clearManagerMessage();
        } else if (profilePickerViewRoot.canDismiss) {
            ProfilePickerController.closePicker();
        }
    }

    Rectangle {
        anchors.centerIn: parent
        width: Math.min(profilePickerViewRoot.width - 48, 580)
        implicitHeight: dialogCol.implicitHeight + Theme.space2xl * 2
        radius: Theme.radiusLg
        color: Theme.modalBackground
        border.color: Theme.borderStrong
        border.width: Theme.borderWidth

        ColumnLayout {
            id: dialogCol

            anchors.fill: parent
            anchors.margins: Theme.space2xl
            spacing: Theme.spaceLg

            RowLayout {
                Layout.fillWidth: true

                Item {
                    Layout.preferredWidth: 32
                    visible: profilePickerViewRoot.canDismiss
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceXs

                    Text {
                        Layout.alignment: Qt.AlignHCenter
                        text: {
                            if (profilePickerViewRoot.mode === "pin") {
                                return qsTr("Enter PIN for %1").arg(profilePickerViewRoot.pendingProfileName);
                            }
                            if (profilePickerViewRoot.mode === "create") {
                                return qsTr("Create Profile");
                            }
                            if (profilePickerViewRoot.mode === "edit") {
                                return qsTr("Edit %1").arg(profilePickerViewRoot.pendingProfileName);
                            }
                            if (ProfilePickerController.locked) {
                                return qsTr("Profile Locked");
                            }
                            return qsTr("Who is watching?");
                        }
                        color: Theme.textPrimary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontH1
                        font.weight: Font.Bold
                    }

                    Text {
                        Layout.alignment: Qt.AlignHCenter
                        text: {
                            if (profilePickerViewRoot.mode === "pin") {
                                return qsTr("Enter this profile's PIN to continue");
                            }
                            if (profilePickerViewRoot.mode === "create") {
                                return qsTr("Add a profile to your Stremio account");
                            }
                            if (profilePickerViewRoot.mode === "edit") {
                                return qsTr("Update profile details, PIN, or remove this profile");
                            }
                            if (ProfilePickerController.locked) {
                                return qsTr("Select a profile to continue");
                            }
                            return qsTr("Choose a profile on this account");
                        }
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
                    }
                }

                AppIconButton {
                    id: pickerCloseButton

                    visible: profilePickerViewRoot.canDismiss
                    iconName: "close"
                    iconSize: 16
                    buttonSize: 32
                    tooltipText: qsTr("Close")
                    onClicked: ProfilePickerController.closePicker()
                }
            }

            AppBanner {
                Layout.fillWidth: true
                message: ProfilePickerController.errorMessage.length > 0 ? ProfilePickerController.errorMessage :
                                                                           ProfilePickerController.managerMessage
                severity: {
                    if (ProfilePickerController.errorMessage.length > 0) {
                        return "error";
                    }
                    if (ProfilePickerController.managerIsWarning) {
                        return "warning";
                    }
                    return ProfilePickerController.managerIsSuccess ? "info" : "error";
                }
                onDismissed: {
                    ProfilePickerController.clearError();
                    ProfilePickerController.clearManagerMessage();
                }
            }

            // Pick profile mode
            ColumnLayout {
                visible: profilePickerViewRoot.mode === "pick"
                Layout.fillWidth: true
                spacing: Theme.spaceLg

                GridView {
                    id: profileGrid

                    Layout.fillWidth: true
                    Layout.preferredHeight: Math.min(contentHeight, 280)
                    cellWidth: 168
                    cellHeight: 136
                    clip: true
                    model: ProfilePickerController.profiles

                    delegate: T.Button {
                        id: profileTile

                        required property string profileId
                        required property string name
                        required property string avatarLetter
                        required property bool hasPin
                        required property bool canManageAddons
                        required property bool locked
                        required property int avatar
                        required property string gravatar
                        required property bool isMaster
                        required property bool selected

                        width: 156
                        height: 126
                        focusPolicy: Qt.StrongFocus
                        Accessible.role: Accessible.Button
                        Accessible.name: profileTile.name
                        Accessible.description: profileTile.hasPin ? qsTr("PIN protected") : profileTile.name
                        onClicked: {
                            ProfilePickerController.clearError();
                            ProfilePickerController.clearManagerMessage();
                            if (profileTile.selected && !ProfilePickerController.locked) {
                                ProfilePickerController.closePicker();
                            } else if (profileTile.hasPin) {
                                profilePickerViewRoot.pendingProfileId = profileTile.profileId;
                                profilePickerViewRoot.pendingProfileName = profileTile.name;
                                profilePickerViewRoot.enterMode("pin");
                                pinInput.clearInput();
                                pinInput.forceInputFocus();
                            } else {
                                ProfilePickerController.selectProfile(profileTile.profileId, "");
                            }
                        }

                        background: Rectangle {
                            radius: Theme.radiusMd
                            color: profileTile.hovered ? Theme.surfaceHover : Theme.surface
                            border.color: profileTile.visualFocus ? Theme.focusRingColor : (profileTile.selected
                                                                                            ? Theme.accent :
                                                                                              Theme.border)
                            border.width: profileTile.visualFocus ? Theme.focusRingWidth : Theme.borderWidth
                        }

                        contentItem: Item {
                            ColumnLayout {
                                anchors.centerIn: parent
                                width: parent.width - Theme.spaceMd
                                spacing: Theme.spaceSm

                                AppAvatar {
                                    Layout.alignment: Qt.AlignHCenter
                                    avatarSource: profileTile.gravatar
                                    avatarLetter: profileTile.avatarLetter
                                    avatarSize: 52
                                }

                                Text {
                                    Layout.fillWidth: true
                                    text: profileTile.name
                                    textFormat: Text.PlainText
                                    color: Theme.textPrimary
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontBody
                                    font.weight: Font.DemiBold
                                    horizontalAlignment: Text.AlignHCenter
                                    elide: Text.ElideRight
                                }

                                RowLayout {
                                    Layout.alignment: Qt.AlignHCenter
                                    spacing: Theme.spaceXs

                                    AppIcon {
                                        visible: profileTile.hasPin && !profileTile.isMaster
                                        iconName: "lock"
                                        iconSize: 12
                                        tintColor: Theme.textMuted
                                    }

                                    Text {
                                        text: {
                                            if (profileTile.isMaster) {
                                                return qsTr("Master");
                                            }
                                            if (profileTile.locked) {
                                                return qsTr("Locked");
                                            }
                                            if (profileTile.hasPin) {
                                                return qsTr("PIN protected");
                                            }
                                            return profileTile.canManageAddons ? "" : qsTr("Add-ons locked");
                                        }
                                        textFormat: Text.PlainText
                                        color: Theme.textMuted
                                        font.family: Theme.fontFamily
                                        font.pixelSize: Theme.fontMicro
                                    }
                                }
                            }

                            AppIconButton {
                                visible: ProfilePickerController.canManageProfiles && !ProfilePickerController.locked
                                         && ContentSettingsController.canCustomize && profileTile.profileId
                                         !== ProfilePickerController.activeProfileId
                                anchors.top: parent.top
                                anchors.right: editProfileButton.left
                                anchors.rightMargin: Theme.spaceXs
                                iconName: "sort-up-down"
                                iconSize: 13
                                buttonSize: 26
                                tooltipText: qsTr("Customize catalogs for %1").arg(profileTile.name)
                                accessibleName: qsTr("Customize catalogs for %1").arg(profileTile.name)
                                onClicked: {
                                    ContentSettingsController.setTargetProfile(profileTile.profileId);
                                    ContentSettingsController.openForGroup("Board");
                                }
                            }

                            AppIconButton {
                                id: editProfileButton

                                visible: ProfilePickerController.canManageProfiles && !ProfilePickerController.locked
                                anchors.top: parent.top
                                anchors.right: parent.right
                                iconName: "settings-outline"
                                iconSize: 13
                                buttonSize: 26
                                tooltipText: qsTr("Edit profile %1").arg(profileTile.name)
                                accessibleName: qsTr("Edit profile %1").arg(profileTile.name)
                                onClicked: {
                                    ProfilePickerController.clearError();
                                    ProfilePickerController.clearManagerMessage();
                                    ProfilePickerController.selectProfileForEdit(profileTile.profileId);
                                    profilePickerViewRoot.pendingProfileId = profileTile.profileId;
                                    profilePickerViewRoot.pendingProfileName = profileTile.name;
                                    profilePickerViewRoot.pendingProfileAvatar = profileTile.avatar;
                                    profilePickerViewRoot.pendingProfileHasPin = profileTile.hasPin;
                                    profilePickerViewRoot.pendingProfileCanManageAddons = profileTile.canManageAddons;
                                    profilePickerViewRoot.pendingProfileIsMaster = profileTile.isMaster;
                                    editNameInput.text = profileTile.name;
                                    profilePickerViewRoot.editAvatarIndex = Math.max(0, Math.min(7,
                                                                                                 profileTile.avatar));


                                    editCanManageCheck.checked = profileTile.canManageAddons;
                                    editNewPinInput.clearInput();
                                    editRemovePinCheck.checked = false;
                                    profilePickerViewRoot.enterMode("edit");
                                    editNameInput.forceInputFocus();
                                }
                            }
                        }
                    }
                }

                AppButton {
                    visible: ProfilePickerController.canManageProfiles && !ProfilePickerController.locked && (
                                 ProfilePickerController.maxProfiles === 0 || ProfilePickerController.profiles.count
                                 < ProfilePickerController.maxProfiles)
                    Layout.fillWidth: true
                    variant: "secondary"
                    iconName: "add-to-library"
                    text: qsTr("Add Profile")
                    onClicked: {
                        ProfilePickerController.clearError();
                        ProfilePickerController.clearManagerMessage();
                        createNameInput.clearInput();
                        createPinInput.clearInput();
                        createCloneAddonsCheck.checked = true;
                        createCanManageCheck.checked = true;
                        profilePickerViewRoot.createAvatarIndex = 0;
                        profilePickerViewRoot.enterMode("create");
                        createNameInput.forceInputFocus();
                    }
                }

                RowLayout {
                    visible: !ProfilePickerController.locked && ProfilePickerController.canLockProfile
                    Layout.fillWidth: true
                    spacing: Theme.spaceMd

                    Text {
                        id: autoLockLabel

                        Layout.fillWidth: true
                        text: qsTr("Auto-lock after inactivity")
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontBody
                    }

                    AppComboBox {
                        id: autoLockCombo

                        Layout.preferredWidth: 180
                        enabled: ProfilePickerController.canEditProfileLockTimeout
                        Accessible.labelledBy: autoLockLabel
                        model: ProfilePickerController.autoLockLabels
                        currentIndex: profilePickerViewRoot.autoLockCurrentIndex()

                        function onActivated(index: int): void {
                            if (index >= profilePickerViewRoot.autoLockPresetValues.length) {
                                return;
                            }
                            const value = profilePickerViewRoot.autoLockPresetValues[index];
                            if (value !== ProfilePickerController.profileLockTimeoutMs) {
                                ProfilePickerController.setProfileLockTimeoutMs(value);
                            }
                        }
                    }
                }

                Text {
                    visible: !ProfilePickerController.locked && ProfilePickerController.canLockProfile &&
                             !ProfilePickerController.canEditProfileLockTimeout
                    Layout.fillWidth: true
                    text: qsTr("Only the master account can change auto-lock.")
                    color: Theme.textMuted
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontCaption
                }
            }

            // PIN unlock mode
            ColumnLayout {
                visible: profilePickerViewRoot.mode === "pin"
                Layout.fillWidth: true
                spacing: Theme.spaceLg

                AppTextField {
                    id: pinInput

                    Layout.fillWidth: true
                    label: qsTr("Profile PIN")
                    placeholderText: qsTr("Enter PIN")
                    isPassword: true
                    hasError: ProfilePickerController.errorMessage.length > 0
                    onSubmitted: ProfilePickerController.selectProfile(profilePickerViewRoot.pendingProfileId,
                                                                       pinInput.text)
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceMd

                    AppButton {
                        Layout.fillWidth: true
                        variant: "secondary"
                        text: qsTr("Back")
                        onClicked: profilePickerViewRoot.resetToPick()
                    }

                    AppButton {
                        Layout.fillWidth: true
                        variant: "primary"
                        text: qsTr("Unlock Profile")
                        Accessible.defaultButton: true
                        onClicked: ProfilePickerController.selectProfile(profilePickerViewRoot.pendingProfileId,
                                                                         pinInput.text)
                    }
                }
            }

            // Create profile mode
            ColumnLayout {
                visible: profilePickerViewRoot.mode === "create"
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                AppTextField {
                    id: createNameInput

                    Layout.fillWidth: true
                    label: qsTr("Profile Name")
                    placeholderText: qsTr("e.g. Kids, Guest, Living Room")
                }

                AppTextField {
                    id: createPinInput

                    Layout.fillWidth: true
                    label: qsTr("Profile PIN (optional)")
                    placeholderText: qsTr("Leave blank for no PIN")
                    isPassword: true
                }

                AppCheckBox {
                    id: createCanManageCheck

                    Layout.fillWidth: true
                    text: qsTr("Can manage add-ons")
                    checked: true
                }

                AppCheckBox {
                    id: createCloneAddonsCheck

                    Layout.fillWidth: true
                    text: qsTr("Start with a copy of my add-ons")
                    checked: true
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceXs

                    Text {
                        text: qsTr("Avatar")
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontCaption
                        font.weight: Font.Medium
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spaceSm

                        Repeater {
                            model: profilePickerViewRoot.avatarColors.length

                            delegate: T.Button {
                                id: createAvatarSwatch

                                required property int index

                                implicitWidth: 36
                                implicitHeight: 36
                                padding: 0
                                checkable: true
                                checked: index === profilePickerViewRoot.createAvatarIndex
                                focusPolicy: Qt.StrongFocus
                                Accessible.role: Accessible.Button
                                Accessible.name: qsTr("Avatar preset %1").arg(index + 1)
                                onClicked: profilePickerViewRoot.createAvatarIndex = index

                                background: Rectangle {
                                    radius: createAvatarSwatch.height / 2
                                    color: profilePickerViewRoot.avatarColors[createAvatarSwatch.index]
                                    border.color: createAvatarSwatch.visualFocus ? Theme.focusRingColor : (
                                                                                       createAvatarSwatch.checked
                                                                                       ? Theme.textPrimary :
                                                                                         "transparent")
                                    border.width: createAvatarSwatch.visualFocus ? Theme.focusRingWidth :
                                                                                   Theme.borderWidth
                                }

                                contentItem: Item {
                                    AppIcon {
                                        anchors.centerIn: parent
                                        visible: createAvatarSwatch.checked
                                        iconName: "checkmark"
                                        iconSize: 16
                                        tintColor: Theme.textOnAccent
                                    }
                                }
                            }
                        }
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceMd

                    AppButton {
                        Layout.fillWidth: true
                        variant: "secondary"
                        text: qsTr("Back")
                        onClicked: {
                            profilePickerViewRoot.resetToPick();
                            ProfilePickerController.clearManagerMessage();
                        }
                    }

                    AppButton {
                        Layout.fillWidth: true
                        variant: "primary"
                        text: qsTr("Create Profile")
                        onClicked: profilePickerViewRoot.submitCreateProfile()
                    }
                }
            }

            // Edit profile mode
            ColumnLayout {
                visible: profilePickerViewRoot.mode === "edit"
                Layout.fillWidth: true
                spacing: Theme.spaceMd

                AppTextField {
                    id: editNameInput

                    Layout.fillWidth: true
                    label: qsTr("Profile Name")
                    placeholderText: qsTr("Profile name")
                }

                AppTextField {
                    id: editNewPinInput

                    Layout.fillWidth: true
                    label: qsTr("New PIN (optional)")
                    placeholderText: qsTr("Leave blank to keep existing PIN")
                    isPassword: true
                    enabled: !editRemovePinCheck.checked
                }

                AppCheckBox {
                    id: editRemovePinCheck

                    visible: profilePickerViewRoot.pendingProfileHasPin && !profilePickerViewRoot.pendingProfileIsMaster
                    Layout.fillWidth: true
                    text: qsTr("Remove PIN")
                }

                AppCheckBox {
                    id: editCanManageCheck

                    Layout.fillWidth: true
                    text: qsTr("Can manage add-ons")
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceXs

                    Text {
                        text: qsTr("Avatar")
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontCaption
                        font.weight: Font.Medium
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spaceSm

                        Repeater {
                            model: profilePickerViewRoot.avatarColors.length

                            delegate: T.Button {
                                id: editAvatarSwatch

                                required property int index

                                implicitWidth: 36
                                implicitHeight: 36
                                padding: 0
                                checkable: true
                                checked: index === profilePickerViewRoot.editAvatarIndex
                                focusPolicy: Qt.StrongFocus
                                Accessible.role: Accessible.Button
                                Accessible.name: qsTr("Avatar preset %1").arg(index + 1)
                                onClicked: profilePickerViewRoot.editAvatarIndex = index

                                background: Rectangle {
                                    radius: editAvatarSwatch.height / 2
                                    color: profilePickerViewRoot.avatarColors[editAvatarSwatch.index]
                                    border.color: editAvatarSwatch.visualFocus ? Theme.focusRingColor : (
                                                                                     editAvatarSwatch.checked
                                                                                     ? Theme.textPrimary :
                                                                                       "transparent")
                                    border.width: editAvatarSwatch.visualFocus ? Theme.focusRingWidth :
                                                                                 Theme.borderWidth
                                }

                                contentItem: Item {
                                    AppIcon {
                                        anchors.centerIn: parent
                                        visible: editAvatarSwatch.checked
                                        iconName: "checkmark"
                                        iconSize: 16
                                        tintColor: Theme.textOnAccent
                                    }
                                }
                            }
                        }
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceMd

                    AppButton {
                        Layout.fillWidth: true
                        variant: "secondary"
                        text: qsTr("Back")
                        onClicked: {
                            profilePickerViewRoot.resetToPick();
                            ProfilePickerController.clearManagerMessage();
                        }
                    }

                    AppButton {
                        visible: !profilePickerViewRoot.pendingProfileIsMaster
                                 && profilePickerViewRoot.pendingProfileId !== ProfilePickerController.selectedProfileId
                        Layout.fillWidth: true
                        variant: "danger"
                        text: qsTr("Delete")
                        onClicked: profilePickerViewRoot.submitDeleteProfile()
                    }

                    AppButton {
                        Layout.fillWidth: true
                        variant: "primary"
                        text: qsTr("Save")
                        onClicked: profilePickerViewRoot.submitUpdateProfile()
                    }
                }
            }
        }
    }
}
