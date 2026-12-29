pragma ComponentBehavior: Bound
import QtQuick
import "../theme"

// Repère du clavier, à poser dans le fond d'un contrôle.
Rectangle {
    anchors.fill: parent
    radius: Theme.radius
    color: "transparent"
    border.width: 1
    border.color: Theme.accent
}
