pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../components"
import "../services"
import "../theme"

// Menu dessiné dans la fenêtre : il défile dans une petite tuile et se parcourt au clavier.
FocusScope {
    id: root

    property var menu: null
    property point anchor
    readonly property var items: menu?.items ?? []

    visible: menu !== null
    enabled: visible
    onMenuChanged: {
        if (menu !== null) {
            list.currentIndex = -1;
            measure();
            forceActiveFocus();
            list.positionViewAtBeginning();
        }
    }

    function measure() {
        const widest = texts => texts.reduce((width, text) => {
            metrics.text = text;
            return Math.max(width, metrics.advanceWidth);
        }, 0);
        box.wanted = widest(menu.items.map(item => item.label)) + widest(menu.items.map(item => item.key ?? "")) + 84;
    }

    function close() {
        Bridge.menu = null;
    }

    function pick(index) {
        const item = items[index];
        if (item?.enabled) {
            const id = menu.id;
            close();
            Bridge.request("pick", { menu: id, item: index });
        }
    }

    function step(from, delta) {
        for (let index = from + delta; index >= 0 && index < items.length; index += delta) {
            if (items[index].enabled) {
                list.currentIndex = index;
                list.positionViewAtIndex(index, ListView.Contain);
                return;
            }
        }
    }

    Keys.onPressed: event => {
        const letter = event.text.toLowerCase();
        if (event.key === Qt.Key_Escape || event.key === Qt.Key_Menu) {
            close();
        } else if (event.key === Qt.Key_Down || event.key === Qt.Key_Tab) {
            step(list.currentIndex, 1);
        } else if (event.key === Qt.Key_Up || event.key === Qt.Key_Backtab) {
            step(list.currentIndex < 0 ? items.length : list.currentIndex, -1);
        } else if (event.key === Qt.Key_Home) {
            step(-1, 1);
        } else if (event.key === Qt.Key_End) {
            step(items.length, -1);
        } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space) {
            pick(list.currentIndex);
        } else if (letter !== "") {
            // Première lettre : entrée suivante qui commence par elle.
            const count = items.length;
            for (let offset = 1; offset <= count; ++offset) {
                const index = (Math.max(-1, list.currentIndex) + offset) % count;
                if (items[index].enabled && items[index].label.toLowerCase().startsWith(letter)) {
                    list.currentIndex = index;
                    break;
                }
            }
        }
        event.accepted = true;
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.AllButtons
        hoverEnabled: true
        onPressed: root.close()
        onWheel: wheel => wheel.accepted = true
    }
    TextMetrics {
        id: metrics
        font.family: Theme.fontFamily
        font.pixelSize: Theme.fontSizeBody
    }

    Rectangle {
        id: box

        // Largeur du plus long libellé et de la plus longue touche.
        property real wanted: 0

        width: Math.min(root.width - 16, Math.max(200, wanted))
        height: Math.min(root.height - 16, list.contentHeight + 12)
        x: Math.max(8, Math.min(root.anchor.x, root.width - width - 8))
        y: Math.max(8, Math.min(root.anchor.y, root.height - height - 8))
        radius: Theme.radiusModal
        color: Theme.surface
        border.color: Theme.lineStrong
        Accessible.role: Accessible.PopupMenu

        ListView {
            id: list
            anchors.fill: parent
            anchors.margins: 6
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            acceptedButtons: Qt.NoButton
            model: root.items.length
            currentIndex: -1
            cacheBuffer: 2000
            ScrollBar.vertical: Bar {}

            delegate: Item {
                id: entry

                required property int index
                readonly property var info: root.items[index] ?? ({ label: "", enabled: false })
                readonly property int above: (info.first && index > 0 ? 9 : 0) + (info.heading ? 24 : 0)

                width: ListView.view.width
                height: 30 + above
                Accessible.role: Accessible.MenuItem
                Accessible.name: info.label

                Rectangle {
                    visible: !!entry.info.first && entry.index > 0
                    y: 4
                    x: 4
                    width: parent.width - 8
                    height: 1
                    color: Theme.line
                }
                UiText {
                    visible: !!entry.info.heading
                    x: 10
                    y: entry.above - 20
                    muted: true
                    font.pixelSize: Theme.fontSizeSmall
                    text: entry.info.heading ?? ""
                }
                Rectangle {
                    y: entry.above
                    width: parent.width
                    height: 30
                    radius: Theme.radius
                    color: list.currentIndex === entry.index ? Theme.controlHover : "transparent"
                    opacity: entry.info.enabled ? 1 : 0.4

                    Glyph {
                        visible: entry.info.check === true
                        x: 6
                        anchors.verticalCenter: parent.verticalCenter
                        size: 14
                        text: Glyphs.check
                        color: Theme.accent
                    }
                    UiText {
                        x: entry.info.check === null || entry.info.check === undefined ? 10 : 30
                        width: parent.width - x - key.implicitWidth - 20
                        anchors.verticalCenter: parent.verticalCenter
                        text: entry.info.label
                    }
                    UiText {
                        id: key
                        anchors.right: parent.right
                        anchors.rightMargin: 10
                        anchors.verticalCenter: parent.verticalCenter
                        muted: true
                        font.pixelSize: Theme.fontSizeSmall
                        text: entry.info.key ?? ""
                    }
                    MouseArea {
                        anchors.fill: parent
                        hoverEnabled: true
                        onPositionChanged: list.currentIndex = entry.info.enabled ? entry.index : -1
                        onClicked: root.pick(entry.index)
                    }
                }
            }
        }
    }
}
