pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io

// Lien avec hdg-files. Le programme envoie l'état ; l'interface l'affiche et renvoie des demandes
// précises, sans rien décider elle-même.
Singleton {
    id: root

    property bool ready: false
    property var config: ({
        system: false, accent: "#9fb6c6", folder: "", ink: "#3c454b", grid: true, size: 96,
        sort: "name", descending: false, light: false, singleClick: false, sidebar: true,
        keys: { window: {}, view: {}, pickerWindow: {}, pickerView: {} },
        categories: [], dates: []
    })
    property var places: []
    property var jobs: []
    property var preview: ({ open: false })
    // Menu ouvert, et réponse au survol en cours d'un glissement.
    property var menu: null
    property var drop: null

    // Fenêtres à créer, puis leur contenu, par numéro.
    property var frames: ({})
    property var order: []
    property var views: ({})
    property var dialogs: []
    readonly property var pages: ({})
    // Fenêtres Quickshell, pour rattacher un sélecteur à la sienne.
    readonly property var shells: ({})

    // Ce qui ne dure pas : focus, message, fermeture…
    signal told(var news)

    function request(method, params) {
        if (socket.connected) {
            socket.write(JSON.stringify(Object.assign({ method: method }, params)) + "\n");
            socket.flush();
        }
    }

    function action(id, name) {
        request("action", { window: id, name: name });
    }

    // Les lignes d'un onglet arrivent avant la description de sa fenêtre : il est créé au besoin.
    function page(id) {
        if (id === undefined || id === null) {
            return null;
        }
        if (!pages[id]) {
            pages[id] = maker.createObject(root, { pageId: id });
        }
        return pages[id];
    }

    // Object.fromEntries manque au moteur de Qt.
    function record(pairs) {
        const found = {};
        pairs.forEach(([key, value]) => found[key] = value);
        return found;
    }

    function read(line) {
        const news = JSON.parse(line);
        switch (news.type) {
        case "config":
            config = news;
            break;
        case "sidebar":
            places = news.list;
            break;
        case "windows":
            frames = record(news.list.map(frame => [frame.id, frame]));
            order = news.list.map(frame => frame.id);
            ready = true;
            sweep.restart();
            break;
        case "window":
            views = Object.assign({}, views, { [news.id]: news });
            sweep.restart();
            break;
        case "page":
            page(news.id).info = news;
            break;
        case "rows":
            page(news.page).block = news;
            break;
        case "marks": {
            const target = page(news.page);
            target.marks = news;
            if (news.reveal && news.cursor !== null) {
                target.reveal(news.cursor);
            }
            break;
        }
        case "jobs":
            jobs = news.list;
            break;
        case "menu":
            menu = news;
            break;
        case "dialog": {
            const known = dialogs.some(dialog => dialog.id === news.id);
            dialogs = known ? dialogs.map(dialog => dialog.id === news.id ? news : dialog) : [...dialogs, news];
            break;
        }
        case "dialog-closed":
            dialogs = dialogs.filter(dialog => dialog.id !== news.id);
            break;
        case "preview":
            preview = news;
            break;
        case "drop-choice":
            drop = news;
            break;
        default:
            told(news);
        }
    }

    Component {
        id: maker
        PageState {}
    }

    // Un onglet passe d'une fenêtre à l'autre en deux messages : on attend avant de l'oublier.
    Timer {
        id: sweep
        interval: 2000
        onTriggered: {
            const open = Object.keys(root.views).filter(id => root.frames[id]);
            if (open.length !== Object.keys(root.views).length) {
                root.views = root.record(open.map(id => [id, root.views[id]]));
            }
            const used = new Set(open.reduce((all, id) => all.concat(root.views[id].tabs.map(tab => String(tab.id))), []));
            for (const id of Object.keys(root.pages)) {
                if (!used.has(id)) {
                    root.pages[id].destroy();
                    delete root.pages[id];
                }
            }
        }
    }

    Socket {
        id: socket

        property bool met: false

        path: Quickshell.env("HDG_FILES_SOCKET") ?? ""
        connected: true
        parser: SplitParser { onRead: line => root.read(line) }
        onConnectedChanged: {
            if (connected) {
                met = true;
                root.request("hello");
            } else if (met) {
                // Sans le programme, la fenêtre n'a plus rien à montrer.
                Qt.quit();
            }
        }
    }

    // Lancée à la main, sans programme au bout de la socket : ne pas rester sans fenêtre.
    Timer {
        interval: 5000
        running: !socket.met
        onTriggered: Qt.quit()
    }
}
