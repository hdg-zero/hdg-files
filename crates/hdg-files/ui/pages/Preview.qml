pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../components"
import "../services"
import "../theme"

// Aperçu rapide : image, texte ou fiche. Les flèches passent à l'élément voisin.
FocusScope {
    id: root

    readonly property var info: Bridge.preview
    readonly property bool large: info.kind === "image" || info.kind === "text"

    enabled: visible
    onVisibleChanged: visible && forceActiveFocus()

    Keys.onPressed: event => {
        switch (event.key) {
        case Qt.Key_Escape:
        case Qt.Key_Space:
            Bridge.request("preview-close");
            break;
        case Qt.Key_Left:
        case Qt.Key_Up:
            Bridge.request("preview-step", { by: -1 });
            break;
        case Qt.Key_Right:
        case Qt.Key_Down:
            Bridge.request("preview-step", { by: 1 });
            break;
        case Qt.Key_PageUp:
        case Qt.Key_PageDown:
            text.item?.scroll(event.key === Qt.Key_PageDown ? 1 : -1);
            break;
        case Qt.Key_Return:
        case Qt.Key_Enter:
            Bridge.request("preview-open");
            break;
        default:
            return;
        }
        event.accepted = true;
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.scrim
        MouseArea {
            anchors.fill: parent
            hoverEnabled: true
            onClicked: Bridge.request("preview-close")
            onWheel: wheel => wheel.accepted = true
        }
    }
    Rectangle {
        anchors.centerIn: parent
        width: Math.min(parent.width - 24, root.large ? 1100 : 420)
        height: Math.min(parent.height - 24, root.large ? 800 : 320)
        radius: Theme.radiusModal
        color: Theme.panel
        border.color: Theme.lineStrong
        Accessible.role: Accessible.Dialog
        Accessible.name: root.info.name ?? ""

        MouseArea { anchors.fill: parent }

        UiText {
            x: 18
            y: 14
            width: parent.width - 36 - buttons.width
            text: root.info.name ?? ""
            font.weight: Font.Medium
            elide: Text.ElideMiddle
        }
        UiText {
            x: 18
            y: 33
            width: parent.width - 36 - buttons.width
            secondary: true
            font.pixelSize: Theme.fontSizeSmall
            text: root.info.detail ?? ""
        }
        Row {
            id: buttons
            anchors.right: parent.right
            anchors.rightMargin: 12
            y: 14
            spacing: 4

            ActionButton {
                text: qsTr("Ouvrir")
                onClicked: Bridge.request("preview-open")
            }
            IconButton {
                glyph: Glyphs.close
                text: qsTr("Fermer")
                onClicked: Bridge.request("preview-close")
            }
        }

        Item {
            id: body
            anchors.fill: parent
            anchors.topMargin: 60
            anchors.margins: 14

            Image {
                readonly property bool shrunk: implicitWidth > parent.width || implicitHeight > parent.height
                anchors.centerIn: parent
                width: shrunk ? parent.width : implicitWidth
                height: shrunk ? parent.height : implicitHeight
                visible: root.info.kind === "image"
                source: root.info.kind === "image" ? root.info.content : ""
                asynchronous: true
                // Le fichier est effacé avec l'aperçu : rien à garder.
                cache: false
                fillMode: Image.PreserveAspectFit
            }
            Loader {
                id: text
                anchors.fill: parent
                active: root.info.kind === "text"
                sourceComponent: Flickable {
                    id: flick
                    contentHeight: lines.implicitHeight
                    boundsBehavior: Flickable.StopAtBounds
                    clip: true
                    ScrollBar.vertical: Bar {}

                    function scroll(pages) {
                        contentY = Math.max(0, Math.min(contentHeight - height, contentY + pages * height * 0.9));
                    }

                    TextEdit {
                        id: lines
                        width: parent.width - 12
                        readOnly: true
                        selectByMouse: true
                        activeFocusOnPress: false
                        textFormat: TextEdit.PlainText
                        wrapMode: TextEdit.Wrap
                        text: root.info.kind === "text" ? root.info.content : ""
                        color: Theme.textPrimary
                        selectionColor: Theme.accent
                        selectedTextColor: Theme.accentInk
                        font.family: Theme.monoFontFamily
                        font.pixelSize: Theme.fontSizeBody
                        onTextChanged: flick.contentY = 0
                    }
                }
            }
            Column {
                anchors.centerIn: parent
                visible: root.info.kind === "card"
                spacing: Theme.spacingMd

                FileIcon {
                    anchors.horizontalCenter: parent.horizontalCenter
                    size: 96
                    row: root.info.icon ?? null
                }
                UiText {
                    anchors.horizontalCenter: parent.horizontalCenter
                    secondary: true
                    text: root.info.modified ?? ""
                }
            }
        }
    }
}
