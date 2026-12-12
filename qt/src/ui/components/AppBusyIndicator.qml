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

    contentItem: Item {
        // Faint full track under a single orbiting marker dot.
        // Rotating a uniformly colored ring alone looks identical
        // at every angle, so the dot is what makes motion visible.
        Rectangle {
            anchors.fill: parent
            radius: width / 2
            color: "transparent"
            opacity: 0.25
            border.color: appBusyIndicatorRoot.indicatorColor
            border.width: 3
        }

        Item {
            anchors.fill: parent

            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                y: 0
                width: 7
                height: 7
                radius: 3.5
                color: appBusyIndicatorRoot.indicatorColor
            }

            RotationAnimator on rotation {
                from: 0
                to: 360
                duration: 900
                loops: Animation.Infinite
                running: appBusyIndicatorRoot.running
            }
        }
    }
}
