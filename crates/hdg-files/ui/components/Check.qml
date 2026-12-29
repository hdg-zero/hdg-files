pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../services"
import "../theme"

// Case à cocher.
AbstractButton {
    id: root

    checkable: true
    focusPolicy: Qt.StrongFocus
    hoverEnabled: true
    implicitWidth: contentItem.implicitWidth
    implicitHeight: 26
    opacity: enabled ? 1 : 0.4
    Accessible.role: Accessible.CheckBox
    Accessible.name: text
    Accessible.checked: checked

    contentItem: Row {
        spacing: Theme.spacingSm

        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            width: 18
            height: 18
            radius: 5
            color: root.checked ? Theme.accent : root.hovered ? Theme.controlHover : Theme.control

            FocusRing {
                anchors.margins: -3
                radius: 8
                visible: root.visualFocus
            }
            Glyph {
                visible: root.checked
                anchors.centerIn: parent
                size: 13
                text: Glyphs.check
                color: Theme.accentInk
            }
        }
        UiText {
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, root.width > 0 ? root.width - 26 : implicitWidth)
            text: root.text
        }
    }
}
