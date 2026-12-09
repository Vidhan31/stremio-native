pragma ComponentBehavior: Bound

import QtQuick
import Stremio

Item {
    id: appIconRoot

    required property string iconName
    property color tintColor: Theme.textPrimary
    property int iconSize: 18

    implicitWidth: iconSize
    implicitHeight: iconSize
    Accessible.ignored: true

    Image {
        anchors.fill: parent
        sourceSize.width: appIconRoot.iconSize * 2
        sourceSize.height: appIconRoot.iconSize * 2
        fillMode: Image.PreserveAspectFit
        asynchronous: false
        cache: true
        smooth: true
        source: appIconRoot.iconName.length > 0 ? ThemeHelper.iconUrl(appIconRoot.iconName, appIconRoot.tintColor) : ""
        Accessible.ignored: true
    }
}
