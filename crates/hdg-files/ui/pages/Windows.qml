pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import "../services"

// Une fenêtre par numéro annoncé par le programme.
Scope {
    // L'interface installée ne change pas en cours d'exécution.
    Component.onCompleted: Quickshell.watchFiles = false

    Variants {
        model: Bridge.order
        FileWindow {}
    }
}
