#!/usr/bin/env bash
# Affiche la section du CHANGELOG d'une version : release-notes.sh 0.1.0
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

version="${1:?version attendue, par exemple 0.1.0}"
notes=$(awk -v title="## [$version]" '
    index($0, title) == 1 { found = 1; next }
    found && (/^## / || /^\[[^]]+\]: /) { exit }
    found
' CHANGELOG.md)

if [[ -z "${notes//[[:space:]]/}" ]]; then
    echo "Erreur : aucune note pour la version $version" >&2
    exit 1
fi
printf '%s\n' "$notes"
