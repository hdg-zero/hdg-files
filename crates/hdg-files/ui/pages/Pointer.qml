pragma ComponentBehavior: Bound
import QtQuick
import "../components"
import "../services"
import "../theme"

// Souris dans la vue : clics, sélection au rectangle et départ d'un glissement.
MouseArea {
    id: root

    required property var files
    required property var view

    property point from
    // Élément pressé, encore sélectionné avec d'autres : on ne tranche qu'au relâchement.
    property bool pending: false
    property int pressed0: -1
    property bool drags: false
    // Tracé au rectangle : dernière étendue envoyée.
    property bool banding: false
    property string extent: ""
    property point tip
    property bool lifting: false
    readonly property int startDistance: Application.styleHints.startDragDistance

    hoverEnabled: true
    acceptedButtons: Qt.LeftButton | Qt.RightButton | Qt.MiddleButton | Qt.BackButton | Qt.ForwardButton

    function page() {
        return files.page.pageId;
    }

    // Rang de l'élément à la position donnée, ou -1. Le fond entre les éléments n'en est pas un.
    function at(x, y) {
        y -= view.pad;
        const row = Math.floor(y / view.cellHeight);
        const column = Math.floor(x / view.cellWidth);
        const index = row * view.across + column;
        if (row < 0 || column < 0 || column >= view.across || index >= view.count) {
            return -1;
        }
        const cell = view.itemAtIndex(index);
        const inX = x - column * view.cellWidth;
        const edge = files.grid ? 3 : 0;
        const tall = cell?.tileHeight ?? view.cellHeight;
        return inX >= edge && inX <= view.cellWidth - edge && y - row * view.cellHeight <= tall ? index : -1;
    }

    function select(index, event) {
        Bridge.request("press", {
            page: page(), index: index, ctrl: (event.modifiers & Qt.ControlModifier) !== 0,
            shift: (event.modifiers & Qt.ShiftModifier) !== 0
        });
    }

    onPressed: event => {
        const point = Qt.point(event.x, event.y);
        const index = at(point.x, point.y);
        files.takeFocus();
        view.led = false;
        banding = pending = drags = false;
        from = tip = point;
        pressed0 = index;
        switch (event.button) {
        case Qt.BackButton:
            files.window.action("go-back");
            break;
        case Qt.ForwardButton:
            files.window.action("go-forward");
            break;
        case Qt.MiddleButton:
            if (index >= 0) {
                Bridge.request("open", { page: page(), index: index, new_tab: true });
            }
            break;
        case Qt.RightButton:
            files.window.openMenu(index >= 0 ? { item: index } : "background", mapToItem(null, event.x, event.y));
            break;
        default: {
            const plain = !(event.modifiers & (Qt.ControlModifier | Qt.ShiftModifier));
            // Dans la liste, seule la colonne du nom se glisse : le reste trace un rectangle.
            drags = index >= 0 && files.window.manager && (files.grid || point.x < files.nameEnd - view.x);
            if (index < 0) {
                if (plain) {
                    Bridge.request("clear-selection", { page: page() });
                }
            } else if (plain && files.page.selected(index)) {
                pending = true;
            } else {
                select(index, event);
            }
        }
        }
    }
    onPositionChanged: event => {
        const point = Qt.point(event.x, event.y);
        view.pointed = banding ? -1 : at(point.x, point.y);
        if (!(pressedButtons & Qt.LeftButton) || lifting) {
            return;
        }
        tip = point;
        if (banding) {
            trace(event.modifiers);
        } else if (Math.hypot(point.x - from.x, point.y - from.y) > startDistance) {
            pending = false;
            if (drags) {
                lift();
            } else if (files.info.multiple) {
                banding = true;
                extent = "";
                trace(event.modifiers);
            }
        }
    }
    onReleased: event => {
        if (event.button === Qt.LeftButton && !banding && pressed0 >= 0) {
            if (pending) {
                select(pressed0, event);
            }
            if (Bridge.config.singleClick && files.window.manager && !(event.modifiers & (Qt.ControlModifier | Qt.ShiftModifier))) {
                Bridge.request("open", { page: page(), index: pressed0, new_tab: false });
            }
        }
        banding = pending = lifting = false;
    }
    onDoubleClicked: event => {
        pending = false;
        if (event.button === Qt.LeftButton && pressed0 >= 0 && !(Bridge.config.singleClick && files.window.manager)) {
            Bridge.request("open", { page: page(), index: pressed0, new_tab: false });
            pressed0 = -1;
        }
    }
    onExited: view.pointed = -1
    onCanceled: banding = pending = false

    TapHandler {
        acceptedDevices: PointerDevice.TouchScreen
        onLongPressed: {
            const point = this.point.position;
            const index = root.at(point.x, point.y);
            root.files.window.openMenu(index >= 0 ? { item: index } : "background", root.mapToItem(null, this.point.position));
        }
    }

    // ── Rectangle ─────────────────────────────────────────────────────────────────────────────

    function trace(modifiers) {
        const cell = value => Math.max(0, value);
        const rows = [Math.min(from.y, tip.y), Math.max(from.y, tip.y)].map(v => cell(Math.floor((v - view.pad) / view.cellHeight)));
        const columns = [Math.min(from.x, tip.x), Math.max(from.x, tip.x)].map(v => cell(Math.floor(v / view.cellWidth)));
        const text = `${rows} ${columns}`;
        if (text !== extent) {
            Bridge.request("band", {
                page: page(), start: extent === "", add: (modifiers & (Qt.ControlModifier | Qt.ShiftModifier)) !== 0,
                rows: rows, columns: columns, width: view.across
            });
            extent = text;
        }
    }

    Rectangle {
        visible: root.banding
        x: Math.min(root.from.x, root.tip.x)
        y: Math.min(root.from.y, root.tip.y)
        width: Math.abs(root.tip.x - root.from.x)
        height: Math.abs(root.tip.y - root.from.y)
        radius: 4
        color: Theme.band
        border.color: Theme.accent
    }
    // Au bord de la vue, le tracé fait défiler les fichiers.
    Timer {
        running: root.banding
        interval: 16
        repeat: true
        onTriggered: {
            const y = root.tip.y - root.view.contentY;
            const speed = y < 24 ? y - 24 : y > root.view.height - 24 ? y - root.view.height + 24 : 0;
            const old = root.view.contentY;
            root.view.scrollTo(old + Math.max(-30, Math.min(30, speed / 2)));
            const moved = root.view.contentY - old;
            if (moved !== 0) {
                root.tip = Qt.point(root.tip.x, root.tip.y + moved);
                root.trace(Qt.ControlModifier);
            }
        }
    }

    // ── Glissement ────────────────────────────────────────────────────────────────────────────

    // Le programme donne les adresses ; le glissement part à sa réponse, si le bouton tient encore.
    function lift() {
        lifting = true;
        Bridge.request("drag", { page: page() });
    }

    Connections {
        target: Bridge
        function onTold(news) {
            if (news.type !== "drag" || !root.lifting || news.page !== root.files.page?.pageId) {
                return;
            }
            const data = { "text/uri-list": news.uris.join("\r\n") + "\r\n" };
            if (news.transfer) {
                data["application/vnd.portal.filetransfer"] = news.transfer;
            }
            carrier.Drag.mimeData = data;
            badge.grabToImage(result => {
                if (root.lifting && root.pressed) {
                    carrier.Drag.imageSource = result.url;
                    root.view.pointed = -1;
                    carrier.Drag.active = true;
                }
            });
        }
    }
    Item {
        id: carrier
        Drag.dragType: Drag.Automatic
        Drag.supportedActions: Qt.CopyAction | Qt.MoveAction
        Drag.proposedAction: Qt.MoveAction
        Drag.hotSpot: Qt.point(-8, -8)
        Drag.onDragFinished: {
            Drag.active = false;
            root.lifting = false;
        }
    }
    // Image du glissement : le premier élément, et leur nombre.
    Item {
        width: 0
        height: 0
        clip: true
        Row {
            id: badge
            spacing: 6
            FileIcon {
                size: 48
                row: root.lifting ? root.files.page?.row(root.pressed0) ?? null : null
            }
            Rectangle {
                visible: (root.files.page?.marks.selected ?? 0) > 1
                anchors.verticalCenter: parent.verticalCenter
                width: number.width + 16
                height: 24
                radius: 12
                color: Theme.accent
                UiText {
                    id: number
                    anchors.centerIn: parent
                    text: root.files.page?.marks.selected ?? ""
                    color: Theme.accentInk
                }
            }
        }
    }

    // Nom entier d'un élément dont le nom est coupé.
    Tip {
        readonly property var cell: root.view.pointed >= 0 ? root.view.itemAtIndex(root.view.pointed) : null
        x: root.mouseX + 12
        y: root.mouseY + 18
        visible: root.containsMouse && !root.pressedButtons && cell !== null && cell.truncated
        text: cell?.row?.name ?? ""
    }
}
