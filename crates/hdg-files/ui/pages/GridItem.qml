pragma ComponentBehavior: Bound
import QtQuick
import "../components"
import "../theme"

// Élément de la grille : icône, puis nom sur trois lignes au plus.
Item {
    id: root

    // Numéro de la case, et élément qu'elle affiche.
    required property int index
    readonly property int rank: view.rank(index)
    required property var files
    required property var view
    readonly property var row: files.page?.row(rank) ?? null
    readonly property bool selected: files.page?.selected(rank) ?? false
    readonly property bool target: files.target === rank
    readonly property bool truncated: name.truncated
    readonly property real tileHeight: name.y + name.height + 8

    visible: rank < view.count
    x: (rank % view.across) * view.cellWidth
    y: view.pad + Math.floor(rank / view.across) * view.cellHeight
    width: view.cellWidth
    height: view.cellHeight
    Accessible.role: Accessible.ListItem
    Accessible.name: row?.name ?? ""
    Accessible.selected: selected

    Rectangle {
        x: 3
        width: parent.width - 6
        height: root.tileHeight
        radius: Theme.radius
        color: root.target ? Theme.selection
            : root.selected ? (pointed ? Theme.selectionHover : Theme.selection) : pointed ? Theme.surface : "transparent"
        border.width: root.selected || root.target || led ? 1 : 0
        border.color: root.target || led ? Theme.accent : Theme.selectionLine

        readonly property bool pointed: root.view.pointed === root.rank
        readonly property bool led: root.view.led && root.files.activeFocus && root.files.page?.marks.cursor === root.rank
    }
    FileIcon {
        id: icon
        y: 8
        anchors.horizontalCenter: parent.horizontalCenter
        size: root.files.size
        row: root.row
        opacity: root.row?.faded ? 0.5 : 1
    }
    UiText {
        id: name
        y: icon.y + root.files.size + 6
        x: 9
        width: parent.width - 18
        text: root.row?.name ?? ""
        opacity: root.row?.faded ? 0.5 : 1
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.WrapAtWordBoundaryOrAnywhere
        maximumLineCount: 3
    }
}
