pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import "../services"
import "../theme"

// Icône ou vignette d'un élément. Un dossier porte la couleur d'accent et le pictogramme de son rôle.
Item {
    id: root

    // Ligne envoyée par le programme : icon, folder, themed, thumb, emblem.
    property var row: null
    property int size: 48
    readonly property string thumb: row?.thumb ?? ""
    readonly property string kind: row?.icon ?? ""
    readonly property string theme: {
        for (const name of row?.themed ?? []) {
            const path = Quickshell.iconPath(name, true);
            if (path !== "") {
                return path;
            }
        }
        return "";
    }
    // Petite, une page dessinée serait illisible : le pictogramme seul.
    readonly property bool tiny: size < 32

    readonly property var inks: ({
        image: Theme.success, audio: Theme.warning, video: Theme.warning, pdf: Theme.danger,
        broken: Theme.danger, archive: Theme.warning, sheet: Theme.success, slides: Theme.warning,
        code: Theme.accent, script: Theme.accent, program: Theme.accent
    })

    implicitWidth: size
    implicitHeight: size
    Accessible.ignored: true

    Loader {
        anchors.centerIn: parent
        active: root.row !== null
        sourceComponent: root.thumb !== "" ? picture : root.theme !== "" ? themed : root.row?.folder ? folder : page
    }

    Rectangle {
        visible: !!root.row?.emblem && !root.tiny
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        width: root.size < 64 ? 16 : 20
        height: width
        radius: width / 2
        color: Theme.canvas

        Glyph {
            anchors.centerIn: parent
            size: parent.width - 6
            text: root.row?.emblem ? Glyphs.of(root.row.emblem) : ""
            color: Theme.textPrimary
        }
    }

    Component {
        id: picture
        Image {
            readonly property bool large: implicitWidth > root.size || implicitHeight > root.size

            width: large ? root.size : implicitWidth
            height: large ? root.size : implicitHeight
            source: root.thumb
            asynchronous: true
            fillMode: Image.PreserveAspectFit
            sourceSize: Qt.size(root.size * Screen.devicePixelRatio, root.size * Screen.devicePixelRatio)
        }
    }
    Component {
        id: themed
        Image {
            width: root.size
            height: root.size
            source: root.theme
            sourceSize: Qt.size(root.size * Screen.devicePixelRatio, root.size * Screen.devicePixelRatio)
        }
    }
    Component {
        id: folder
        Image {
            width: root.size
            height: root.size
            source: Bridge.config.folder ?? ""
            sourceSize: Qt.size(root.size * Screen.devicePixelRatio, root.size * Screen.devicePixelRatio)

            Glyph {
                visible: root.kind !== "" && !root.tiny
                anchors.centerIn: parent
                anchors.verticalCenterOffset: root.size * 0.1
                size: root.size * 0.32
                text: visible ? Glyphs.of(root.kind) : ""
                color: Bridge.config.ink
            }
        }
    }
    Component {
        id: page
        Item {
            width: root.size
            height: root.size

            Rectangle {
                visible: !root.tiny
                anchors.centerIn: parent
                width: Math.round(root.size * 0.7)
                height: Math.round(root.size * 0.88)
                radius: Math.max(3, root.size * 0.08)
                color: Theme.control
                border.color: Theme.lineStrong
            }
            Glyph {
                anchors.centerIn: parent
                size: root.size * (root.tiny ? 0.85 : 0.38)
                text: Glyphs.of(root.kind)
                color: root.inks[root.kind] ?? Theme.textSecondary
            }
        }
    }
}
