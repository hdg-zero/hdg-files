#!/usr/bin/env bash
# Vérifie que Cargo.toml, PKGBUILD et CHANGELOG.md portent la même version, et le tag s'il est donné.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

cargo_version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)
pkgbuild_version=$(sed -n 's/^pkgver=//p' packaging/arch/PKGBUILD)

fail() {
    echo "Erreur : $1" >&2
    exit 1
}

[[ -n "$cargo_version" ]] || fail "version absente de Cargo.toml"
[[ "$pkgbuild_version" == "$cargo_version" ]] || fail "PKGBUILD ($pkgbuild_version) diffère de Cargo.toml ($cargo_version)"
grep -qF "## [$cargo_version]" CHANGELOG.md || fail "CHANGELOG.md n'a pas de section $cargo_version"
if [[ $# -gt 0 && "$1" != "v$cargo_version" ]]; then
    fail "le tag $1 ne correspond pas à la version $cargo_version"
fi
echo "Version $cargo_version cohérente."
