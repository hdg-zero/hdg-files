#!/usr/bin/env bash
# Contrôle statique de l'interface (réglages : .qmllint.ini), après scripts/build-native.sh.
# Demande quickshell et qt6-declarative.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

qmllint="${QMLLINT:-/usr/lib/qt6/bin/qmllint}"
modules="${QML_DIR:-/usr/lib/qt6/qml}"

# Chemins absolus : avec un chemin relatif, qmllint ne relie pas les singletons à leur qmldir.
find "$PWD/crates/hdg-files/ui" -name '*.qml' -print0 \
    | xargs -0 "$qmllint" --bare -I "$modules" -I "$PWD/target/qml"
