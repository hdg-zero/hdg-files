pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../theme"

// Bouton. `primary` : l'action attendue ; `danger` : ce qui ne se défait pas.
AbstractButton {
    id: root

    // Une question par-dessus la fenêtre désactive tout sans rien estomper.
    property bool usable: true
    property bool primary: false
    property bool danger: false
    readonly property bool lit: hovered || pressed
    readonly property color ink: primary ? Theme.accentInk : danger ? Theme.danger : Theme.textPrimary

    focusPolicy: Qt.StrongFocus
    hoverEnabled: true
    leftPadding: 13
    rightPadding: 13
    implicitHeight: 30
    enabled: usable
    opacity: usable ? 1 : 0.4
    Accessible.name: text
    Keys.onReturnPressed: click()
    Keys.onEnterPressed: click()

    background: Rectangle {
        radius: Theme.radius
        color: root.primary ? (root.lit ? Theme.accentHover : Theme.accent)
            : root.lit ? Theme.controlHover : Theme.control

        FocusRing {
            anchors.margins: root.primary ? -3 : 0
            radius: Theme.radius - anchors.margins
            visible: root.visualFocus
        }
    }
    contentItem: UiText {
        text: root.text
        color: root.ink
        font.weight: root.primary ? Font.Medium : Font.Normal
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
}
