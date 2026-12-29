#!/usr/bin/env bash
# Compile le module QML natif dans target/qml, où le programme le cherche pendant le développement.
set -euo pipefail
cd "$(dirname "$0")/.."

build=target/native
cmake -S native -B "$build" -DCMAKE_BUILD_TYPE=Release "$@" >/dev/null
cmake --build "$build" --parallel
rm -rf target/qml
mkdir -p target/qml/HdgFiles
cp "$build"/HdgFiles/{qmldir,*.qmltypes,*.so} target/qml/HdgFiles/
