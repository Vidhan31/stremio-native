pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import Stremio

// QtQuick.Templates BusyIndicator has no default visual content, so
// every usage needs this ring contentItem; centralize it here.
T.BusyIndicator {
    id: appBusyIndicatorRoot

    property color indicatorColor: Theme.accent

    implicitWidth: 32
    implicitHeight: 32
    running: visible && !Theme.reducedMotion

    contentItem: Rectangle {
        radius: width / 2
        color: "transparent"
        border.color: appBusyIndicatorRoot.indicatorColor
        border.width: 3

        RotationAnimator on rotation {
            from: 0
            to: 360
            duration: 900
            loops: Animation.Infinite
            running: appBusyIndicatorRoot.running
        }
    }
}
