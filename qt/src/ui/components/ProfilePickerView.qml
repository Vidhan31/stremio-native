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
    property string pendingProfileRole: "Standard"
    property bool pendingProfileHasPin: false
    property double activeManagerOperationId: 0
    property Item previouslyFocusedItem: null
    readonly property list<string> roleOptions: ["Standard", "Kids", "Owner"]

    visible: ProfilePickerController.open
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

    function roleIndex(roleName: string): int {
        if (roleName === "Kids") {
            return 1;
        }
        if (roleName === "Owner") {
            return 2;
        }
        return 0;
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
        createOwnerPinInput.clearInput();
        editNameInput.clearInput();
        editNewPinInput.clearInput();
        editOwnerPinInput.clearInput();
        editClearPinCheck.checked = false;
        ProfilePickerController.clearError();
        initialFocusTimer.restart();
    }

    function enterMode(nextMode: string): void {
        profilePickerViewRoot.activeManagerOperationId = 0;
        profilePickerViewRoot.mode = nextMode;
    }

    function submitCreateProfile(): void {
        ProfilePickerController.createProfile(createNameInput.text, createRoleCombo.currentText, createPinInput.text,
                                              createOwnerPinInput.text);
        const operationId = ProfilePickerController.lastSubmittedOperationId;
        if (operationId !== 0) {
            profilePickerViewRoot.activeManagerOperationId = operationId;
        }
    }

    function submitUpdateProfile(): void {
        ProfilePickerController.updateProfile(profilePickerViewRoot.pendingProfileId, editNameInput.text,
                                              editRoleCombo.currentText, editNewPinInput.text, editClearPinCheck.checked,
                                              editOwnerPinInput.text);
        const operationId = ProfilePickerController.lastSubmittedOperationId;
        if (operationId !== 0) {
            profilePickerViewRoot.activeManagerOperationId = operationId;
        }
    }

    function submitDeleteProfile(): void {
        ProfilePickerController.deleteProfile(profilePickerViewRoot.pendingProfileId, editOwnerPinInput.text);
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

        function onManagerMessageChanged(): void {
            if (ProfilePickerController.managerIsSuccess && (profilePickerViewRoot.mode === "create"
                                                             || profilePickerViewRoot.mode === "edit")
                    && profilePickerViewRoot.activeManagerOperationId !== 0
                    && ProfilePickerController.managerMessageOperationId
                    === profilePickerViewRoot.activeManagerOperationId) {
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
                                return qsTr("Create Local Profile");
                            }
                            if (profilePickerViewRoot.mode === "edit") {
                                return qsTr("Edit %1").arg(profilePickerViewRoot.pendingProfileName);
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
                                return qsTr("Add a new local profile with optional parental controls");
                            }
                            if (profilePickerViewRoot.mode === "edit") {
                                return qsTr("Update profile details, PIN, or remove this profile");
                            }
                            return qsTr("Choose a local profile to launch your session");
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
                        required property string role
                        required property bool hasPin

                        width: 156
                        height: 126
                        focusPolicy: Qt.StrongFocus
                        Accessible.role: Accessible.Button
                        Accessible.name: profileTile.name
                        Accessible.description: profileTile.hasPin ? qsTr("PIN protected") : profileTile.role
                        onClicked: {
                            ProfilePickerController.clearError();
                            ProfilePickerController.clearManagerMessage();
                            if (profileTile.hasPin) {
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
                            border.color: profileTile.visualFocus ? Theme.focusRingColor : (profileTile.profileId
                                                                                            === ProfilePickerController.selectedProfileId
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

                                Text {
                                    Layout.alignment: Qt.AlignHCenter
                                    text: profileTile.hasPin ? (profileTile.role + " • PIN") : profileTile.role
                                    textFormat: Text.PlainText
                                    color: Theme.textMuted
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.fontMicro
                                }
                            }

                            AppIconButton {
                                visible: profilePickerViewRoot.canDismiss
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
                                    profilePickerViewRoot.pendingProfileId = profileTile.profileId;
                                    profilePickerViewRoot.pendingProfileName = profileTile.name;
                                    profilePickerViewRoot.pendingProfileRole = profileTile.role;
                                    profilePickerViewRoot.pendingProfileHasPin = profileTile.hasPin;
                                    editNameInput.text = profileTile.name;
                                    editRoleCombo.currentIndex = profilePickerViewRoot.roleIndex(profileTile.role);
                                    editNewPinInput.clearInput();
                                    editOwnerPinInput.clearInput();
                                    editClearPinCheck.checked = false;
                                    profilePickerViewRoot.enterMode("edit");
                                    editNameInput.forceInputFocus();
                                }
                            }
                        }
                    }
                }

                AppButton {
                    visible: profilePickerViewRoot.canDismiss
                    Layout.fillWidth: true
                    variant: "secondary"
                    iconName: "add-to-library"
                    text: qsTr("Add Profile")
                    onClicked: {
                        ProfilePickerController.clearError();
                        ProfilePickerController.clearManagerMessage();
                        createNameInput.clearInput();
                        createPinInput.clearInput();
                        createOwnerPinInput.clearInput();
                        createRoleCombo.currentIndex = 0;
                        profilePickerViewRoot.enterMode("create");
                        createNameInput.forceInputFocus();
                    }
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

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceXs

                    Text {
                        id: createRoleLabel

                        text: qsTr("Role")
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontCaption
                        font.weight: Font.Medium
                    }

                    AppComboBox {
                        id: createRoleCombo

                        Layout.fillWidth: true
                        model: profilePickerViewRoot.roleOptions
                        Accessible.labelledBy: createRoleLabel
                    }
                }

                AppTextField {
                    id: createPinInput

                    Layout.fillWidth: true
                    label: qsTr("Profile PIN (optional, 4-12 digits)")
                    placeholderText: qsTr("Leave blank for no PIN")
                    isPassword: true
                }

                AppTextField {
                    id: createOwnerPinInput

                    Layout.fillWidth: true
                    label: qsTr("Owner PIN (required to authorize)")
                    placeholderText: qsTr("Enter Owner PIN")
                    isPassword: true
                    onSubmitted: profilePickerViewRoot.submitCreateProfile()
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

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spaceXs

                    Text {
                        id: editRoleLabel

                        text: qsTr("Role")
                        color: Theme.textSecondary
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.fontCaption
                        font.weight: Font.Medium
                    }

                    AppComboBox {
                        id: editRoleCombo

                        Layout.fillWidth: true
                        model: profilePickerViewRoot.roleOptions
                        Accessible.labelledBy: editRoleLabel
                    }
                }

                AppTextField {
                    id: editNewPinInput

                    Layout.fillWidth: true
                    label: qsTr("New PIN (optional, 4-12 digits)")
                    placeholderText: qsTr("Leave blank to keep existing PIN")
                    isPassword: true
                    inputEnabled: !editClearPinCheck.checked
                }

                AppCheckBox {
                    id: editClearPinCheck

                    visible: profilePickerViewRoot.pendingProfileHasPin
                    Layout.fillWidth: true
                    text: qsTr("Remove existing profile PIN")
                }

                AppTextField {
                    id: editOwnerPinInput

                    Layout.fillWidth: true
                    label: qsTr("Owner PIN (required to save or delete)")
                    placeholderText: qsTr("Enter Owner PIN")
                    isPassword: true
                    onSubmitted: profilePickerViewRoot.submitUpdateProfile()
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
                        visible: profilePickerViewRoot.pendingProfileId !== ProfilePickerController.selectedProfileId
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
