pragma Singleton
import QtQuick

QtObject {
    id: theme

    // Surface palette (single dark theme aligned with Stremio identity)
    readonly property color background: "#0c0b11"
    readonly property color backgroundElevated: "#13111c"
    readonly property color surface: "#181625"
    readonly property color surfaceHover: "#221f34"
    readonly property color surfacePressed: "#2c2844"
    readonly property color modalBackground: "#121020"
    readonly property color railBackground: "#0e0c18"
    readonly property color controlBackground: "#1b182a"
    readonly property color controlHover: "#25213a"

    // Translucent overlays & borders
    readonly property color overlay: "#12ffffff"
    readonly property color overlayHover: "#1cffffff"
    readonly property color overlayPressed: "#28ffffff"
    readonly property color scrim: "#b3000000"
    readonly property color border: "#2a2640"
    readonly property color borderSubtle: "#16ffffff"
    readonly property color borderStrong: "#38ffffff"

    // Brand & interactive colors
    readonly property color accent: "#7b5bf5"
    readonly property color accentHover: "#8f73ff"
    readonly property color accentPressed: "#6444df"
    readonly property color accentSoft: "#337b5bf5"
    readonly property color facebookBlue: "#1877f2"
    readonly property color facebookBlueHover: "#2885fa"

    // Text colors
    readonly property color textPrimary: "#f4f5f8"
    readonly property color textSecondary: "#a8abbe"
    readonly property color textMuted: "#72768e"
    readonly property color textOnAccent: "#ffffff"
    readonly property color textOnLight: "#0c0b11"

    // Accessibility & semantic states
    readonly property color focusRing: "#e6ffffff"
    readonly property color success: "#22b365"
    readonly property color warning: "#f6c700"
    readonly property color danger: "#e5484d"
    readonly property color info: "#3b82f6"
    readonly property color imdbYellow: "#f5c518"
    readonly property color playerBackdrop: "#000000"

    // Typography (modular scale)
    readonly property string fontFamily: "Plus Jakarta Sans"
    readonly property int fontDisplay: 30
    readonly property int fontH1: 24
    readonly property int fontH2: 18
    readonly property int fontBody: 14
    readonly property int fontCaption: 12
    readonly property int fontMicro: 11

    // Spacing
    readonly property int spaceXxs: 4
    readonly property int spaceXs: 6
    readonly property int spaceSm: 8
    readonly property int spaceMd: 12
    readonly property int spaceLg: 16
    readonly property int spaceXl: 24
    readonly property int space2xl: 32

    // Radii
    readonly property int radiusSm: 6
    readonly property int radiusMd: 10
    readonly property int radiusLg: 14
    readonly property int radiusPill: 999

    // Layout metrics
    readonly property int railWidth: 68
    readonly property int topBarHeight: 64
    readonly property int controlHeight: 40
    readonly property int controlHeightLg: 46
    readonly property int cardWidth: 160
    readonly property int cardPosterHeight: 236
    readonly property int cardLandscapeWidth: 256
    readonly property int cardLandscapeHeight: 152
    readonly property int cardSquareHeight: 160
    readonly property int previewDrawerWidth: 340
    readonly property int detailsStreamsWidth: 380

    // Motion
    readonly property bool reducedMotion: false
    readonly property int animFast: 120
    readonly property int animNormal: 200
}
