pragma ComponentBehavior: Bound
import QtQuick
import "../components"
import "../services"
import "../theme"

// Chemin du dossier affiché. Un clic à côté des noms, Ctrl+L ou « / » permettent de le saisir.
FocusScope {
    id: root

    required property var window
    property var keyboard: null
    property bool editing: false
    readonly property var segments: window.view?.segments ?? []

    signal finished()

    implicitHeight: 32
    onSegmentsChanged: editing = false

    function edit(text) {
        field.text = text ?? window.view?.address ?? "";
        editing = true;
        field.forceActiveFocus();
        if (text === null) {
            field.selectAll();
        }
    }

    function completed(typed, text) {
        if (editing && text !== null && field.text === typed) {
            field.text = text;
        }
    }

    Rectangle {
        anchors.fill: parent
        visible: !root.editing
        radius: 10
        color: Theme.panel
        border.color: Theme.line

        MouseArea {
            anchors.fill: parent
            cursorShape: Qt.IBeamCursor
            onClicked: root.edit(null)
        }

        ListView {
            id: list
            anchors.fill: parent
            anchors.leftMargin: 2
            anchors.rightMargin: 2
            // Laisse passer les clics à côté des noms.
            width: Math.min(contentWidth, parent.width - 4)
            anchors.right: undefined
            orientation: ListView.Horizontal
            boundsBehavior: Flickable.StopAtBounds
            clip: true
            model: root.segments
            onContentWidthChanged: Qt.callLater(positionViewAtEnd)
            onWidthChanged: Qt.callLater(positionViewAtEnd)

            delegate: Row {
                id: segment

                required property int index
                required property var modelData
                readonly property bool last: index === root.segments.length - 1

                height: ListView.view.height

                Glyph {
                    visible: segment.index > 0
                    anchors.verticalCenter: parent.verticalCenter
                    size: 13
                    text: Glyphs.forward
                    color: Theme.textMuted
                }
                Item {
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.min(name.implicitWidth, 220) + (icon.visible ? 24 : 0) + 14
                    height: 26

                    Rectangle {
                        anchors.fill: parent
                        radius: 7
                        color: drop.accepts ? Theme.selection : mouse.containsMouse ? Theme.control : "transparent"
                        border.width: drop.accepts || segment.activeFocus ? 1 : 0
                        border.color: Theme.accent
                    }
                    Glyph {
                        id: icon
                        visible: segment.index === 0
                        x: 5
                        anchors.verticalCenter: parent.verticalCenter
                        size: 15
                        text: Glyphs.of(segment.modelData.icon)
                    }
                    UiText {
                        id: name
                        x: icon.visible ? 29 : 7
                        width: parent.width - x - 7
                        anchors.verticalCenter: parent.verticalCenter
                        text: segment.modelData.title
                        elide: Text.ElideMiddle
                        secondary: !segment.last && !mouse.containsMouse
                        font.weight: segment.last ? Font.Medium : Font.Normal
                    }
                    MouseArea {
                        id: mouse
                        anchors.fill: parent
                        hoverEnabled: true
                        onClicked: segment.press()
                    }
                    Tip {
                        visible: mouse.containsMouse
                        text: segment.modelData.tip
                    }
                    DropZone {
                        id: drop
                        anchors.fill: parent
                        active: root.window.manager
                        windowId: root.window.windowId
                        keyboard: root.keyboard
                        target: () => ({ segment: segment.index })
                    }
                }

                activeFocusOnTab: true
                Accessible.role: Accessible.Button
                Accessible.name: modelData.title
                Keys.onReturnPressed: press()
                Keys.onEnterPressed: press()
                Keys.onSpacePressed: press()
                Keys.onLeftPressed: nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)
                Keys.onRightPressed: nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
                onActiveFocusChanged: activeFocus && list.positionViewAtIndex(index, ListView.Contain)

                function press() {
                    Bridge.request("open-segment", { window: root.window.windowId, index: index });
                }
            }
        }
    }

    InputField {
        id: field
        anchors.fill: parent
        visible: root.editing
        Accessible.name: qsTr("Chemin")
        // Un menu ou une autre fenêtre prend le clavier un instant : la saisie n'est pas perdue.
        onActiveFocusChanged: {
            if (!activeFocus && Window.active && root.window.menu === null) {
                root.editing = false;
            }
        }
        onAccepted: {
            root.editing = false;
            Bridge.request("submit-path", { window: root.window.windowId, text: text });
        }
        Keys.onEscapePressed: {
            root.editing = false;
            root.finished();
        }
        Keys.onTabPressed: Bridge.request("complete-path", { window: root.window.windowId, text: text })
    }
}
