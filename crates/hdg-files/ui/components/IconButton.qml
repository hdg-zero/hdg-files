pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../theme"

// Bouton réduit à son pictogramme. `text` nomme l'action pour l'infobulle et les lecteurs d'écran.
AbstractButton {
    id: root

    // Une question par-dessus la fenêtre désactive tout sans rien estomper.
    property bool usable: true
    property string glyph: ""
    property int size: 16
    property bool active: false

    focusPolicy: Qt.TabFocus
    hoverEnabled: true
    implicitWidth: 30
    implicitHeight: 30
    enabled: usable
    opacity: usable ? 1 : 0.35
    Accessible.name: text
    Keys.onReturnPressed: click()
    Keys.onEnterPressed: click()

    Tip {
        visible: root.hovered && !root.pressed && root.text !== ""
        text: root.text
    }

    background: Rectangle {
        radius: Theme.radius
        color: root.pressed ? Theme.controlHover : root.hovered || root.active ? Theme.control : "transparent"

        FocusRing { visible: root.visualFocus }
    }
    contentItem: Item {
        Glyph {
            anchors.centerIn: parent
            text: root.glyph
            size: root.size
            color: root.active ? Theme.accent : root.hovered ? Theme.textPrimary : Theme.textSecondary
        }
    }
}
