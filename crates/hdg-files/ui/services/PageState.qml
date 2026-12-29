import QtQml

// Ce que le programme a dit d'un onglet : sa description, les lignes à l'écran et leur sélection.
QtObject {
    id: root

    required property int pageId
    property var info: ({ visit: -1, count: 0, view: "blank", icon: "", title: "", text: "",
        mixed: false, place: "", modified: "", multiple: true })
    property var block: ({ first: 0, rows: [] })
    property var marks: ({ first: 0, marks: "", cursor: null, selected: 0, summary: "" })
    // Position gardée quand on passe à un autre onglet.
    property real scroll: 0

    // L'élément courant doit être amené à l'écran.
    signal reveal(int index)

    function row(index) {
        return block.rows[index - block.first] ?? null;
    }

    function selected(index) {
        return marks.marks[index - marks.first] === "1";
    }
}
