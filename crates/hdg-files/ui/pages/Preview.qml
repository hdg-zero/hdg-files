pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../components"
import "../services"
import "../theme"

// Aperçu rapide : image, PDF, texte ou fiche. Les flèches passent à l'élément voisin ; dans un PDF,
// haut et bas le font défiler.
FocusScope {
    id: root

    readonly property var info: Bridge.preview
    readonly property bool large: info.kind === "image" || info.kind === "text" || paged
    readonly property bool paged: info.kind === "pdf"
    // Contenu qui défile, s'il y en a un.
    readonly property var scroller: paged ? pdf.item : text.item

    enabled: visible
    onVisibleChanged: visible && forceActiveFocus()

    Keys.onPressed: event => {
        switch (event.key) {
        case Qt.Key_Escape:
        case Qt.Key_Space:
            Bridge.request("preview-close");
            break;
        case Qt.Key_Up:
        case Qt.Key_Down:
            if (paged) {
                pdf.item?.scroll(event.key === Qt.Key_Down ? 0.15 : -0.15);
            } else {
                Bridge.request("preview-step", { by: event.key === Qt.Key_Down ? 1 : -1 });
            }
            break;
        case Qt.Key_Left:
            Bridge.request("preview-step", { by: -1 });
            break;
        case Qt.Key_Right:
            Bridge.request("preview-step", { by: 1 });
            break;
        case Qt.Key_PageUp:
        case Qt.Key_PageDown:
            scroller?.scroll(event.key === Qt.Key_PageDown ? 0.9 : -0.9);
            break;
        case Qt.Key_Home:
        case Qt.Key_End:
            pdf.item?.goTo(event.key === Qt.Key_End);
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
        width: Math.min(parent.width - 24, root.paged ? 980 : root.large ? 1100 : 420)
        height: Math.min(parent.height - 24, root.paged ? 1600 : root.large ? 800 : 320)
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
            text: (root.info.detail ?? "") + (root.paged && pdf.item ? qsTr(", page %1 sur %2").arg(pdf.item.current).arg(root.info.pages.length) : "")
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
                        contentY = Math.max(0, Math.min(contentHeight - height, contentY + pages * height));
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
            Loader {
                id: pdf
                anchors.fill: parent
                active: root.paged
                sourceComponent: PdfPages {
                    turn: root.info.turn ?? 0
                    ratios: root.info.pages ?? []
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
                UiText {
                    anchors.horizontalCenter: parent.horizontalCenter
                    visible: !!root.info.content
                    text: root.info.content ?? ""
                }
            }
        }
    }
}
