#!/usr/bin/env bash
# Installe hdg-files et son intégration au bureau. Utilisé par le PKGBUILD et l'archive portable.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
[[ -d "$root/packaging" ]] || root="$(dirname "$root")"
id=io.github.hdg_zero.Files
prefix="$HOME/.local"
destdir=""
binary="$root/bin/hdg-files"
[[ -e "$binary" ]] || binary="$root/target/release/hdg-files"
ui="$root/ui"
[[ -d "$ui" ]] || ui="$root/crates/hdg-files/ui"
# Module natif : à côté de l'archive, ou construit par scripts/build-native.sh.
modules="$root/qml"
[[ -d "$modules" ]] || modules="$root/target/qml"
uninstall=false

usage() {
    cat <<EOF
Usage : install.sh [options]
  (sans option)      installe dans ~/.local, sans droit administrateur
  --prefix DOSSIER   préfixe d'installation, par exemple /usr/local
  --destdir DOSSIER  racine temporaire, pour construire un paquet
  --binary FICHIER   programme à installer
  --modules DOSSIER  module QML natif à installer
  --uninstall        retire les fichiers installés sous le préfixe
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --prefix) prefix="${2:?dossier attendu}"; shift 2 ;;
        --destdir) destdir="${2:?dossier attendu}"; shift 2 ;;
        --binary) binary="${2:?fichier attendu}"; shift 2 ;;
        --modules) modules="${2:?dossier attendu}"; shift 2 ;;
        --uninstall) uninstall=true; shift ;;
        -h | --help) usage; exit 0 ;;
        *) echo "Option inconnue : $1" >&2; usage >&2; exit 2 ;;
    esac
done

share="$destdir$prefix/share"
bin="$destdir$prefix/bin/hdg-files"
data="$share/hdg-files"
library="$destdir$prefix/lib/hdg-files"
desktop="$share/applications/$id.desktop"
service="$share/dbus-1/services/$id.service"
icon="$share/icons/hicolor/scalable/apps/$id.svg"
metainfo="$share/metainfo/$id.metainfo.xml"
portal_name=org.freedesktop.impl.portal.desktop.hdg_files
portal="$share/xdg-desktop-portal/portals/hdg-files.portal"
portal_service="$share/dbus-1/services/$portal_name.service"
# systemd ne lit pas ~/.local/lib : dans le dossier personnel, ses unités sont sous share.
units="$destdir$prefix/lib/systemd/user"
[[ "$prefix" != "$HOME/.local" ]] || units="$share/systemd/user"
portal_unit="$units/hdg-files-portal.service"

if $uninstall; then
    rm -fv -- "$bin" "$desktop" "$service" "$icon" "$metainfo" "$portal" "$portal_service" "$portal_unit"
    rm -rf -- "$data" "$library"
else
    [[ -x "$binary" ]] || { echo "Erreur : $binary absent, lancez « cargo build --release »" >&2; exit 1; }
    [[ -e "$modules/HdgFiles/qmldir" ]] || { echo "Erreur : module natif absent, lancez « scripts/build-native.sh »" >&2; exit 1; }
    install -Dm755 "$binary" "$bin"
    # Un fichier retiré de cette version ne doit pas survivre à la mise à jour.
    rm -rf -- "$data" "$library"
    (cd "$ui" && find . -type f -exec install -Dm644 {} "$data/ui/{}" \;)
    install -Dm644 -t "$library/qml/HdgFiles" "$modules"/HdgFiles/{qmldir,*.qmltypes}
    install -Dm755 -t "$library/qml/HdgFiles" "$modules"/HdgFiles/*.so
    install -Dm644 "$root/packaging/arch/$id.desktop" "$desktop"
    install -Dm644 "$root/packaging/arch/$id.svg" "$icon"
    install -Dm644 "$root/packaging/arch/$id.metainfo.xml" "$metainfo"
    install -Dm644 "$root/packaging/arch/hdg-files.portal" "$portal"
    # D-Bus et systemd exigent un chemin absolu, qui dépend du préfixe.
    for file in "$service" "$portal_service" "$portal_unit"; do
        source="$root/packaging/arch/${file##*/}"
        install -dm755 "$(dirname "$file")"
        sed "s|=/usr/bin/|=$prefix/bin/|" "$source" > "$file"
        chmod 644 "$file"
    done
fi

# Dans un paquet, ces caches sont mis à jour par pacman.
if [[ -z "$destdir" ]]; then
    ! command -v update-desktop-database > /dev/null || update-desktop-database -q "$share/applications" || true
    ! command -v gtk4-update-icon-cache > /dev/null || gtk4-update-icon-cache -qtf "$share/icons/hicolor" || true
    if ! $uninstall; then
        echo "hdg-files installé : $bin"
        [[ ":$PATH:" == *":$prefix/bin:"* ]] || echo "Ajoutez $prefix/bin à votre PATH."
        echo "Pour remplacer le gestionnaire actuel : hdg-files --set-default"
        echo "Pour choisir les fichiers des autres applications : hdg-files --set-portal"
    fi
fi
