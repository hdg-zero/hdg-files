pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../theme"

// Infobulle. Un nom de fichier peut contenir du balisage : il est affiché tel quel.
ToolTip {
    id: root

    delay: 500
    padding: 8
    contentItem: UiText {
        text: root.text
        font.pixelSize: Theme.fontSizeSmall
        // Un nom sans espace est coupé plutôt que de sortir de la fenêtre.
        width: Math.min(implicitWidth, 360)
        wrapMode: Text.Wrap
        maximumLineCount: 8
    }
    background: Rectangle {
        radius: Theme.radius
        color: Theme.controlHover
    }
}
