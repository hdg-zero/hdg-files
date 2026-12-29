pragma ComponentBehavior: Bound
import QtQuick
import "../theme"

// Texte de l'interface.
Text {
    property bool secondary: false
    property bool muted: false

    color: muted ? Theme.textMuted : secondary ? Theme.textSecondary : Theme.textPrimary
    font.family: Theme.fontFamily
    font.pixelSize: Theme.fontSizeBody
    elide: Text.ElideRight
    // Les noms de fichiers viennent de l'extérieur : jamais de balisage.
    textFormat: Text.PlainText
}
