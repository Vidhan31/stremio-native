pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import Stremio

T.Button {
    id: appButtonRoot

    property string variant: "secondary" // "primary" | "secondary" | "ghost" | "facebook" | "apple" | "danger"
    property string iconName: ""
    property int iconSize: 16
    property bool busy: false
    property int buttonRadius: Theme.radiusMd

    readonly property color resolvedFillColor: {
        if (!enabled) {
            return variant === "ghost" ? "transparent" : Theme.surface;
        }
        if (variant === "primary") {
            return down ? Theme.accentPressed : (hovered ? Theme.accentHover : Theme.accent);
        }
        if (variant === "facebook") {
            return down ? Theme.facebookBlue : (hovered ? Theme.facebookBlueHover : Theme.facebookBlue);
        }
        if (variant === "apple") {
            return down ? "#d8dae3" : (hovered ? "#ffffff" : "#f0f1f6");
        }
        if (variant === "danger") {
            return down ? "#b93136" : (hovered ? "#f05a5f" : Theme.danger);
        }
        if (variant === "ghost") {
            return down ? Theme.overlayPressed : (hovered ? Theme.overlayHover : "transparent");
        }
        return down ? Theme.surfacePressed : (hovered ? Theme.surfaceHover : Theme.controlBackground);
    }

    readonly property color resolvedTextColor: {
        if (!enabled) {
            return Theme.textMuted;
        }
        if (variant === "apple") {
            return Theme.textOnLight;
        }
        if (variant === "primary" || variant === "facebook" || variant === "danger") {
            return Theme.textOnAccent;
        }
        return Theme.textPrimary;
    }

    readonly property color resolvedBorderColor: {
        if (visualFocus) {
            // The white focus ring is invisible on the apple variant's
            // white fill; use accent there instead.
            return variant === "apple" ? Theme.accent : Theme.focusRingColor;
        }
        if (variant === "ghost" || variant === "primary" || variant === "facebook" || variant === "apple" || variant
                === "danger") {
            return "transparent";
        }
        return hovered ? Theme.borderStrong : Theme.border;
    }

    implicitWidth: Math.max(implicitContentWidth + leftPadding + rightPadding, 44)
    implicitHeight: Theme.controlHeight
    leftPadding: Theme.spaceLg
    rightPadding: Theme.spaceLg
    topPadding: Theme.spaceSm
    bottomPadding: Theme.spaceSm
    focusPolicy: Qt.StrongFocus
    Accessible.role: Accessible.Button
    Accessible.name: text

    background: Rectangle {
        radius: appButtonRoot.buttonRadius
        color: appButtonRoot.resolvedFillColor
        border.color: appButtonRoot.resolvedBorderColor
        border.width: appButtonRoot.visualFocus ? Theme.focusRingWidth : Theme.borderWidth

        Behavior on color {
            enabled: !Theme.reducedMotion
            ColorAnimation {
                duration: Theme.animFast
            }
        }
    }

    contentItem: RowLayout {
        spacing: Theme.spaceSm

        Item {
            Layout.fillWidth: true
            visible: appButtonRoot.text.length > 0 || appButtonRoot.iconName.length === 0
        }

        AppIcon {
            visible: appButtonRoot.iconName.length > 0 && !appButtonRoot.busy
            iconName: appButtonRoot.iconName
            iconSize: appButtonRoot.iconSize
            tintColor: appButtonRoot.resolvedTextColor
            Layout.alignment: Qt.AlignVCenter
        }

        T.BusyIndicator {
            id: buttonBusyIndicator

            visible: appButtonRoot.busy
            running: visible && !Theme.reducedMotion
            implicitWidth: 16
            implicitHeight: 16
            Layout.alignment: Qt.AlignVCenter

            contentItem: Rectangle {
                radius: width / 2
                color: "transparent"
                border.color: appButtonRoot.resolvedTextColor
                border.width: 2

                RotationAnimator on rotation {
                    from: 0
                    to: 360
                    duration: 900
                    loops: Animation.Infinite
                    running: buttonBusyIndicator.visible && !Theme.reducedMotion
                }
            }
        }

        Text {
            visible: appButtonRoot.text.length > 0
            text: appButtonRoot.text
            color: appButtonRoot.resolvedTextColor
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontBody
            font.weight: appButtonRoot.variant === "primary" ? Font.DemiBold : Font.Medium
            elide: Text.ElideRight
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            Layout.alignment: Qt.AlignVCenter
        }

        Item {
            Layout.fillWidth: true
            visible: appButtonRoot.text.length > 0 || appButtonRoot.iconName.length === 0
        }
    }
}
