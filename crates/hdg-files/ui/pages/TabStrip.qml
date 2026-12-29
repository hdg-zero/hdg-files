pragma ComponentBehavior: Bound
import QtQuick
import "../components"
import "../services"
import "../theme"

// Onglets. Ils se glissent dans leur bande, vers une autre fenêtre, ou au-dehors pour en ouvrir une.
Item {
    id: root

    required property var window
    readonly property var tabs: window.view?.tabs ?? []
    readonly property real tabWidth: Math.min(240, (width - 14) / Math.max(1, tabs.length))
    readonly property string mime: "application/x-hdg-tab"
    // Rang où se poserait l'onglet glissé.
    property int slot: -1

    implicitHeight: 36
    clip: true

    Repeater {
        model: root.tabs.length

        Item {
            id: tab

            required property int index
            readonly property var info: root.tabs[index] ?? { id: 0, title: "", icon: "file", tip: "" }
            readonly property bool current: root.window.view?.page === info.id

            x: 7 + index * root.tabWidth
            width: root.tabWidth - 3
            height: 30
            Accessible.role: Accessible.PageTab
            Accessible.name: info.title

            Drag.dragType: Drag.Automatic
            Drag.supportedActions: Qt.MoveAction
            Drag.mimeData: ({ [root.mime]: String(info.id) })
            Drag.onDragFinished: action => {
                Drag.active = false;
                if (action === Qt.IgnoreAction) {
                    Bridge.request("detach-tab", { tab: info.id });
                }
            }

            Rectangle {
                anchors.fill: parent
                radius: Theme.radius
                color: tab.current ? Theme.control : mouse.containsMouse ? Theme.surface : "transparent"
            }
            Glyph {
                id: icon
                x: 7
                anchors.verticalCenter: parent.verticalCenter
                visible: root.tabWidth > 80
                size: 14
                text: Glyphs.of(tab.info.icon)
                color: tab.current ? Theme.accent : Theme.textSecondary
            }
            UiText {
                anchors.verticalCenter: parent.verticalCenter
                x: icon.visible ? 30 : 8
                width: parent.width - x - (close.visible ? 28 : 6)
                text: tab.info.title
                elide: Text.ElideMiddle
                secondary: !tab.current
            }
            MouseArea {
                id: mouse

                property point from

                anchors.fill: parent
                hoverEnabled: true
                acceptedButtons: Qt.LeftButton | Qt.MiddleButton
                onPressed: event => {
                    from = Qt.point(event.x, event.y);
                    if (event.button === Qt.LeftButton) {
                        Bridge.request("select-tab", { window: root.window.windowId, tab: tab.info.id });
                    }
                }
                onClicked: event => {
                    if (event.button === Qt.MiddleButton) {
                        Bridge.request("close-tab", { window: root.window.windowId, tab: tab.info.id });
                    }
                }
                onPositionChanged: event => {
                    if (pressedButtons & Qt.LeftButton && !tab.Drag.active
                            && Math.hypot(event.x - from.x, event.y - from.y) > Application.styleHints.startDragDistance) {
                        tab.Drag.active = true;
                    }
                }
            }
            IconButton {
                id: close
                visible: tab.current || mouse.containsMouse || hovered
                anchors.right: parent.right
                anchors.rightMargin: 3
                anchors.verticalCenter: parent.verticalCenter
                implicitWidth: 22
                implicitHeight: 22
                size: 13
                focusPolicy: Qt.NoFocus
                glyph: Glyphs.close
                text: qsTr("Fermer l'onglet (Ctrl+W)")
                onClicked: Bridge.request("close-tab", { window: root.window.windowId, tab: tab.info.id })
            }
            Tip {
                visible: mouse.containsMouse && !mouse.pressed
                text: tab.info.tip
            }
        }
    }

    Rectangle {
        visible: root.slot >= 0
        x: 5 + root.slot * root.tabWidth
        width: 2
        height: 30
        radius: 1
        color: Theme.accent
    }

    DropArea {
        anchors.fill: parent
        keys: [root.mime]
        onPositionChanged: drag => root.slot = Math.max(0, Math.min(root.tabs.length, Math.round((drag.x - 7) / root.tabWidth)))
        onExited: root.slot = -1
        onDropped: drop => {
            const id = Number(drop.getDataAsString(root.mime).replace(/\0/g, ""));
            const old = root.tabs.findIndex(tab => tab.id === id);
            // L'onglet quitte d'abord sa place : ceux qui le suivent avancent d'un rang.
            const index = old >= 0 && old < root.slot ? root.slot - 1 : root.slot;
            if (old !== index) {
                Bridge.request("move-tab", { tab: id, window: root.window.windowId, index: Math.max(0, index) });
            }
            drop.accept(Qt.MoveAction);
            root.slot = -1;
        }
    }
}
