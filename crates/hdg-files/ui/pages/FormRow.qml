pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import "../components"
import "../services"
import "../theme"

// Ligne d'un formulaire, selon sa nature. Un champ garde sa saisie : seule la valeur de départ
// est lue, pour qu'une réponse du programme n'écrase pas une frappe plus récente.
ColumnLayout {
    id: root

    property var info: null
    required property var dialog
    readonly property string kind: info?.kind ?? ""
    readonly property bool typed: kind === "text" || kind === "password"

    visible: info?.visible ?? false
    enabled: info?.enabled ?? false
    spacing: 4

    Component.onCompleted: dialog.fields.push(root)

    function set(value) {
        dialog.set(info.key, value);
    }

    function take() {
        const field = body.item?.field ?? body.item;
        field.forceActiveFocus(Qt.TabFocusReason);
        if (typed) {
            if (info.select === null) {
                field.selectAll();
            } else {
                field.select(0, info.select);
            }
        }
    }

    UiText {
        visible: root.typed && text !== ""
        Layout.fillWidth: true
        secondary: true
        font.pixelSize: Theme.fontSizeSmall
        text: root.info?.label ?? ""
    }
    Loader {
        id: body
        Layout.fillWidth: true
        sourceComponent: ({
            text: field, password: field, choice: choice, switch: toggle, check: check, number: number, info: value,
            keycap: keycap, swatches: swatches, note: note, list: list, preview: preview
        })[root.kind] ?? null
    }
    UiText {
        readonly property bool wrong: !!root.info?.error
        visible: text !== "" && root.typed
        Layout.fillWidth: true
        font.pixelSize: Theme.fontSizeSmall
        color: wrong ? Theme.danger : Theme.textMuted
        wrapMode: Text.Wrap
        text: root.info?.error || root.info?.detail || ""
    }

    // Libellé et précision, à gauche d'un réglage.
    component Heading: Column {
        Layout.fillWidth: true
        spacing: 2
        UiText {
            width: parent.width
            text: root.info?.label ?? ""
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            maximumLineCount: 3
        }
        UiText {
            visible: text !== ""
            width: parent.width
            muted: true
            font.pixelSize: Theme.fontSizeSmall
            wrapMode: Text.Wrap
            text: root.info?.detail ?? ""
        }
    }

    Component {
        id: field
        InputField {
            masked: root.kind === "password"
            faulty: !!root.info?.error
            placeholderText: root.info?.placeholder ?? ""
            Accessible.name: root.info?.label ?? ""
            onTextEdited: root.set(text)
            onAccepted: root.dialog.accept()
            Component.onCompleted: text = root.info.value
        }
    }
    Component {
        id: choice
        RowLayout {
            readonly property Item field: options
            spacing: Theme.spacingMd
            Heading {}
            Dropdown {
                id: options
                Layout.preferredWidth: Math.min(230, root.width * 0.5)
                label: root.info?.label ?? ""
                model: root.info?.options ?? []
                onActivated: index => root.set(index)
                Component.onCompleted: currentIndex = root.info.value
            }
        }
    }
    Component {
        id: toggle
        RowLayout {
            readonly property Item field: knob
            spacing: Theme.spacingMd
            Heading {}
            Toggle {
                id: knob
                text: root.info?.label ?? ""
                onToggled: root.set(checked)
                Component.onCompleted: checked = root.info.value
            }
        }
    }
    Component {
        id: check
        Check {
            text: root.info?.label ?? ""
            onToggled: root.set(checked)
            Component.onCompleted: checked = root.info.value
        }
    }
    Component {
        id: number
        RowLayout {
            id: counter

            readonly property Item field: digits
            property int current: 0

            function put(value) {
                current = Math.max(root.info.min, Math.min(root.info.max, value));
                digits.text = current;
                root.set(current);
            }

            spacing: 4
            Component.onCompleted: {
                current = root.info.value;
                digits.text = current;
            }
            Heading {}
            IconButton {
                glyph: Glyphs.minus
                size: 14
                text: qsTr("Moins")
                onClicked: counter.put(counter.current - 1)
            }
            InputField {
                id: digits
                Layout.fillWidth: false
                Layout.preferredWidth: 84
                horizontalAlignment: Text.AlignHCenter
                Accessible.name: root.info?.label ?? ""
                validator: IntValidator { bottom: root.info?.min ?? 0; top: root.info?.max ?? 0 }
                onTextEdited: {
                    if (acceptableInput) {
                        counter.current = Number(text);
                        root.set(counter.current);
                    }
                }
                onEditingFinished: text = counter.current
                onActiveFocusChanged: !activeFocus && (text = counter.current)
                Keys.onUpPressed: counter.put(counter.current + 1)
                Keys.onDownPressed: counter.put(counter.current - 1)
            }
            IconButton {
                glyph: Glyphs.plus
                size: 14
                text: qsTr("Plus")
                onClicked: counter.put(counter.current + 1)
            }
        }
    }
    Component {
        id: value
        RowLayout {
            spacing: Theme.spacingSm
            UiText {
                Layout.preferredWidth: Math.min(implicitWidth, root.width * 0.45)
                Layout.alignment: Qt.AlignTop
                Layout.topMargin: 5
                secondary: true
                text: root.info?.label ?? ""
            }
            TextEdit {
                Layout.fillWidth: true
                Layout.topMargin: 5
                Layout.bottomMargin: 5
                readOnly: true
                selectByMouse: true
                textFormat: TextEdit.PlainText
                horizontalAlignment: Text.AlignRight
                wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
                text: String(root.info?.value ?? "")
                color: Theme.textPrimary
                selectionColor: Theme.accent
                selectedTextColor: Theme.accentInk
                font.family: Theme.fontFamily
                font.pixelSize: Theme.fontSizeBody
                Accessible.name: root.info?.label ?? ""
            }
            IconButton {
                visible: !!root.info?.action
                glyph: Glyphs[root.info?.action ?? "next"]
                size: 14
                text: root.info?.action === "copy" ? qsTr("Copier") : root.info?.action === "open" ? qsTr("Ouvrir") : qsTr("Modifier")
                onClicked: root.set(true)
            }
        }
    }
    Component {
        id: keycap
        RowLayout {
            spacing: Theme.spacingMd
            UiText {
                Layout.fillWidth: true
                secondary: true
                wrapMode: Text.Wrap
                text: root.info?.label ?? ""
            }
            UiText {
                horizontalAlignment: Text.AlignRight
                Layout.maximumWidth: root.width * 0.55
                wrapMode: Text.Wrap
                text: String(root.info?.value ?? "")
            }
        }
    }
    Component {
        id: swatches
        RowLayout {
            id: palette

            // Nom, couleur, nom, couleur…
            readonly property var colors: root.info?.options ?? []
            property string current: root.info?.value ?? ""

            spacing: Theme.spacingMd
            Heading {}
            Flow {
                Layout.preferredWidth: Math.min(palette.colors.length / 2 * 30, root.width * 0.6)
                spacing: 6
                layoutDirection: Qt.RightToLeft
                Repeater {
                    model: palette.colors.length / 2
                    AbstractButton {
                        id: dot

                        required property int index
                        // La disposition part de la droite : le premier reste à gauche.
                        readonly property int rank: palette.colors.length / 2 - 1 - index
                        readonly property string shade: palette.colors[2 * rank + 1] ?? "#000000"

                        implicitWidth: 24
                        implicitHeight: 24
                        focusPolicy: Qt.StrongFocus
                        hoverEnabled: true
                        text: palette.colors[2 * rank] ?? ""
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: text
                        Accessible.checked: palette.current === shade
                        onClicked: {
                            palette.current = shade;
                            root.set(shade);
                        }
                        Tip {
                            visible: dot.hovered
                            text: dot.text
                        }
                        background: Rectangle {
                            radius: 12
                            color: "transparent"
                            border.width: palette.current === dot.shade || dot.visualFocus ? 2 : 0
                            border.color: dot.visualFocus ? Theme.textPrimary : dot.shade
                        }
                        contentItem: Item {
                            Rectangle {
                                anchors.centerIn: parent
                                width: 16
                                height: 16
                                radius: 8
                                color: dot.shade
                                opacity: root.enabled ? 1 : 0.4
                            }
                        }
                    }
                }
            }
        }
    }
    Component {
        id: note
        TextEdit {
            readOnly: true
            selectByMouse: true
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.WrapAtWordBoundaryOrAnywhere
            text: String(root.info?.value ?? "")
            color: Theme.textSecondary
            selectionColor: Theme.accent
            selectedTextColor: Theme.accentInk
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontSizeBody
        }
    }
    Component {
        id: list
        ListView {
            id: options

            implicitHeight: Math.min(300, Math.max(44, contentHeight))
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            activeFocusOnTab: true
            model: root.info?.items.length ?? 0
            currentIndex: root.info?.value ?? -1
            highlightFollowsCurrentItem: false
            ScrollBar.vertical: Bar {}
            Accessible.role: Accessible.List

            function choose(index) {
                if (index >= 0 && index < count) {
                    positionViewAtIndex(index, ListView.Contain);
                    root.set(index);
                }
            }
            Keys.onDownPressed: choose((root.info?.value ?? -1) + 1)
            Keys.onUpPressed: choose(root.info.value - 1)

            delegate: Item {
                id: option

                required property int index
                readonly property var item: root.info?.items[index] ?? ({ title: "", detail: "", themed: [] })
                readonly property bool chosen: root.info?.value === index

                width: ListView.view.width - 12
                height: 44
                Accessible.role: Accessible.ListItem
                Accessible.name: item.title
                Accessible.selected: chosen

                Rectangle {
                    anchors.fill: parent
                    anchors.bottomMargin: 2
                    radius: Theme.radius
                    color: option.chosen ? Theme.selection : mouse.containsMouse ? Theme.surface : "transparent"
                    border.width: option.chosen ? 1 : 0
                    border.color: options.activeFocus ? Theme.accent : Theme.selectionLine
                }
                FileIcon {
                    x: 8
                    anchors.verticalCenter: parent.verticalCenter
                    size: 28
                    row: ({ icon: "program", themed: option.item.themed })
                }
                UiText {
                    x: 46
                    y: option.item.detail === "" ? 13 : 5
                    width: parent.width - 56
                    text: option.item.title
                }
                UiText {
                    x: 46
                    y: 22
                    width: parent.width - 56
                    muted: true
                    font.pixelSize: Theme.fontSizeSmall
                    text: option.item.detail
                }
                MouseArea {
                    id: mouse
                    anchors.fill: parent
                    hoverEnabled: true
                    onClicked: root.set(option.index)
                    onDoubleClicked: root.dialog.accept()
                }
            }
        }
    }
    Component {
        id: preview
        ListView {
            implicitHeight: Math.min(240, contentHeight)
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            model: root.info?.items.length ?? 0
            ScrollBar.vertical: Bar {}

            delegate: RowLayout {
                id: change

                required property int index
                readonly property var item: root.info?.items[index] ?? ({ title: "", detail: "", error: null })

                width: ListView.view.width - 12
                height: 26
                spacing: Theme.spacingSm

                UiText {
                    Layout.fillWidth: true
                    Layout.preferredWidth: 10
                    secondary: true
                    elide: Text.ElideMiddle
                    text: change.item.title
                }
                Glyph {
                    size: 13
                    text: Glyphs.next
                }
                UiText {
                    Layout.fillWidth: true
                    Layout.preferredWidth: 10
                    elide: Text.ElideMiddle
                    color: change.item.error ? Theme.danger : Theme.textPrimary
                    text: change.item.error ? `${change.item.detail} : ${change.item.error}` : change.item.detail
                }
            }
        }
    }
}
