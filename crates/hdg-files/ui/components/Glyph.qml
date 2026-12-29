pragma ComponentBehavior: Bound
import QtQuick
import "../theme"

// Pictogramme de la Nerd Font, centré dans un carré de taille fixe : les glyphes ont des largeurs inégales.
Item {
    id: root

    property string text: ""
    property int size: 16
    property color color: Theme.textSecondary

    implicitWidth: Math.ceil(size * 1.25)
    implicitHeight: implicitWidth
    Accessible.ignored: true

    Text {
        anchors.centerIn: parent
        text: root.text
        color: root.color
        font.family: Theme.monoFontFamily
        font.pixelSize: root.size
        textFormat: Text.PlainText
    }
}
