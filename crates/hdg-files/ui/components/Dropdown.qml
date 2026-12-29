pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../services"
import "../theme"

// Liste déroulante. Les textes longs sont abrégés ; une lettre saisie va au choix qui commence par elle.
ComboBox {
    id: root

    property string label: ""

    implicitWidth: 180
    implicitHeight: 32
    leftPadding: 10
    rightPadding: 28
    opacity: enabled ? 1 : 0.4
    focusPolicy: Qt.StrongFocus
    Accessible.name: label
    Keys.onReturnPressed: popup.open()

    contentItem: UiText {
        text: root.displayText
        verticalAlignment: Text.AlignVCenter
    }
    indicator: Glyph {
        x: root.width - width - 6
        anchors.verticalCenter: parent.verticalCenter
        size: 14
        text: Glyphs.expand
    }
    background: Rectangle {
        radius: Theme.radius
        color: root.hovered || root.down ? Theme.controlHover : Theme.control

        FocusRing { visible: root.visualFocus }
    }
    delegate: ItemDelegate {
        id: choice

        required property int index
        required property var modelData

        width: ListView.view.width
        implicitHeight: 30
        leftPadding: 10
        highlighted: root.highlightedIndex === index
        contentItem: UiText {
            text: choice.modelData
            color: choice.index === root.currentIndex ? Theme.accent : Theme.textPrimary
            verticalAlignment: Text.AlignVCenter
        }
        background: Rectangle {
            radius: Theme.radius - 3
            color: choice.highlighted ? Theme.controlHover : "transparent"
        }
    }
    popup: Popup {
        y: root.height + 4
        width: Math.max(root.width, 160)
        height: Math.min(contentItem.implicitHeight + 10, 320)
        margins: 8
        padding: 5
        contentItem: ListView {
            clip: true
            implicitHeight: contentHeight
            model: root.popup.visible ? root.delegateModel : null
            currentIndex: root.highlightedIndex
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: Bar {}
        }
        background: Rectangle {
            radius: Theme.radius
            color: Theme.surface
            border.color: Theme.lineStrong
        }
    }
}
