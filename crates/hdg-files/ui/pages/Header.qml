pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import "../components"
import "../services"
import "../theme"

// Barre du haut : historique, chemin ou recherche, et réglages d'affichage.
FocusScope {
    id: root

    required property var window
    property var keyboard: null
    // La recherche s'ouvre ici avant que le programme ne le confirme : aucune frappe n'est perdue.
    property bool eager: false
    readonly property bool searching: eager || (window.view?.searching ?? false)
    property bool filters: false

    signal finished()

    implicitHeight: column.implicitHeight

    onSearchingChanged: {
        if (searching) {
            Qt.callLater(search.forceActiveFocus);
        } else {
            search.text = "";
            category.currentIndex = 0;
            date.currentIndex = 0;
            content.checked = false;
            filters = false;
        }
    }
    Connections {
        target: root.window
        function onViewChanged() {
            if (root.window.view?.searching) {
                root.eager = false;
            }
        }
    }

    function editPath(text) {
        if (searching) {
            Bridge.request("close-search", { window: window.windowId });
            eager = false;
        }
        path.edit(text ?? null);
    }

    function focusSearch() {
        search.forceActiveFocus();
        search.selectAll();
    }

    function beginSearch(text) {
        path.editing = false;
        if (!searching) {
            eager = true;
            Bridge.request("open-search", { window: window.windowId });
        }
        search.forceActiveFocus();
        search.text = text;
        search.cursorPosition = search.length;
    }

    function completed(typed, text) {
        path.completed(typed, text);
    }

    function find() {
        if (searching) {
            Bridge.request("search", {
                window: window.windowId, text: search.text, category: Math.max(0, category.currentIndex),
                date: Math.max(0, date.currentIndex), content: content.checked
            });
        }
    }

    ColumnLayout {
        id: column
        width: parent.width
        spacing: 0

        RowLayout {
            Layout.fillWidth: true
            Layout.margins: 7
            spacing: 2

            IconButton {
                glyph: Glyphs.sidebar
                text: qsTr("Barre latérale (F9)")
                active: root.window.sidebarShown && !root.window.narrow
                onClicked: root.window.toggleSidebar()
            }
            IconButton {
                glyph: Glyphs.back
                size: 20
                text: qsTr("Précédent (Alt+Gauche)")
                usable: root.window.able("go-back")
                onClicked: root.window.action("go-back")
            }
            IconButton {
                visible: !root.window.narrow
                glyph: Glyphs.forward
                size: 20
                text: qsTr("Suivant (Alt+Droite)")
                usable: root.window.able("go-forward")
                onClicked: root.window.action("go-forward")
            }
            PathBar {
                id: path
                visible: !root.searching
                Layout.fillWidth: true
                Layout.leftMargin: 4
                Layout.rightMargin: 4
                window: root.window
                keyboard: root.keyboard
                onFinished: root.finished()
            }
            InputField {
                id: search
                visible: root.searching
                Layout.leftMargin: 4
                placeholderText: qsTr("Rechercher dans « %1 »").arg(root.window.view?.place ?? "")
                Accessible.name: placeholderText
                onTextChanged: root.find()
                onAccepted: root.window.action("browse-results")
                Keys.onEscapePressed: Bridge.request("close-search", { window: root.window.windowId })
                Keys.onDownPressed: root.window.action("browse-results")
            }
            IconButton {
                visible: root.searching
                glyph: Glyphs.filter
                text: qsTr("Filtres de recherche")
                active: root.filters
                onClicked: root.filters = !root.filters
            }
            IconButton {
                glyph: Glyphs.search
                text: qsTr("Rechercher (Ctrl+F)")
                active: root.searching
                onClicked: root.searching ? Bridge.request("close-search", { window: root.window.windowId }) : root.window.action("search")
            }
            IconButton {
                visible: !root.window.tight
                glyph: Bridge.config.grid ? Glyphs.list : Glyphs.grid
                text: Bridge.config.grid ? qsTr("Afficher en liste (Ctrl+1)") : qsTr("Afficher en grille (Ctrl+2)")
                onClicked: root.window.action("toggle-view")
            }
            IconButton {
                id: sort
                glyph: Glyphs.sort
                text: qsTr("Tri et affichage")
                onClicked: root.window.openMenu("view", mapToItem(null, 0, height + 4))
            }
            IconButton {
                visible: root.window.manager
                glyph: Glyphs.menu
                text: qsTr("Menu principal")
                onClicked: root.window.openMenu("main", mapToItem(null, 0, height + 4))
            }
            IconButton {
                visible: root.window.manager
                glyph: Glyphs.close
                text: qsTr("Fermer la fenêtre (Ctrl+Maj+W)")
                onClicked: root.window.leave()
            }
        }

        Flow {
            visible: root.searching && root.filters
            Layout.fillWidth: true
            Layout.margins: Theme.spacingSm
            Layout.topMargin: 0
            spacing: Theme.spacingSm

            Dropdown {
                id: category
                // Un sélecteur de dossiers ne cherche que des dossiers.
                visible: !root.window.picker?.directory
                label: qsTr("Type")
                model: Bridge.config.categories
                onActivated: root.find()
            }
            Dropdown {
                id: date
                label: qsTr("Modifié")
                model: Bridge.config.dates
                onActivated: root.find()
            }
            Check {
                id: content
                height: 32
                text: qsTr("Chercher aussi dans le contenu")
                onToggled: root.find()
            }
        }
    }
}
