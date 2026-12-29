pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import "../components"
import "../services"
import "../theme"

// Question ou panneau décrit par le programme. Chaque saisie lui est envoyée ; il répond par
// l'état du formulaire : erreurs, boutons actifs, lignes visibles.
FocusScope {
    id: root

    property int dialogId: 0
    property rect anchor
    // La dernière description reste affichée le temps de la fermeture.
    property var form: ({ title: "", body: "", icon: null, groups: [], buttons: [], panel: false, anchored: false })
    readonly property var current: Bridge.dialogs.find(dialog => dialog.id === dialogId)?.form
    readonly property bool bubble: form.anchored && anchor.width > 0

    onCurrentChanged: current && (form = current)
    Component.onCompleted: {
        form = current ?? form;
        Qt.callLater(begin);
    }
    onEnabledChanged: enabled && Qt.callLater(resume)

    function begin() {
        const wanted = fields.find(field => field.info.key === form.focus);
        if (wanted) {
            wanted.take();
        } else {
            resume();
        }
    }

    function resume() {
        if (enabled && !activeFocus) {
            forceActiveFocus();
        }
        if (enabled && Window.activeFocusItem === root) {
            // Sans réponse par défaut, le premier bouton annule : Entrée ne remplace rien par mégarde.
            const all = Array.from(buttons.children).filter(button => button.info);
            (all.find(button => button.info.id === form.default) ?? all[0] ?? card).forceActiveFocus(Qt.TabFocusReason);
        }
    }

    property var fields: []

    function set(key, value) {
        Bridge.request("set-field", { dialog: dialogId, key: key, value: value });
    }

    function answer(button) {
        Bridge.request("answer", { dialog: dialogId, button: button });
    }

    function accept() {
        const button = form.buttons.find(button => button.id === form.default);
        if (button?.enabled) {
            answer(button.id);
        }
    }

    Keys.onEscapePressed: answer("cancel")
    Keys.onReturnPressed: accept()
    Keys.onEnterPressed: accept()

    Rectangle {
        anchors.fill: parent
        color: root.bubble ? "transparent" : Theme.scrim
        MouseArea {
            anchors.fill: parent
            hoverEnabled: true
            acceptedButtons: Qt.AllButtons
            onClicked: root.answer("cancel")
            onWheel: wheel => wheel.accepted = true
        }
    }

    Rectangle {
        id: card

        readonly property real below: root.anchor.y + root.anchor.height + 6

        activeFocusOnTab: false
        width: Math.min(root.width - 24, root.form.panel ? 560 : root.bubble ? 340 : 440)
        height: Math.min(root.height - 24, title.height + scroll.contentHeight + buttons.height + 62)
        x: root.bubble ? Math.max(12, Math.min(root.width - width - 12, root.anchor.x + (root.anchor.width - width) / 2)) : (root.width - width) / 2
        // Sous l'élément, ou au-dessus s'il n'y a plus la place.
        y: !root.bubble ? (root.height - height) / 2
            : below + height < root.height - 12 ? below : Math.max(12, root.anchor.y - height - 6)
        radius: Theme.radiusModal
        color: Theme.panel
        border.color: Theme.lineStrong
        Accessible.role: Accessible.Dialog
        Accessible.name: root.form.title

        MouseArea { anchors.fill: parent }

        UiText {
            id: title
            x: 22
            y: 18
            width: parent.width - 44
            text: root.form.title
            font.pixelSize: Theme.fontSizeHeading
            font.weight: Font.Medium
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            maximumLineCount: 3
        }

        Flickable {
            id: scroll

            readonly property Item focused: Window.activeFocusItem

            anchors.top: title.bottom
            anchors.topMargin: Theme.spacingSm
            anchors.bottom: buttons.top
            anchors.bottomMargin: Theme.spacingMd
            width: parent.width
            contentHeight: column.implicitHeight
            boundsBehavior: Flickable.StopAtBounds
            clip: true
            ScrollBar.vertical: Bar {}

            // Le champ qui a le clavier reste visible.
            onFocusedChanged: {
                for (let item = focused; item; item = item.parent) {
                    if (item === column) {
                        const top = focused.mapToItem(column, 0, 0).y;
                        contentY = Math.max(0, Math.min(Math.max(top + focused.height + 12 - height, Math.min(contentY, top - 30)), contentHeight - height));
                        return;
                    }
                }
            }

            ColumnLayout {
                id: column
                x: 22
                width: scroll.width - 44
                spacing: Theme.spacingMd

                UiText {
                    visible: text !== ""
                    Layout.fillWidth: true
                    secondary: true
                    text: root.form.body
                    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                    maximumLineCount: 30
                    lineHeight: 1.15
                }
                Loader {
                    Layout.alignment: Qt.AlignHCenter
                    active: root.form.icon !== null
                    visible: active
                    sourceComponent: root.form.icon?.app ? logo : icon
                }
                Repeater {
                    model: root.form.groups.length

                    ColumnLayout {
                        id: group

                        required property int index
                        readonly property var info: root.form.groups[index] ?? ({ title: "", detail: "", action: null, rows: [] })

                        Layout.fillWidth: true
                        visible: info.rows.some(row => row.visible)
                        spacing: Theme.spacingSm

                        RowLayout {
                            visible: group.info.title !== "" || group.info.action !== null
                            Layout.fillWidth: true
                            Layout.topMargin: 4

                            UiText {
                                Layout.fillWidth: true
                                text: group.info.title
                                font.weight: Font.Medium
                            }
                            ActionButton {
                                visible: group.info.action !== null
                                text: group.info.action?.[1] ?? ""
                                usable: group.info.action?.[2] ?? false
                                onClicked: root.set(group.info.action[0], true)
                            }
                        }
                        UiText {
                            visible: text !== ""
                            Layout.fillWidth: true
                            muted: true
                            font.pixelSize: Theme.fontSizeSmall
                            wrapMode: Text.Wrap
                            text: group.info.detail
                        }
                        Repeater {
                            model: group.info.rows.length
                            FormRow {
                                required property int index
                                Layout.fillWidth: true
                                info: group.info.rows[index] ?? null
                                dialog: root
                            }
                        }
                    }
                }
            }
        }

        GridLayout {
            id: buttons

            // Côte à côte s'ils tiennent, sinon l'un sous l'autre.
            readonly property real wanted: Array.from(children).reduce((sum, button) => sum + (button.info ? button.implicitWidth + 8 : 0), 0)
            readonly property bool stacked: wanted > card.width - 36

            anchors.bottom: parent.bottom
            anchors.bottomMargin: 18
            x: stacked ? 22 : card.width - 22 - width
            width: stacked ? card.width - 44 : implicitWidth
            columns: stacked ? 1 : Math.max(1, root.form.buttons.length)
            columnSpacing: 8
            rowSpacing: 6

            Repeater {
                model: root.form.buttons.length
                ActionButton {
                    required property int index
                    readonly property var info: root.form.buttons[index] ?? null
                    Layout.fillWidth: buttons.stacked
                    text: info?.label ?? ""
                    usable: info?.enabled ?? false
                    primary: info?.style === "suggested"
                    danger: info?.style === "destructive"
                    onClicked: root.answer(info.id)
                    Keys.onLeftPressed: nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)
                    Keys.onRightPressed: nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
                }
            }
        }
    }

    Component {
        id: icon
        FileIcon {
            size: 72
            row: root.form.icon
        }
    }
    Component {
        id: logo
        FileIcon {
            size: 72
            row: ({ folder: true, icon: "", themed: ["io.github.hdg_zero.Files"] })
        }
    }
}
