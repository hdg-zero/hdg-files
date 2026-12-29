pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import "../components"
import "../services"
import "../theme"

// Pages d'un PDF, l'une sous l'autre. Seules celles à l'écran et leurs voisines sont demandées.
ListView {
    id: root

    required property int turn
    // Hauteur de chaque page pour une largeur de 1.
    required property var ratios
    readonly property int current: Math.max(0, indexAt(width / 2, contentY + height / 2)) + 1
    readonly property real pageWidth: width - 16
    readonly property int wanted: Math.max(1, Math.round(pageWidth * Screen.devicePixelRatio))

    // `part` : portion de la hauteur visible.
    function scroll(part) {
        const last = originY + contentHeight - height;
        contentY = Math.max(originY, Math.min(last, contentY + part * height));
    }

    function goTo(end) {
        if (end) {
            positionViewAtEnd();
        } else {
            positionViewAtBeginning();
        }
    }

    // Un autre document se lit depuis son début.
    onTurnChanged: positionViewAtBeginning()

    model: ratios.length
    spacing: 10
    clip: true
    cacheBuffer: 400
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: Bar {}

    delegate: Rectangle {
        id: sheet

        required property int index
        property bool failed: false

        function ask() {
            Bridge.request("preview-page", { turn: root.turn, page: index, width: root.wanted });
        }

        width: root.pageWidth
        height: Math.round(width * (root.ratios[index] ?? 1.414))
        color: "white"

        // En défilant vite ou en redimensionnant, les pages dépassées ne sont pas demandées.
        Timer {
            id: patience
            interval: 40
            running: true
            onTriggered: sheet.ask()
        }
        Connections {
            target: root
            function onWantedChanged() {
                patience.restart();
            }
            function onTurnChanged() {
                picture.source = "";
                sheet.failed = false;
                patience.restart();
            }
        }
        Connections {
            target: Bridge
            function onTold(news) {
                if (news.type === "preview-page" && news.turn === root.turn && news.page === sheet.index) {
                    sheet.failed = news.url === "";
                    if (!sheet.failed) {
                        picture.source = news.url;
                    }
                }
            }
        }
        Image {
            id: picture
            anchors.fill: parent
            asynchronous: true
            // L'image précédente reste affichée pendant un changement de largeur.
            retainWhileLoading: true
            cache: false
        }
        Text {
            anchors.centerIn: parent
            visible: sheet.failed
            text: qsTr("Cette page ne s'affiche pas")
            textFormat: Text.PlainText
            color: "#555555"
            font.family: Theme.fontFamily
            font.pixelSize: Theme.fontSizeBody
        }
    }
}
