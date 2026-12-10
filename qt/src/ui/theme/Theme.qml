pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Stremio

QtObject {
    id: theme

    // OS accessibility preferences (Qt 6.12 hints from Windows 11 / Wayland)
    readonly property bool highContrast: ThemeHelper.systemHighContrast
    readonly property bool reducedMotion: ThemeHelper.systemReducedMotion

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

    // Translucent overlays & borders (opaque, higher-contrast in highContrast mode)
    readonly property color overlay: theme.highContrast ? "#ff181625" : "#12ffffff"
    readonly property color overlayHover: theme.highContrast ? "#ff221f34" : "#1cffffff"
    readonly property color overlayPressed: theme.highContrast ? "#ff2c2844" : "#28ffffff"
    readonly property color scrim: theme.highContrast ? "#ff000000" : "#b3000000"
    readonly property color panelScrim: theme.highContrast ? "#ff13111c" : "#d9161423"
    readonly property color border: theme.highContrast ? "#ff7d8199" : "#2a2640"
    readonly property color borderSubtle: theme.highContrast ? "#ff555a70" : "#16ffffff"
    readonly property color borderStrong: theme.highContrast ? "#ffa2a7bd" : "#38ffffff"
    readonly property int borderWidth: theme.highContrast ? 2 : 1

    // Brand & interactive colors
    readonly property color accent: "#7b5bf5"
    readonly property color accentHover: "#8f73ff"
    readonly property color accentPressed: "#6444df"
    readonly property color accentSoft: theme.highContrast ? "#ff32275c" : "#337b5bf5"
    readonly property color facebookBlue: "#1877f2"
    readonly property color facebookBlueHover: "#2885fa"

    // Text colors (muted tokens boosted to high contrast against surfaces)
    readonly property color textPrimary: "#f4f5f8"
    readonly property color textSecondary: theme.highContrast ? "#d9dce8" : "#a8abbe"
    readonly property color textMuted: theme.highContrast ? "#b6bacd" : "#8a8ea3"
    readonly property color textOnAccent: "#ffffff"
    readonly property color textOnLight: "#0c0b11"

    // Accessibility & semantic states. White stays distinct from the
    // accent fill of primary buttons and checked checkboxes (an accent
    // ring would blend into them); high contrast keeps the wider ring.
    readonly property color focusRingColor: "#FFFFFF"
    readonly property int focusRingWidth: theme.highContrast ? 3 : 2
    readonly property color focusRing: theme.focusRingColor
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

    // Motion (durations collapse to 0 when the OS requests reduced motion)
    readonly property int animFast: theme.reducedMotion ? 0 : 120
    readonly property int animNormal: theme.reducedMotion ? 0 : 200
}
