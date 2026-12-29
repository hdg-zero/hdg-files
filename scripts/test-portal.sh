#!/usr/bin/env bash
# Essaie le sélecteur de fichiers de bout en bout, dans une session Wayland sans écran et sur un
# bus D-Bus privé : ni le bureau, ni les fichiers de l'utilisateur ne sont touchés.
#
#   scripts/test-portal.sh [programme [scénario…]]     par défaut target/debug/hdg-files
#
# Demande quickshell, sway, wtype, xdg-desktop-portal et PyGObject (python3-gi, python-gobject).
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
binary="$(realpath "${1:-target/debug/hdg-files}")"
[[ -x "$binary" ]] || { echo "Erreur : $binary absent, lancez « cargo build » et « scripts/build-native.sh »" >&2; exit 1; }
for tool in quickshell sway swaymsg wtype dbus-run-session; do
    command -v "$tool" > /dev/null || { echo "Erreur : $tool absent" >&2; exit 1; }
done

work="$(mktemp -d)"
sway_pid=""
cleanup() {
    [[ -z "$sway_pid" ]] || kill "$sway_pid" 2> /dev/null || true
    [[ -z "$sway_pid" ]] || wait "$sway_pid" 2> /dev/null || true
    rm -rf -- "$work"
}
trap cleanup EXIT

export HOME="$work/home" XDG_RUNTIME_DIR="$work/run"
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"
export XDG_STATE_HOME="$HOME/.local/state" XDG_CACHE_HOME="$HOME/.cache"
export XDG_CURRENT_DESKTOP=Hyprland LANG=C.UTF-8
mkdir -p "$HOME"
install -dm700 "$XDG_RUNTIME_DIR"

scripts/install.sh --prefix "$HOME/.local" --binary "$binary" > /dev/null
export PATH="$HOME/.local/bin:$PATH"

export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
export QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software HDG_FILES_PORTAL_IDLE=3 HDG_FILES_LOG=info
unset DISPLAY WAYLAND_DISPLAY SWAYSOCK DBUS_SESSION_BUS_ADDRESS
printf '%s\n' 'output HEADLESS-1 resolution 1100x760' 'default_border none' 'xwayland disable' \
    > "$work/sway.conf"
# Le paquet donne à sway une capacité que les conteneurs refusent ; une copie ne l'a pas.
cp -- "$(command -v sway)" "$work/sway"
"$work/sway" --config "$work/sway.conf" > "$work/sway.log" 2>&1 &
sway_pid=$!
for _ in {1..100}; do
    SWAYSOCK="$(find "$XDG_RUNTIME_DIR" -name 'sway-ipc.*' -print -quit)"
    WAYLAND_DISPLAY="$(cd "$XDG_RUNTIME_DIR" && find . -name 'wayland-*' ! -name '*.lock' -printf '%f\n' -quit)"
    [[ -z "$SWAYSOCK" || -z "$WAYLAND_DISPLAY" ]] || break
    sleep 0.1
done
[[ -n "$SWAYSOCK" && -n "$WAYLAND_DISPLAY" ]] || { cat "$work/sway.log" >&2; exit 1; }
export SWAYSOCK WAYLAND_DISPLAY

# Le paquet python3-gi vise le Python du système, pas une autre version présente dans le PATH.
dbus-run-session -- "${PYTHON:-/usr/bin/python3}" scripts/test-portal.py "${@:2}" 2> "$work/journal" || {
    tail -n 40 "$work/journal" >&2
    exit 1
}

# Une erreur QML n'arrête pas la fenêtre : elle ne se voit que dans le journal.
if grep -E 'TypeError|ReferenceError|Unable to assign|[Bb]inding loop|Failed to load|demande refusée' "$work/journal" >&2; then
    echo "Erreur : l'interface a signalé une erreur" >&2
    exit 1
fi
