pragma ComponentBehavior: Bound
import QtQuick
import "../components"
import "../services"
import "../theme"

// Titres des colonnes : un clic trie, puis inverse le tri. Le bord gauche d'une colonne se tire.
Item {
    id: root

    property var columns: []
    readonly property var titles: [{ key: "name", title: qsTr("Nom"), x: 17, width: (columns[0]?.x ?? width) - 17 }, ...columns]

    signal resized(string key, int width)

    height: 30

    Rectangle {
        anchors.bottom: parent.bottom
        width: parent.width
        height: 1
        color: Theme.line
    }
    Repeater {
        model: root.titles.length
        Item {
            id: column

            required property int index
            readonly property var info: root.titles[index] ?? { key: "", title: "", x: 0, width: 0 }
            readonly property bool sortable: info.key !== "place"
            readonly property bool sorted: Bridge.config.sort === (info.key === "kind" ? "type" : info.key)

            x: info.x
            width: info.width
            height: 29
            Accessible.role: Accessible.ColumnHeader
            Accessible.name: info.title ?? ""

            Row {
                anchors.verticalCenter: parent.verticalCenter
                spacing: 3
                UiText {
                    text: column.info.title ?? ""
                    font.weight: Font.Medium
                    font.pixelSize: Theme.fontSizeSmall
                    color: column.sorted || (mouse.containsMouse && column.sortable) ? Theme.textPrimary : Theme.textSecondary
                }
                Glyph {
                    visible: column.sorted
                    anchors.verticalCenter: parent.verticalCenter
                    size: 13
                    text: Bridge.config.descending ? Glyphs.expand : Glyphs.up
                }
            }
            MouseArea {
                id: mouse
                anchors.fill: parent
                hoverEnabled: true
                enabled: column.sortable
                onClicked: Bridge.request("sort", { by: column.info.key === "kind" ? "type" : column.info.key })
            }
            MouseArea {
                property real from: 0

                visible: column.index > 0
                x: -10
                width: 10
                height: parent.height
                cursorShape: Qt.SplitHCursor
                preventStealing: true
                onPressed: event => from = mapToItem(root, event.x, 0).x
                onPositionChanged: event => {
                    const at = mapToItem(root, event.x, 0).x;
                    const width = Math.round(column.info.width + from - at);
                    if (width >= 70 && width <= 500 && column.info.x + column.info.width - width > (column.index === 1 ? 140 : 0)) {
                        from = at;
                        root.resized(column.info.key, width);
                    }
                }
                Rectangle {
                    anchors.centerIn: parent
                    width: 1
                    height: 14
                    color: Theme.lineStrong
                }
            }
        }
    }
}
