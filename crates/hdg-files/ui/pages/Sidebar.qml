pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../components"
import "../services"
import "../theme"

// Emplacements : dossiers personnels, signets, volumes et réseau. Les signets se réordonnent à la souris.
Rectangle {
    id: root

    required property var window
    property var keyboard: null
    readonly property var places: Bridge.places
    readonly property var selected: window.view?.selected ?? null
    // Signet glissé, et trait où il se poserait.
    property int moved: -1
    property int slot: -1

    signal finished()

    width: 224
    color: Theme.canvas

    function focusCurrent() {
        const index = places.findIndex(place => place.id === selected);
        list.currentIndex = index >= 0 ? index : 0;
        list.forceActiveFocus(Qt.TabFocusReason);
    }

    // Rangs entre lesquels un signet peut aller : ceux de son groupe.
    function bounds() {
        const marks = places.map((place, index) => place.bookmark ? index : -1).filter(index => index >= 0);
        return [marks[0], marks[marks.length - 1] + 1];
    }

    function release() {
        if (moved >= 0 && slot >= 0 && slot !== moved && slot !== moved + 1) {
            const after = slot > moved;
            Bridge.request("move-place", {
                place: places[moved].id, anchor: places[after ? slot - 1 : slot].id, after: after
            });
        }
        moved = slot = -1;
    }

    Rectangle {
        anchors.right: parent.right
        width: 1
        height: parent.height
        color: Theme.line
    }

    ListView {
        id: list
        anchors.fill: parent
        anchors.rightMargin: 1
        topMargin: 8
        bottomMargin: 8
        boundsBehavior: Flickable.StopAtBounds
        acceptedButtons: Qt.NoButton
        clip: true
        activeFocusOnTab: true
        model: root.places.length
        currentIndex: 0
        highlightFollowsCurrentItem: false
        ScrollBar.vertical: Bar {}
        Accessible.role: Accessible.List
        Accessible.name: qsTr("Emplacements")

        function step(delta) {
            let index = currentIndex + delta;
            while (index >= 0 && index < count && root.places[index].section !== undefined) {
                index += delta;
            }
            if (index >= 0 && index < count) {
                currentIndex = index;
                positionViewAtIndex(index, ListView.Contain);
            }
        }

        function open(newTab) {
            const place = root.places[currentIndex];
            if (place && place.section === undefined) {
                Bridge.request("open-place", { window: root.window.windowId, place: place.id, new_tab: newTab });
            }
        }

        Keys.onDownPressed: step(1)
        Keys.onUpPressed: step(-1)
        Keys.onSpacePressed: open(false)
        Keys.onReturnPressed: event => open((event.modifiers & Qt.ControlModifier) !== 0)
        Keys.onEnterPressed: open(false)
        Keys.onEscapePressed: root.finished()
        Keys.onPressed: event => {
            const place = root.places[currentIndex];
            if (event.key === Qt.Key_F2 && place?.bookmark && root.window.manager) {
                Bridge.request("rename-place", { window: root.window.windowId, place: place.id });
            } else if (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && event.modifiers & Qt.ShiftModifier)) {
                const item = itemAtIndex(currentIndex);
                root.window.openMenu({ sidebar: place.id }, item.mapToItem(null, 40, item.height));
            } else {
                return;
            }
            event.accepted = true;
        }

        delegate: Item {
            id: entry

            required property int index
            readonly property var info: root.places[index] ?? ({})
            readonly property bool heading: info.section !== undefined
            readonly property bool current: !heading && root.selected === info.id

            width: ListView.view.width
            height: heading ? (info.section === "" ? 13 : 32) : 32
            Accessible.role: heading ? Accessible.StaticText : Accessible.ListItem
            Accessible.name: info.title ?? info.section ?? ""

            UiText {
                visible: entry.heading
                x: 17
                width: parent.width - 34
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 5
                muted: true
                font.pixelSize: Theme.fontSizeSmall
                text: entry.info.section ?? ""
            }
            Rectangle {
                visible: !entry.heading
                anchors.fill: parent
                anchors.leftMargin: 7
                anchors.rightMargin: 7
                anchors.bottomMargin: 1
                radius: Theme.radius
                color: drop.accepts ? Theme.selection
                    : entry.current ? (mouse.containsMouse ? Theme.placeHover : Theme.place)
                    : mouse.containsMouse ? Theme.surface : "transparent"
                border.width: drop.accepts || (list.activeFocus && list.currentIndex === entry.index) ? 1 : 0
                border.color: Theme.accent
            }
            Glyph {
                visible: !entry.heading
                x: 14
                anchors.verticalCenter: parent.verticalCenter
                opacity: entry.info.missing ? 0.5 : 1
                text: visible ? Glyphs.of(entry.info.icon) : ""
                color: entry.current ? Theme.accent : Theme.textSecondary
            }
            UiText {
                id: title
                visible: !entry.heading
                x: 42
                width: parent.width - x - (eject.visible ? 42 : 16)
                anchors.verticalCenter: parent.verticalCenter
                opacity: entry.info.missing ? 0.5 : 1
                text: entry.info.title ?? ""
            }
            MouseArea {
                id: mouse

                property real from: 0

                enabled: !entry.heading
                anchors.fill: parent
                hoverEnabled: true
                acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
                onPressed: event => {
                    from = event.y;
                    if (event.button === Qt.RightButton) {
                        root.window.openMenu({ sidebar: entry.info.id }, mapToItem(null, event.x, event.y));
                    }
                }
                onClicked: event => {
                    if (event.button !== Qt.RightButton && root.moved < 0) {
                        Bridge.request("open-place", {
                            window: root.window.windowId, place: entry.info.id,
                            new_tab: event.button === Qt.MiddleButton || (event.modifiers & Qt.ControlModifier) !== 0
                        });
                    }
                }
                onPositionChanged: event => {
                    if (!(pressedButtons & Qt.LeftButton) || !entry.info.bookmark || !root.window.manager) {
                        return;
                    }
                    if (root.moved < 0 && Math.abs(event.y - from) > Application.styleHints.startDragDistance) {
                        root.moved = entry.index;
                        preventStealing = true;
                    }
                    if (root.moved >= 0) {
                        const [first, last] = root.bounds();
                        const y = mapToItem(list.contentItem, 0, event.y).y - list.itemAtIndex(first).y;
                        root.slot = Math.max(first, Math.min(last, first + Math.round(y / entry.height)));
                    }
                }
                onReleased: Qt.callLater(root.release)
                onCanceled: root.moved = root.slot = -1
            }
            TapHandler {
                enabled: !entry.heading
                acceptedDevices: PointerDevice.TouchScreen
                onLongPressed: root.window.openMenu({ sidebar: entry.info.id }, entry.mapToItem(null, point.position))
            }
            Tip {
                visible: mouse.containsMouse && !mouse.pressed && text !== ""
                text: entry.info.tip ?? ""
            }
            Rectangle {
                visible: root.slot >= 0 && (root.slot === entry.index || (root.slot === entry.index + 1 && !root.places[root.slot]?.bookmark))
                x: 12
                y: root.slot === entry.index ? -1 : parent.height - 2
                width: parent.width - 24
                height: 2
                radius: 1
                color: Theme.accent
            }
            IconButton {
                id: eject
                visible: !!entry.info.eject
                anchors.right: parent.right
                anchors.rightMargin: 9
                anchors.verticalCenter: parent.verticalCenter
                implicitWidth: 26
                implicitHeight: 26
                size: 14
                focusPolicy: Qt.NoFocus
                glyph: Glyphs.eject
                text: entry.info.eject ?? ""
                onClicked: Bridge.request("eject-place", { window: root.window.windowId, place: entry.info.id })
            }
            DropZone {
                id: drop
                anchors.fill: parent
                active: !entry.heading && root.window.manager
                windowId: root.window.windowId
                keyboard: root.keyboard
                target: () => ({ sidebar: entry.info.id })
            }
        }
    }
}
