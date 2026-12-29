pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../components"
import "../services"
import "../theme"

// Fichiers de l'onglet affiché, en grille ou en liste. La vue ne connaît que leur nombre et les
// lignes à l'écran. La souris est suivie par une seule zone : le rang se calcule.
FocusScope {
    id: root

    required property var window
    property var keyboard: null
    readonly property var page: window.page
    readonly property var info: page?.info ?? null
    readonly property bool listed: info?.view === "list"
    readonly property bool grid: Bridge.config.grid
    readonly property int size: Bridge.config.size

    // Une frappe commence une recherche ; « / » et « ~ » la saisie d'un chemin.
    signal typed(string text)
    signal pathTyped(string text)

    // Colonnes de la liste, redimensionnables.
    property var widths: ({ place: 240, size: 110, kind: 170, modified: 170 })
    readonly property var columns: {
        const shown = window.narrow ? ["size"]
            : info?.mixed ? ["place", "size", "modified"] : ["size", "kind", "modified"];
        const titles = { place: info?.place, size: qsTr("Taille"), kind: qsTr("Type"), modified: info?.modified };
        const cells = [];
        let right = width - 18;
        for (const key of shown.reverse()) {
            right -= widths[key];
            cells.unshift({ key: key, title: titles[key], x: right, width: widths[key] });
        }
        return cells;
    }
    readonly property real nameEnd: columns.length > 0 ? columns[0].x : width

    function takeFocus() {
        forceActiveFocus();
        catcher.forceActiveFocus();
    }

    // Rectangle de l'élément courant dans `item`, pour y accrocher une question.
    function anchorRect(item) {
        const index = page?.marks.cursor ?? -1;
        const cell = listed && index >= 0 ? scene.itemAtIndex(index) : null;
        const area = cell ? cell.mapToItem(item, 0, 0, cell.width, cell.tileHeight) : mapToItem(item, width / 2, height / 3, 0, 0);
        return Qt.rect(area.x, area.y, area.width, area.height);
    }

    function openMenuHere() {
        const index = page?.marks.cursor ?? -1;
        const cell = page?.marks.selected > 0 ? scene.itemAtIndex(index) : null;
        const point = cell ? cell.mapToItem(null, Math.min(cell.width / 2, 120), cell.tileHeight / 2) : mapToItem(null, 24, 24);
        window.openMenu("selection", point);
    }

    // ── Clavier ───────────────────────────────────────────────────────────────────────────────

    readonly property var actions: {
        const table = {};
        const keys = window.manager ? Bridge.config.keys.view : Bridge.config.keys.pickerView;
        for (const [action, names] of Object.entries(keys)) {
            for (const name of names) {
                table[name] = action;
            }
        }
        return table;
    }
    readonly property var steps: ({
        [Qt.Key_Left]: "left", [Qt.Key_Right]: "right", [Qt.Key_Up]: "up", [Qt.Key_Down]: "down",
        [Qt.Key_PageUp]: "page-up", [Qt.Key_PageDown]: "page-down", [Qt.Key_Home]: "home", [Qt.Key_End]: "end"
    })
    readonly property var special: ({
        [Qt.Key_Return]: "Return", [Qt.Key_Enter]: "Return", [Qt.Key_Delete]: "Del", [Qt.Key_Space]: "Space",
        [Qt.Key_Backspace]: "Backspace", [Qt.Key_F2]: "F2"
    })

    function keyName(event) {
        const name = special[event.key] ?? (event.key >= Qt.Key_A && event.key <= Qt.Key_Z ? String.fromCharCode(event.key) : "");
        if (name === "") {
            return "";
        }
        return (event.modifiers & Qt.ControlModifier ? "Ctrl+" : "") + (event.modifiers & Qt.AltModifier ? "Alt+" : "")
            + (event.modifiers & Qt.ShiftModifier ? "Shift+" : "") + name;
    }

    function press(event) {
        const ctrl = (event.modifiers & Qt.ControlModifier) !== 0;
        const shift = (event.modifiers & Qt.ShiftModifier) !== 0;
        const alt = (event.modifiers & Qt.AltModifier) !== 0;
        const step = steps[event.key];
        const action = actions[keyName(event)];
        if (step !== undefined && !alt) {
            scene.led = true;
            if (!grid && (step === "left" || step === "right")) {
                return true;
            }
            Bridge.request("move", {
                page: page.pageId, by: step, columns: scene.across,
                rows: Math.max(1, Math.floor(scene.height / scene.cellHeight) - 1), extend: shift, keep: ctrl
            });
        } else if (action !== undefined) {
            window.action(action);
        } else if (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && shift)) {
            openMenuHere();
        } else if (event.key === Qt.Key_Escape) {
            stepBack();
        } else {
            return false;
        }
        return true;
    }

    // Échap : referme la recherche, puis annule le sélecteur ou retire la sélection.
    function stepBack() {
        if (window.view?.searching) {
            Bridge.request("close-search", { window: window.windowId });
        } else if (!window.manager) {
            window.action("cancel");
        } else {
            Bridge.request("clear-selection", { page: page.pageId });
        }
    }

    TextInput {
        id: catcher
        // Champ invisible : il reçoit la frappe, touches mortes et méthode de saisie comprises.
        focus: true
        width: 1
        height: 1
        opacity: 0
        activeFocusOnTab: true
        Accessible.name: qsTr("Fichiers")
        Keys.priority: Keys.BeforeItem
        Keys.onPressed: event => event.accepted = root.page !== null && root.press(event)
        onTextEdited: {
            const typed = text;
            clear();
            if (typed === "/" || typed === "~") {
                root.pathTyped(typed === "~" ? "~/" : "/");
            } else if (typed.trim() !== "") {
                root.typed(typed);
            }
        }
    }

    // ── Vue ───────────────────────────────────────────────────────────────────────────────────

    function range() {
        if (page === null || scene.height <= 0) {
            return;
        }
        const margin = 3;
        const first = Math.max(0, Math.floor(scene.contentY / scene.cellHeight) - margin) * scene.across;
        const count = (Math.ceil(scene.height / scene.cellHeight) + 1 + 2 * margin) * scene.across;
        const text = `${page.pageId} ${first} ${count}`;
        if (text !== scene.asked) {
            scene.asked = text;
            Bridge.request("range", { page: page.pageId, first: first, count: count });
        }
    }

    // Autre onglet : sa position revient avec lui.
    onPageChanged: {
        scene.asked = "";
        scene.visit = -1;
        settle();
    }
    onInfoChanged: settle()
    onWindowChanged: settle()

    function settle() {
        if (!info) {
            return;
        }
        scene.count = info.count;
        if (scene.visit !== info.visit) {
            const same = scene.visit === -1 && page.scroll > 0;
            scene.visit = info.visit;
            scene.led = false;
            scene.scrollTo(same ? page.scroll : 0);
            page.scroll = scene.contentY;
        }
        Qt.callLater(range);
    }

    Connections {
        target: root.page
        function onReveal(index) {
            scene.count = root.info.count;
            scene.show(index);
        }
    }

    ListHeader {
        id: header
        visible: !root.grid && root.listed
        width: parent.width
        columns: root.columns
        onResized: (key, width) => root.widths = Object.assign({}, root.widths, { [key]: width })
    }

    // Cases de taille fixe : la place d'un élément se calcule, et le même petit nombre de cases sert
    // pour tout le dossier. GridView ferait de même, mais perd sa position quand elles changent.
    Flickable {
        id: scene

        property int count: 0
        // Dernière demande de lignes, et passage affiché.
        property string asked: ""
        property int visit: -1
        // Élément sous la souris.
        property int pointed: -1
        // Le clavier mène : l'élément courant est cerné.
        property bool led: false
        // Premier élément visible, gardé en place quand la taille des cases change.
        property int lead: 0
        property string shape: ""

        readonly property int across: root.grid ? Math.max(1, Math.floor(width / (Math.max(root.size + 28, 104) + 10))) : 1
        readonly property int cellWidth: Math.floor(width / across)
        readonly property int cellHeight: root.grid ? root.size + 83 : Math.max(root.size + 10, 32)
        readonly property int pad: root.grid ? 6 : 2
        readonly property int row: Math.max(0, Math.floor((contentY - pad) / cellHeight))
        readonly property int slots: (Math.ceil(height / cellHeight) + 1) * across
        // Premier élément qui a une case.
        readonly property int first: row * across

        anchors.fill: parent
        anchors.topMargin: header.visible ? header.height : 0
        anchors.leftMargin: 9
        anchors.rightMargin: 9
        visible: root.listed
        clip: true
        contentHeight: pad + Math.ceil(count / across) * cellHeight + 34
        boundsBehavior: Flickable.StopAtBounds
        // La souris sélectionne ; seuls la molette et le toucher font défiler.
        acceptedButtons: Qt.NoButton
        Accessible.role: Accessible.List
        Accessible.name: root.window.view?.place ?? ""

        onContentYChanged: {
            if (shape === `${across} ${cellHeight}`) {
                lead = first;
            }
            if (root.page && visit === root.info.visit) {
                root.page.scroll = contentY;
            }
        }
        onRowChanged: root.range()
        onHeightChanged: Qt.callLater(root.range)
        onAcrossChanged: Qt.callLater(keep)
        onCellHeightChanged: Qt.callLater(keep)

        function keep() {
            if (lead > 0 && lead < count) {
                scrollTo(pad + Math.floor(lead / across) * cellHeight);
            }
            shape = `${across} ${cellHeight}`;
            root.range();
        }

        function scrollTo(y) {
            contentY = Math.max(0, Math.min(y, contentHeight - height));
        }

        // Amène un élément à l'écran, sans bouger s'il y est déjà.
        function show(index) {
            const top = pad + Math.floor(index / across) * cellHeight;
            if (top < contentY) {
                scrollTo(top - pad);
            } else if (top + cellHeight > contentY + height) {
                scrollTo(top + cellHeight - height + pad);
            }
        }

        // Élément affiché par une case : elle passe au suivant quand le sien sort de l'écran.
        function rank(slot) {
            return first + ((slot - first) % slots + slots) % slots;
        }

        function itemAtIndex(index) {
            const cell = index >= first && index < first + slots ? cells.itemAt(index % slots) : null;
            return cell?.visible ? cell : null;
        }

        function under(x, y) {
            const index = pointer.at(x, y + contentY);
            return index >= 0 ? index : null;
        }

        ScrollBar.vertical: Bar {
            parent: root
            x: root.width - width
            y: scene.y
            height: scene.height
        }

        Repeater {
            id: cells
            model: root.listed ? scene.slots : 0
            delegate: root.grid ? tile : line
        }
        Pointer {
            id: pointer
            width: scene.width
            // Le fond reste cliquable sous un dossier court.
            height: Math.max(scene.contentHeight, scene.height)
            files: root
            view: scene
        }
    }

    Component {
        id: tile
        GridItem {
            files: root
            view: scene
        }
    }
    Component {
        id: line
        ListItem {
            files: root
            view: scene
        }
    }

    // Molette et Ctrl : zoom. Un pavé tactile envoie de petits pas, cumulés jusqu'à un cran.
    WheelHandler {
        property real travel: 0
        acceptedModifiers: Qt.ControlModifier
        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
        onWheel: event => {
            travel += event.angleDelta.y;
            if (Math.abs(travel) >= 120) {
                root.window.action(travel > 0 ? "zoom-in" : "zoom-out");
                travel = 0;
            }
        }
    }

    // ── À la place des fichiers ───────────────────────────────────────────────────────────────

    MouseArea {
        anchors.fill: parent
        visible: !root.listed
        acceptedButtons: Qt.LeftButton | Qt.RightButton | Qt.BackButton | Qt.ForwardButton
        onPressed: event => {
            root.takeFocus();
            if (event.button === Qt.RightButton) {
                root.window.openMenu("background", mapToItem(null, event.x, event.y));
            } else if (event.button !== Qt.LeftButton) {
                root.window.action(event.button === Qt.BackButton ? "go-back" : "go-forward");
            }
        }

        Column {
            anchors.centerIn: parent
            width: Math.min(parent.width - 48, 420)
            visible: root.info?.view === "empty" || root.info?.view === "error"
            spacing: Theme.spacingSm

            Glyph {
                anchors.horizontalCenter: parent.horizontalCenter
                size: 56
                text: root.info?.icon ? Glyphs.of(root.info.icon) : ""
                color: Theme.lineStrong
            }
            UiText {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                font.pixelSize: Theme.fontSizeHeading
                font.weight: Font.Medium
                wrapMode: Text.Wrap
                text: root.info?.title ?? ""
            }
            UiText {
                width: parent.width
                visible: text !== ""
                horizontalAlignment: Text.AlignHCenter
                secondary: true
                wrapMode: Text.Wrap
                maximumLineCount: 6
                text: root.info?.text ?? ""
            }
            ActionButton {
                anchors.horizontalCenter: parent.horizontalCenter
                visible: root.info?.view === "error"
                text: "Réessayer"
                onClicked: root.window.action("reload")
            }
        }
        // Un dossier ordinaire s'affiche avant : l'attente n'apparaît que si elle dure.
        Spinner {
            anchors.centerIn: parent
            size: 32
            visible: patience.done && root.info?.view === "loading"
        }
        Timer {
            id: patience
            property bool done: false
            interval: 250
            running: root.info?.view === "loading"
            onTriggered: done = true
            onRunningChanged: running && (done = false)
        }
    }

    DropZone {
        id: drop
        anchors.fill: parent
        active: root.window.manager
        windowId: root.window.windowId
        keyboard: root.keyboard
        target: () => ({ view: root.listed ? scene.under(drag.x - scene.x, drag.y - scene.y) : null })
    }
    Rectangle {
        // Dépôt dans le dossier affiché : la vue entière est cernée.
        anchors.fill: parent
        visible: drop.accepts && drop.choice.item === null
        color: "transparent"
        border.color: Theme.accent
        radius: Theme.radius
    }
    readonly property int target: drop.accepts ? drop.choice.item ?? -1 : -1

    // ── Résumé de la sélection ────────────────────────────────────────────────────────────────

    Rectangle {
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 10
        visible: summary.text !== ""
        width: summary.width + 20
        height: 26
        radius: Theme.radius
        color: Theme.surface
        border.color: Theme.line

        UiText {
            id: summary
            anchors.centerIn: parent
            width: Math.min(implicitWidth, root.width - 40)
            elide: Text.ElideMiddle
            secondary: true
            font.pixelSize: Theme.fontSizeSmall
            text: root.page?.marks.summary ?? ""
            Accessible.role: Accessible.StatusBar
        }
    }
}
