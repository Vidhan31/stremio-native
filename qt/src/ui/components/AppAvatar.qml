pragma ComponentBehavior: Bound

import QtQuick
import Stremio

Rectangle {
    id: appAvatarRoot

    property string avatarSource: ""
    property string avatarLetter: ""
    property bool guest: false
    property int avatarSize: 34

    implicitWidth: avatarSize
    implicitHeight: avatarSize
    width: avatarSize
    height: avatarSize
    radius: avatarSize / 2
    color: guest ? Theme.surface : Theme.accent
    border.color: Theme.borderStrong
    border.width: Theme.borderWidth
    Accessible.ignored: true

    Image {
        id: avatarImage

        anchors.fill: parent
        anchors.margins: 1
        visible: status === Image.Ready && (appAvatarRoot.avatarSource.length > 0 || appAvatarRoot.guest)
        source: appAvatarRoot.avatarSource.length > 0 ? appAvatarRoot.avatarSource : (appAvatarRoot.guest
                                                                                      ? "qrc:/qt/qml/Stremio/assets/images/anonymous.png" :
                                                                                        "")
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
        cache: true
        mipmap: false
        sourceSize.width: ThemeHelper.cappedLogicalSize(appAvatarRoot.avatarSize, Screen.devicePixelRatio, 256)
        sourceSize.height: ThemeHelper.cappedLogicalSize(appAvatarRoot.avatarSize, Screen.devicePixelRatio, 256)
        Accessible.ignored: true
    }

    Text {
        anchors.centerIn: parent
        visible: !avatarImage.visible
        text: appAvatarRoot.avatarLetter.length > 0 ? appAvatarRoot.avatarLetter : "S"
        color: Theme.textOnAccent
        font.family: Theme.fontFamily
        font.pixelSize: Math.max(12, Math.round(appAvatarRoot.avatarSize * 0.44))
        font.weight: Font.Bold
        Accessible.ignored: true
    }
}
