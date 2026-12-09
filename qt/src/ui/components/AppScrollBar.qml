pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import Stremio

T.ScrollBar {
    id: appScrollBarRoot

    implicitWidth: 8
    implicitHeight: 8
    padding: 1

    contentItem: Rectangle {
        implicitWidth: 6
        implicitHeight: 6
        radius: 3
        color: appScrollBarRoot.pressed ? Theme.accent : (appScrollBarRoot.hovered ? Theme.textMuted :
                                                                                     Theme.overlayHover)
        opacity: appScrollBarRoot.policy === T.ScrollBar.AlwaysOn || appScrollBarRoot.active ? 1.0 : 0.0

        Behavior on opacity {
            enabled: !Theme.reducedMotion
            NumberAnimation {
                duration: Theme.animFast
            }
        }
    }
}
