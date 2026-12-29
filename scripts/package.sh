#!/usr/bin/env bash
# Construit le paquet Arch et en extrait l'archive portable : une seule compilation pour les deux.
# À lancer sur Arch, en root dans un conteneur ou en utilisateur sur un poste.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

out=$(realpath -m "${1:-dist}")
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir -p "$out" "$work/build"
git -c safe.directory="$PWD" archive --format=tar.gz --prefix="hdg-files-$version/" \
    -o "$work/build/hdg-files-$version.tar.gz" HEAD
cp packaging/arch/PKGBUILD "$work/build/"

# Options supplémentaires pour makepkg, par exemple MAKEPKG_FLAGS=--nodeps.
read -ra flags <<< "--noconfirm ${MAKEPKG_FLAGS:-}"

# Format fixé ici : celui de makepkg.conf peut différer d'un poste à l'autre.
export PKGEXT=.pkg.tar.zst

# makepkg refuse root : un utilisateur jetable construit à sa place.
if [[ "$(id -u)" -eq 0 ]]; then
    id builder &> /dev/null || useradd -m builder
    chmod 755 "$work"
    chown -R builder "$work/build"
    # shellcheck disable=SC2016  # $1 et $@ appartiennent au bash appelé
    runuser -u builder -- env HOME=/home/builder bash -c 'cd "$1" && shift && makepkg "$@"' _ \
        "$work/build" "${flags[@]}"
else
    (cd "$work/build" && makepkg "${flags[@]}")
fi

package=$(compgen -G "$work/build/hdg-files-$version-*-x86_64.pkg.tar.zst")
cp "$package" "$out/"

name="hdg-files-v$version-x86_64-linux"
mkdir -p "$work/root" "$work/$name/bin" "$work/$name/packaging"
tar -xf "$package" -C "$work/root"
install -m755 "$work/root/usr/bin/hdg-files" "$work/$name/bin/"
cp -R "$work/root/usr/share/hdg-files/ui" "$work/root/usr/lib/hdg-files/qml" "$work/$name/"
cp -R packaging/arch "$work/$name/packaging/"
install -m755 scripts/install.sh "$work/$name/install.sh"
cp README.md CHANGELOG.md LICENSE* "$work/$name/"
tar -C "$work" -czf "$out/$name.tar.gz" "$name"
ls -l "$out"
