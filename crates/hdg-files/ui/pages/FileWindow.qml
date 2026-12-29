pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Quickshell
import "../components"
import "../services"
import "../theme"

// Fenêtre du gestionnaire ou du sélecteur : barre latérale, onglets, fichiers et ce qui s'y superpose.
FloatingWindow {
    id: root

    required property int modelData
    readonly property int windowId: modelData
    // Dimensions d'ouverture, lues une fois.
    property var frame: ({})
    readonly property var view: Bridge.views[windowId] ?? null
    readonly property var picker: view?.picker ?? null
    readonly property bool manager: frame.manager !== false
    readonly property var page: view ? Bridge.page(view.page) : null
    readonly property var dialogs: Bridge.dialogs.filter(dialog => dialog.window === windowId)
    readonly property var menu: Bridge.menu?.window === windowId ? Bridge.menu : null
    readonly property bool previewed: Bridge.preview.open && Bridge.preview.window === windowId
    readonly property bool busy: dialogs.length > 0 || menu !== null || previewed

    // Tuile étroite : la barre latérale couvre les fichiers au lieu de les pousser.
    readonly property bool narrow: width < 682
    readonly property bool tight: width < 480
    property bool overlaid: false
    readonly property bool sidebarShown: narrow ? overlaid : Bridge.config.sidebar

    title: view?.title ?? "Fichiers"
    minimumSize: Qt.size(360, 294)
    color: Theme.canvas
    onNarrowChanged: overlaid = false
    onWidthChanged: resized.restart()
    onHeightChanged: resized.restart()
    onMaximizedChanged: resized.restart()
    onClosed: leave()

    Component.onCompleted: {
        frame = Bridge.frames[windowId];
        implicitWidth = frame.width;
        implicitHeight = frame.height;
        maximized = frame.maximized;
        Bridge.shells[windowId] = root;
        if (frame.owner !== null) {
            parentWindow = Bridge.shells[frame.owner] ?? null;
        }
        if (link.item) {
            link.item.foreignParent = frame.foreign;
        }
    }
    Component.onDestruction: delete Bridge.shells[windowId]

    function action(name) {
        Bridge.action(windowId, name);
    }

    function able(name) {
        return view !== null && !view.disabled.includes(name);
    }

    function leave() {
        remember();
        Bridge.request("close-window", { window: windowId });
    }

    function remember() {
        Bridge.request("resize", {
            window: windowId, width: Math.round(width), height: Math.round(height), maximized: maximized
        });
    }

    function toggleSidebar() {
        if (narrow) {
            overlaid = !overlaid;
            if (overlaid) {
                sidebar.focusCurrent();
            } else {
                files.takeFocus();
            }
        } else {
            Bridge.request("show-sidebar", { on: !Bridge.config.sidebar });
        }
    }

    // Ouvre un menu à l'endroit `point` de la fenêtre.
    function openMenu(place, point) {
        menuView.anchor = point;
        Bridge.request("menu", { window: windowId, place: place });
    }

    // Après une question ou un menu, le clavier revient où il était.
    function refocus() {
        if (busy) {
            return;
        }
        if (surface.held?.visible) {
            surface.held.forceActiveFocus();
        } else {
            files.takeFocus();
        }
    }

    onBusyChanged: Qt.callLater(refocus)

    Timer {
        id: resized
        interval: 400
        onTriggered: root.remember()
    }

    Connections {
        target: Bridge
        function onTold(news) {
            if (news.window !== root.windowId) {
                return;
            }
            switch (news.type) {
            case "present":
                surface.Window.window.requestActivate();
                break;
            case "close":
                root.leave();
                break;
            case "toggle-sidebar":
                root.toggleSidebar();
                break;
            case "fold":
                root.overlaid = false;
                break;
            case "focus":
                if (news.target === "path") {
                    header.editPath(news.text);
                } else if (news.target === "search") {
                    header.focusSearch();
                } else if (news.target === "name") {
                    pickerBar.item?.focusName();
                } else {
                    files.takeFocus();
                }
                break;
            case "completed":
                header.completed(news.typed, news.text);
                break;
            case "toast":
                toast.show(news.text, news.undo);
                break;
            }
        }
    }

    Item {
        id: surface

        // Dernier élément de la fenêtre à avoir eu le clavier, hors questions et menus.
        property Item held: null
        readonly property Item focused: Window.activeFocusItem

        anchors.fill: parent
        onFocusedChanged: {
            for (let item = focused; item; item = item.parent) {
                if (item === main && main.enabled && focused !== main) {
                    held = focused;
                }
            }
        }

        Loader {
            id: link
            source: "Link.qml"
        }

        Instantiator {
            // Une clé par action : la table ne change pas après le démarrage.
            model: Object.entries(root.manager ? Bridge.config.keys.window : Bridge.config.keys.pickerWindow)
            Shortcut {
                required property var modelData
                sequences: modelData[1]
                enabled: !root.busy
                onActivated: root.action(modelData[0])
            }
        }

        FocusScope {
            id: main
            anchors.fill: parent
            focus: true
            enabled: root.dialogs.length === 0 && !root.previewed && root.menu === null

            RowLayout {
                anchors.fill: parent
                spacing: 0

                Item {
                    visible: !root.narrow && root.sidebarShown
                    Layout.preferredWidth: sidebar.width
                    Layout.fillHeight: true
                }
                ColumnLayout {
                    spacing: 0

                    // Ce que l'application demande : son texte est affiché tel quel.
                    RowLayout {
                        visible: root.picker !== null
                        Layout.fillWidth: true
                        Layout.margins: Theme.spacingMd
                        Layout.bottomMargin: 2
                        spacing: Theme.spacingMd

                        UiText {
                            Layout.fillWidth: true
                            font.pixelSize: Theme.fontSizeHeading
                            font.weight: Font.Medium
                            text: root.picker?.title ?? ""
                        }
                        UiText {
                            Layout.maximumWidth: root.width / 2
                            muted: true
                            text: root.picker?.origin ?? ""
                        }
                    }
                    Header {
                        id: header
                        Layout.fillWidth: true
                        window: root
                        keyboard: link.item
                        onFinished: files.takeFocus()
                    }
                    TabStrip {
                        Layout.fillWidth: true
                        visible: root.manager && (root.view?.tabs.length ?? 0) > 1
                        window: root
                    }
                    RowLayout {
                        visible: root.view?.trash ?? false
                        Layout.fillWidth: true
                        Layout.margins: Theme.spacingSm
                        Layout.leftMargin: Theme.spacingMd
                        spacing: Theme.spacingSm

                        UiText {
                            Layout.fillWidth: true
                            secondary: true
                            wrapMode: Text.Wrap
                            maximumLineCount: 3
                            text: qsTr("Les éléments restent dans la corbeille jusqu'à ce que vous la vidiez.")
                        }
                        ActionButton {
                            text: qsTr("Restaurer")
                            usable: root.able("restore")
                            onClicked: root.action("restore")
                        }
                        ActionButton {
                            danger: true
                            text: qsTr("Vider…")
                            usable: root.able("empty-trash")
                            onClicked: root.action("empty-trash")
                        }
                    }
                    FilesView {
                        id: files
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        focus: true
                        window: root
                        keyboard: link.item
                        onTyped: text => header.beginSearch(text)
                        onPathTyped: text => header.editPath(text)
                    }
                    JobsPanel {
                        Layout.fillWidth: true
                    }
                    Loader {
                        id: pickerBar
                        Layout.fillWidth: true
                        active: root.picker !== null
                        visible: active
                        sourceComponent: PickerBar { window: root }
                    }
                }
            }

            Rectangle {
                anchors.fill: parent
                visible: root.narrow && root.overlaid
                color: Theme.scrim
                MouseArea {
                    anchors.fill: parent
                    onClicked: root.overlaid = false
                    onWheel: wheel => wheel.accepted = true
                }
            }
            Sidebar {
                id: sidebar
                visible: root.sidebarShown
                height: parent.height
                window: root
                keyboard: link.item
                onFinished: {
                    root.overlaid = false;
                    files.takeFocus();
                }
            }
        }

        Toast {
            id: toast
            onUndo: root.action("undo")
        }

        Preview {
            anchors.fill: parent
            visible: root.previewed
        }

        // Questions en cours. Un modèle par numéro : une réponse du programme ne recrée pas les champs.
        Repeater {
            model: ScriptModel { values: root.dialogs.map(dialog => dialog.id) }
            DialogView {
                required property int modelData
                required property int index
                anchors.fill: parent
                dialogId: modelData
                anchor: files.anchorRect(surface)
                enabled: index === root.dialogs.length - 1 && root.menu === null
            }
        }

        ContextMenu {
            id: menuView
            anchors.fill: parent
            menu: root.menu
        }
    }
}
