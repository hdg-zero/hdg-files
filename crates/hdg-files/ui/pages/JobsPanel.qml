pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../components"
import "../services"
import "../theme"

// Opérations en cours, avec leur progression. Rien à l'écran quand il n'y en a pas.
Item {
    id: root

    readonly property var jobs: Bridge.jobs

    visible: jobs.length > 0
    implicitHeight: visible ? Math.min(list.contentHeight, 156) + 1 : 0

    Rectangle {
        width: parent.width
        height: 1
        color: Theme.line
    }
    ListView {
        id: list
        anchors.fill: parent
        anchors.topMargin: 1
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        model: root.jobs.length
        ScrollBar.vertical: Bar {}

        delegate: Item {
            id: job

            required property int index
            readonly property var info: root.jobs[index] ?? ({ title: "", detail: "", fraction: null })

            width: ListView.view.width
            height: 52
            Accessible.role: Accessible.ProgressBar
            Accessible.name: info.title

            UiText {
                x: 16
                y: 8
                width: parent.width - 32 - stop.width - detail.width - 12
                text: job.info.title
                elide: Text.ElideMiddle
            }
            UiText {
                id: detail
                anchors.right: stop.left
                anchors.rightMargin: 8
                y: 8
                width: Math.min(implicitWidth, parent.width / 2)
                secondary: true
                text: job.info.detail
                font.features: ({ tnum: 1 })
            }
            Rectangle {
                x: 16
                y: 34
                width: parent.width - 32 - stop.width - 8
                height: 4
                radius: 2
                color: Theme.control
                clip: true

                Rectangle {
                    // Durée inconnue : un segment fixe, sans animation à redessiner.
                    x: job.info.fraction === null ? parent.width * 0.35 : 0
                    width: parent.width * (job.info.fraction ?? 0.3)
                    height: parent.height
                    radius: 2
                    color: Theme.accent
                }
            }
            IconButton {
                id: stop
                anchors.right: parent.right
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                glyph: Glyphs.close
                size: 14
                text: qsTr("Arrêter")
                onClicked: Bridge.request("cancel-job", { job: job.info.id })
            }
        }
    }
}
