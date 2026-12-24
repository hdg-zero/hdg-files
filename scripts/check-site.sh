#!/usr/bin/env bash
# Vérifie la documentation interactive avant sa publication : syntaxe, liens et accord avec le code.
set -euo pipefail
cd "$(dirname "$0")/.."

status=0
fail() {
    echo "✗ $*" >&2
    status=1
}

node --check site/data.js || status=1
node --check site/app.js || status=1

# Fichiers locaux, et fichiers du dépôt désignés par un lien GitHub.
while read -r link; do
    case $link in
        https://github.com/hdg-zero/hdg-files/blob/main/*) file=${link#*/blob/main/} ;;
        http* | '#'*) continue ;;
        *) file=site/$link ;;
    esac
    [[ -e $file ]] || fail "lien sans cible : $link"
done < <(grep -oP '(?:href|src)="\K[^"]+' site/index.html)

# Chaque ancre et chaque identifiant employé par le script existe dans la page.
while read -r id; do
    grep -q "id=\"$id\"" site/index.html || fail "identifiant absent de la page : $id"
done < <({
    grep -oP 'href="#\K[^"]+' site/index.html
    grep -oP '\$\("\K[^"]+' site/app.js
} | sort -u)

# Chaque préférence de l'application est documentée. La taille de la fenêtre n'en est pas une.
while read -r field; do
    key=${field//_/-}
    case $key in window-* | maximized) continue ;; esac
    grep -q "key: \"$key\"" site/data.js || fail "préférence absente du site : $key"
done < <(sed -n '/^pub struct Config {/,/^}/p' crates/hdg-files-core/src/config.rs | grep -oP '^\s+pub \K\w+')

while read -r color; do
    grep -q "\"$color\"" site/data.js || fail "accent absent du site : $color"
done < <(sed -n '/ACCENTS/,/^];/p' crates/hdg-files/src/theme.rs | grep -oP '#[0-9a-f]{6}')

cmp -s docs/images/grille.png site/grille.png || fail "site/grille.png diffère de docs/images/grille.png"

((status == 0)) && echo "Site vérifié."
exit "$status"
