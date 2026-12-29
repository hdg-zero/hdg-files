pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../theme"

// Interrupteur.
AbstractButton {
    id: root

    checkable: true
    focusPolicy: Qt.StrongFocus
    implicitWidth: 36
    implicitHeight: 20
    opacity: enabled ? 1 : 0.4
    Accessible.role: Accessible.CheckBox
    Accessible.name: text
    Accessible.checked: checked
    Keys.onReturnPressed: click()
    Keys.onEnterPressed: click()

    background: Rectangle {
        radius: height / 2
        color: root.checked ? Theme.accent : Theme.controlHover

        FocusRing {
            anchors.margins: -3
            radius: height / 2
            visible: root.visualFocus
        }
    }
    contentItem: Item {
        Rectangle {
            width: 12
            height: 12
            y: 4
            x: root.checked ? 20 : 4
            radius: 6
            color: root.checked ? Theme.accentInk : Theme.textSecondary

            Behavior on x { NumberAnimation { duration: Theme.animDuration; easing.type: Easing.OutCubic } }
        }
    }
}
