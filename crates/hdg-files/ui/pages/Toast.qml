pragma ComponentBehavior: Bound
import QtQuick
import "../components"
import "../services"
import "../theme"

// Message en bas de la fenêtre. Un nouveau chasse le précédent.
Rectangle {
    id: root

    property bool undoable: false

    signal undo()

    function show(text, canUndo) {
        label.text = text;
        undoable = canUndo;
        visible = true;
        expiry.restart();
    }

    visible: false
    anchors.horizontalCenter: parent.horizontalCenter
    anchors.bottom: parent.bottom
    anchors.bottomMargin: 46
    width: row.width + 24
    height: Math.max(40, label.height + 20)
    radius: Theme.radiusModal
    color: Theme.surface
    border.color: Theme.lineStrong
    Accessible.role: Accessible.AlertMessage
    Accessible.name: label.text

    Timer {
        id: expiry
        interval: 5000
        // Sous la souris, le message reste lisible.
        onTriggered: hover.hovered ? restart() : root.visible = false
    }
    HoverHandler { id: hover }

    Row {
        id: row
        anchors.centerIn: parent
        spacing: Theme.spacingSm

        UiText {
            id: label
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, root.parent.width - 80 - (action.visible ? action.width : 0) - close.width)
            wrapMode: Text.Wrap
            maximumLineCount: 4
        }
        ActionButton {
            id: action
            visible: root.undoable
            anchors.verticalCenter: parent.verticalCenter
            text: qsTr("Annuler")
            onClicked: {
                root.visible = false;
                root.undo();
            }
        }
        IconButton {
            id: close
            anchors.verticalCenter: parent.verticalCenter
            implicitWidth: 24
            implicitHeight: 24
            size: 13
            glyph: Glyphs.close
            text: qsTr("Fermer")
            onClicked: root.visible = false
        }
    }
}
