pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.Popup {
    id: shareDialogRoot

    property bool copied: false
    property string titleText: qsTr("Share")
    property string shareUrl: DetailsController.shareUrl
    property bool useCustomHandlers: false
    property bool copySucceeded: false
    property Item previouslyFocusedItem: null

    signal copyRequested
    signal socialShareRequested(string platform)

    function capturePreviousFocus(): void {
        const focused = Window.window.activeFocusItem;
        shareDialogRoot.previouslyFocusedItem = (focused !== null && focused !== shareDialogRoot && focused
                                                 !== shareDialogRoot.contentItem) ? focused : null;
    }

    function restorePreviousFocus(): void {
        if (shareDialogRoot.previouslyFocusedItem !== null) {
            shareDialogRoot.previouslyFocusedItem.forceActiveFocus();
            shareDialogRoot.previouslyFocusedItem = null;
        }
    }

    modal: true
    focus: true
    anchors.centerIn: T.Overlay.overlay
    width: 420
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    padding: Theme.spaceXl
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

    onOpened: {
        shareDialogRoot.copied = false;
        shareDialogRoot.capturePreviousFocus();
        facebookShareButton.forceActiveFocus();
    }
    onClosed: shareDialogRoot.restorePreviousFocus()

    Timer {
        id: copiedResetTimer

        interval: 1800
        repeat: false
        onTriggered: shareDialogRoot.copied = false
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

            Text {
                Layout.fillWidth: true
                text: shareDialogRoot.titleText
                color: Theme.textPrimary
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontH2
                font.weight: Font.Bold
            }

            AppIconButton {
                id: closeShareButton

                iconName: "close"
                iconSize: 16
                buttonSize: 32
                tooltipText: qsTr("Close")
                KeyNavigation.backtab: copyShareButton
                onClicked: shareDialogRoot.close()
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spaceMd

            T.Button {
                id: facebookShareButton

                Layout.fillWidth: true
                implicitHeight: Theme.controlHeightLg
                focusPolicy: Qt.StrongFocus
                Accessible.role: Accessible.Button
                Accessible.name: qsTr("Share on Facebook")
                onClicked: {
                    if (shareDialogRoot.useCustomHandlers) {
                        shareDialogRoot.socialShareRequested("facebook");
                    } else {
                        DetailsController.shareSocial("facebook");
                    }
                }

                background: Rectangle {
                    radius: Theme.radiusMd
                    color: facebookShareButton.hovered ? Theme.facebookBlueHover : Theme.facebookBlue
                    border.color: facebookShareButton.visualFocus ? Theme.focusRingColor : "transparent"
                    border.width: facebookShareButton.visualFocus ? Theme.focusRingWidth : 0
                }

                contentItem: Item {
                    AppIcon {
                        anchors.centerIn: parent
                        iconName: "facebook"
                        iconSize: 18
                        tintColor: Theme.textOnAccent
                    }
                }
            }

            T.Button {
                id: xShareButton

                Layout.fillWidth: true
                implicitHeight: Theme.controlHeightLg
                focusPolicy: Qt.StrongFocus
                Accessible.role: Accessible.Button
                Accessible.name: qsTr("Share on X")
                onClicked: {
                    if (shareDialogRoot.useCustomHandlers) {
                        shareDialogRoot.socialShareRequested("x");
                    } else {
                        DetailsController.shareSocial("x");
                    }
                }

                background: Rectangle {
                    radius: Theme.radiusMd
                    color: xShareButton.hovered ? Theme.surfaceHover : Theme.controlBackground
                    border.color: xShareButton.visualFocus ? Theme.focusRingColor : Theme.borderStrong
                    border.width: xShareButton.visualFocus ? Theme.focusRingWidth : Theme.borderWidth
                }

                contentItem: Item {
                    AppIcon {
                        anchors.centerIn: parent
                        iconName: "x"
                        iconSize: 18
                        tintColor: Theme.textPrimary
                    }
                }
            }

            T.Button {
                id: redditShareButton

                Layout.fillWidth: true
                implicitHeight: Theme.controlHeightLg
                focusPolicy: Qt.StrongFocus
                Accessible.role: Accessible.Button
                Accessible.name: qsTr("Share on Reddit")
                onClicked: {
                    if (shareDialogRoot.useCustomHandlers) {
                        shareDialogRoot.socialShareRequested("reddit");
                    } else {
                        DetailsController.shareSocial("reddit");
                    }
                }

                background: Rectangle {
                    radius: Theme.radiusMd
                    color: redditShareButton.hovered ? "#ff571a" : "#ff4500"
                    border.color: redditShareButton.visualFocus ? Theme.focusRingColor : "transparent"
                    border.width: redditShareButton.visualFocus ? Theme.focusRingWidth : 0
                }

                contentItem: Item {
                    AppIcon {
                        anchors.centerIn: parent
                        iconName: "reddit"
                        iconSize: 18
                        tintColor: Theme.textOnAccent
                    }
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: Theme.controlHeightLg
            radius: Theme.radiusMd
            color: Theme.controlBackground
            border.color: Theme.border
            border.width: Theme.borderWidth

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: Theme.spaceMd
                anchors.rightMargin: Theme.spaceXs
                spacing: Theme.spaceSm

                T.TextField {
                    id: shareUrlField

                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    text: shareDialogRoot.shareUrl
                    readOnly: true
                    selectByMouse: true
                    color: Theme.textSecondary
                    selectionColor: Theme.accentSoft
                    selectedTextColor: Theme.textPrimary
                    verticalAlignment: TextInput.AlignVCenter
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.fontCaption
                    Accessible.name: qsTr("Share link")
                }

                AppButton {
                    id: copyShareButton

                    variant: "primary"
                    iconName: shareDialogRoot.copied ? "checkmark" : "link"
                    text: shareDialogRoot.copied ? qsTr("Copied") : qsTr("Copy")
                    implicitHeight: 36
                    Accessible.defaultButton: true
                    KeyNavigation.tab: closeShareButton
                    onClicked: {
                        shareDialogRoot.copied = false;
                        shareDialogRoot.copySucceeded = false;
                        if (shareDialogRoot.useCustomHandlers) {
                            shareDialogRoot.copyRequested();
                        } else {
                            shareDialogRoot.copySucceeded = DetailsController.copyShareLink();
                        }
                        if (shareDialogRoot.copySucceeded) {
                            shareDialogRoot.copied = true;
                            copiedResetTimer.restart();
                            ThemeHelper.announce(shareDialogRoot, qsTr("Link copied to clipboard"), false);
                        }
                    }
                }
            }
        }
    }
}
