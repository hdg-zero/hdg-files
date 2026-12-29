pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import "../services"
import "../theme"

// Champ de saisie d'une ligne. Son contour n'apparaît qu'avec la saisie ou une erreur. `masked` cache un mot de passe, avec un bouton pour le montrer.
TextField {
    id: root

    property bool masked: false
    property bool revealed: false
    property bool faulty: false

    Layout.fillWidth: true
    implicitHeight: 32
    leftPadding: 10
    rightPadding: masked ? 36 : 10
    echoMode: masked && !revealed ? TextInput.Password : TextInput.Normal
    inputMethodHints: masked ? Qt.ImhSensitiveData | Qt.ImhNoPredictiveText : Qt.ImhNoPredictiveText
    selectByMouse: true
    opacity: enabled ? 1 : 0.4
    color: Theme.textPrimary
    placeholderTextColor: Theme.textMuted
    selectionColor: Theme.accent
    selectedTextColor: Theme.accentInk
    font.family: Theme.fontFamily
    font.pixelSize: Theme.fontSizeBody

    background: Rectangle {
        radius: Theme.radius
        color: Theme.control
        border.width: root.faulty || root.activeFocus ? 1 : 0
        border.color: root.faulty ? Theme.danger : Theme.accent
    }

    IconButton {
        visible: root.masked
        anchors.right: parent.right
        anchors.rightMargin: 2
        anchors.verticalCenter: parent.verticalCenter
        glyph: root.revealed ? Glyphs.hide : Glyphs.show
        text: root.revealed ? qsTr("Masquer") : qsTr("Montrer")
        onClicked: root.revealed = !root.revealed
    }
}
