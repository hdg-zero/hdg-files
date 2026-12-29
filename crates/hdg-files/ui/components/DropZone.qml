pragma ComponentBehavior: Bound
import QtQuick
import "../services"

// Cible d'un glissement de fichiers. Le programme choisit entre copier, déplacer et refuser.
DropArea {
    id: root

    required property int windowId
    // Lit les touches Ctrl et Maj ; absent, elles comptent comme relevées.
    property var keyboard: null
    property bool active: true
    // Cible sous le pointeur, dans la forme attendue par le programme.
    property var target: () => null
    readonly property bool aimed: containsDrag && files
    // Réponse du programme pour cette cible.
    readonly property var choice: aimed && Bridge.drop?.window === windowId ? Bridge.drop : null
    readonly property bool accepts: choice?.action === "copy" || choice?.action === "move"

    property bool files: false
    property int held: 0
    property string asked: ""

    readonly property string transferType: "application/vnd.portal.filetransfer"

    function modifiers() {
        return keyboard?.modifiers() ?? 0;
    }

    function question() {
        const keys = modifiers();
        return { window: windowId, place: target(), ctrl: (keys & Qt.ControlModifier) !== 0, shift: (keys & Qt.ShiftModifier) !== 0 };
    }

    function ask(again) {
        const asking = question();
        const text = JSON.stringify(asking);
        if (again || text !== asked) {
            asked = text;
            Bridge.request("drag-over", asking);
        }
    }

    // Avant la première réponse, le dépôt est accepté : le programme refait de toute façon le choix.
    function answer(drag) {
        const action = choice?.action ?? "copy";
        if (action === "none" || action === "waiting") {
            drag.accepted = false;
        } else {
            drag.accept(action === "move" && (drag.supportedActions & Qt.MoveAction) ? Qt.MoveAction : Qt.CopyAction);
        }
    }

    enabled: active
    onEntered: drag => {
        files = drag.hasUrls || drag.formats.includes(transferType);
        asked = "";
        Bridge.drop = null;
        if (!files) {
            drag.accepted = false;
            return;
        }
        Bridge.request("drag-enter", {
            // Texte d'origine : passer par des URL changerait l'écriture des noms.
            uris: drag.getDataAsString("text/uri-list").split(/[\r\n\0]+/).filter(uri => uri !== "" && !uri.startsWith("#")),
            transfer: drag.formats.includes(transferType) ? drag.getDataAsString(transferType).replace(/\0+$/, "") : "",
            can_move: (drag.supportedActions & Qt.MoveAction) !== 0
        });
        ask(true);
        drag.accept(Qt.CopyAction);
    }
    onPositionChanged: drag => {
        ask(false);
        answer(drag);
    }
    onExited: files = false
    onDropped: drop => {
        if (files) {
            Bridge.request("drop", question());
            answer(drop);
        }
        files = false;
    }

    // Une touche change sans que la souris bouge, et un volume lent finit par répondre.
    Timer {
        running: root.aimed
        interval: 50
        repeat: true
        onTriggered: root.ask(root.choice?.action === "waiting")
    }
}
