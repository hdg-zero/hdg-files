pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import "../components"
import "../services"
import "../theme"

// Bas du sélecteur : nom à enregistrer, choix de l'application, type de fichiers et validation.
// Ces textes viennent d'une application non fiable : affichés tels quels, ils n'élargissent rien.
FocusScope {
    id: root

    required property var window
    readonly property var picker: window.picker ?? ({ choices: [], filters: [] })
    // Le programme propose un autre nom : le champ est alors remplacé.
    readonly property int turn: picker.nameTurn ?? 0

    implicitHeight: column.implicitHeight + 2 * Theme.spacingMd - 2

    function propose() {
        name.text = picker.name ?? "";
    }

    function focusName() {
        name.forceActiveFocus();
        name.select(0, picker.stem);
    }

    onTurnChanged: propose()
    Component.onCompleted: {
        propose();
        if (picker.saves) {
            Qt.callLater(focusName);
        }
    }

    Rectangle {
        width: parent.width
        height: 1
        color: Theme.line
    }

    ColumnLayout {
        id: column
        x: Theme.spacingMd
        y: Theme.spacingMd
        width: parent.width - 2 * Theme.spacingMd
        spacing: Theme.spacingSm

        RowLayout {
            visible: root.picker.saves ?? false
            Layout.fillWidth: true
            spacing: Theme.spacingSm

            UiText {
                secondary: true
                text: qsTr("Nom")
            }
            InputField {
                id: name
                faulty: root.picker.error ?? false
                Accessible.name: qsTr("Nom du fichier")
                onTextEdited: Bridge.request("picker-name", { window: root.window.windowId, text: text })
                onAccepted: root.window.action("accept")
                Keys.onEscapePressed: root.window.action("cancel")
            }
        }
        UiText {
            Layout.fillWidth: true
            visible: text !== ""
            secondary: true
            wrapMode: Text.Wrap
            maximumLineCount: 3
            text: root.picker.files ?? ""
        }
        Flickable {
            // Une longue liste défile au lieu de chasser les fichiers.
            visible: root.picker.choices.length > 0
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(choices.implicitHeight, 116)
            contentHeight: choices.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: Bar {}

            Flow {
                id: choices
                width: parent.width
                spacing: Theme.spacingMd

                Repeater {
                    model: root.picker.choices.length
                    Row {
                        id: choice

                        required property int index
                        readonly property var info: root.picker.choices[index] ?? ({ id: "", label: "", options: [], ids: [], value: "" })

                        spacing: Theme.spacingSm

                        Check {
                            visible: choice.info.options.length === 0
                            width: Math.min(implicitWidth, 300)
                            height: 32
                            text: choice.info.label
                            checked: choice.info.value === "true"
                            onToggled: Bridge.request("picker-choice", { window: root.window.windowId, id: choice.info.id, value: String(checked) })
                        }
                        UiText {
                            visible: choice.info.options.length > 0
                            width: Math.min(implicitWidth, 220)
                            anchors.verticalCenter: parent.verticalCenter
                            secondary: true
                            text: choice.info.label
                        }
                        Dropdown {
                            visible: choice.info.options.length > 0
                            label: choice.info.label
                            model: choice.info.options
                            currentIndex: Math.max(0, choice.info.ids.indexOf(choice.info.value))
                            onActivated: index => Bridge.request("picker-choice", { window: root.window.windowId, id: choice.info.id, value: choice.info.ids[index] })
                        }
                    }
                }
            }
        }
        UiText {
            Layout.fillWidth: true
            visible: text !== ""
            color: root.picker.error ? Theme.danger : Theme.textSecondary
            wrapMode: Text.Wrap
            maximumLineCount: 3
            text: root.picker.hint ?? ""
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacingSm

            IconButton {
                visible: root.picker.newFolder ?? false
                usable: root.window.able("new-folder")
                glyph: Glyphs.folderPlus
                text: qsTr("Nouveau dossier (Ctrl+Maj+N)")
                onClicked: root.window.action("new-folder")
            }
            Dropdown {
                visible: root.picker.filters.length > 1
                Layout.fillWidth: true
                Layout.maximumWidth: 240
                label: qsTr("Type de fichiers")
                model: root.picker.filters
                currentIndex: root.picker.filter ?? 0
                onActivated: index => Bridge.request("picker-filter", { window: root.window.windowId, index: index })
            }
            Item { Layout.fillWidth: true }
            ActionButton {
                text: qsTr("Annuler")
                onClicked: root.window.action("cancel")
            }
            ActionButton {
                Layout.maximumWidth: 260
                primary: true
                text: root.picker.accept ?? ""
                usable: root.window.able("accept")
                onClicked: root.window.action("accept")
            }
        }
    }
}
