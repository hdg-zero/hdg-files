pragma ComponentBehavior: Bound
import QtQuick
import "../components"
import "../theme"

// Ligne de la liste.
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
    readonly property real tileHeight: height

    visible: rank < view.count
    x: (rank % view.across) * view.cellWidth
    y: view.pad + Math.floor(rank / view.across) * view.cellHeight
    width: view.cellWidth
    height: view.cellHeight
    Accessible.role: Accessible.ListItem
    Accessible.name: row?.name ?? ""
    Accessible.selected: selected

    Rectangle {
        anchors.fill: parent
        anchors.bottomMargin: 1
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
        x: 8
        anchors.verticalCenter: parent.verticalCenter
        size: root.files.size
        row: root.row
        opacity: root.row?.faded ? 0.5 : 1
    }
    UiText {
        id: name
        x: icon.x + root.files.size + 10
        width: root.files.nameEnd - root.view.x - x - 12
        anchors.verticalCenter: parent.verticalCenter
        text: root.row?.name ?? ""
        opacity: root.row?.faded ? 0.5 : 1
        elide: Text.ElideMiddle
    }
    Repeater {
        model: root.files.columns
        UiText {
            required property var modelData
            x: modelData.x - root.view.x
            width: modelData.width - 12
            anchors.verticalCenter: root.verticalCenter
            secondary: true
            text: root.row?.cells?.[modelData.key] ?? ""
            font.features: ({ tnum: 1 })
        }
    }
}
