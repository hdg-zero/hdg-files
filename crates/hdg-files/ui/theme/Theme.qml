pragma Singleton
import QtQuick
import Quickshell
import "../services"

// Thème « Verre noir » : fond noir pur, hiérarchie par l'espacement, accent réservé aux états.
// Palette de hdg-audio et hdg-nm ; aucune couleur n'est écrite ailleurs.
// Avec le réglage « Système », les mêmes rôles suivent le mode clair ou sombre du bureau.
Singleton {
    id: root

    readonly property bool system: Bridge.config.system
    readonly property bool light: system && Bridge.config.light

    function pick(glass, dark, bright) {
        return light ? bright : system ? dark : glass;
    }

    // --- Fonds -------------------------------------------------------------------------
    readonly property color canvas: pick("#000000", "#1c1d1f", "#fafafb")
    // Dialogue, barre de chemin.
    readonly property color panel: pick("#080a0c", "#242629", "#ffffff")
    // Ligne survolée, menu, message.
    readonly property color surface: pick("#0c1013", "#2b2d31", "#f0f1f3")
    readonly property color control: pick("#181d22", "#35383d", "#e4e6e9")
    readonly property color controlHover: pick("#242b31", "#41454b", "#d7dade")
    readonly property color line: pick("#1b2126", "#35383d", "#dcdfe3")
    readonly property color lineStrong: pick("#2b333a", "#474b52", "#c6cbd1")
    readonly property color scrim: Qt.rgba(0, 0, 0, light ? 0.35 : 0.72)

    // --- Texte -------------------------------------------------------------------------
    readonly property color textPrimary: pick("#eef1f4", "#f2f3f5", "#1b1e21")
    readonly property color textSecondary: pick("#9aa6b0", "#aab1b9", "#565f68")
    readonly property color textMuted: pick("#788691", "#8a929b", "#6d757e")

    // --- Accent et états ---------------------------------------------------------------
    readonly property color accent: pick(Bridge.config.accent, "#8fb8ff", "#2f66c4")
    readonly property color accentHover: Qt.lighter(accent, 1.12)
    readonly property color accentInk: pick("#0a0e11", "#0a0e11", "#ffffff")
    readonly property color danger: pick("#e8928c", "#e8928c", "#b3362d")
    readonly property color warning: pick("#e2bd8f", "#e2bd8f", "#8a5a10")
    readonly property color success: pick("#9fcbb0", "#9fcbb0", "#2c7a4b")

    function tint(alpha) {
        return Qt.rgba(accent.r, accent.g, accent.b, alpha);
    }
    readonly property color selection: tint(0.20)
    readonly property color selectionHover: tint(0.27)
    readonly property color selectionLine: tint(0.45)
    readonly property color band: tint(0.14)
    // Emplacement affiché, dans la barre latérale : fond seul.
    readonly property color place: pick("#11171c", "#303338", "#e6e8eb")
    readonly property color placeHover: pick("#171f26", "#383c42", "#dde0e4")

    // --- Typographie -------------------------------------------------------------------
    readonly property string fontFamily: "Inter"
    readonly property string monoFontFamily: "JetBrainsMono Nerd Font"
    readonly property int fontSizeSmall: 12
    readonly property int fontSizeBody: 13
    readonly property int fontSizeHeading: 16

    // --- Espacements -------------------------------------------------------------------
    readonly property int spacingXs: 4
    readonly property int spacingSm: 8
    readonly property int spacingMd: 14
    readonly property int spacingLg: 20

    readonly property real radius: 9
    readonly property real radiusModal: 14

    readonly property int animDuration: 120
}
