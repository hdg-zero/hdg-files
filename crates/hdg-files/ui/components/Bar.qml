pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../theme"

// Barre de défilement, élargie au survol.
ScrollBar {
    id: root

    width: 10
    minimumSize: 0.05
    contentItem: Rectangle {
        implicitWidth: 10
        color: "transparent"
        visible: root.size < 1

        Rectangle {
            anchors.right: parent.right
            anchors.rightMargin: 2
            width: root.hovered || root.pressed ? 7 : 4
            height: parent.height
            radius: width / 2
            color: root.pressed ? Theme.textMuted : Theme.lineStrong
        }
    }
}
