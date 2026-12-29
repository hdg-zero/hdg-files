"""Scénarios du sélecteur de fichiers. Lancé par test-portal.sh, qui prépare la session."""

import json
import os
import pathlib
import subprocess
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

HOME = pathlib.Path(os.environ["HOME"])
WORK = HOME / "essai"
BACKEND = "org.freedesktop.impl.portal.desktop.hdg_files"
PORTAL = "org.freedesktop.portal.Desktop"
PATH = "/org/freedesktop/portal/desktop"
CLASS = "io.github.hdg_zero.Files.Portal"
APP = "org.exemple.Essai"
IDLE = int(os.environ["HDG_FILES_PORTAL_IDLE"])
PATIENCE = 8
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
loop = GLib.MainContext.default()
serial = 0


def wait(condition, what, patience=PATIENCE):
    end = time.monotonic() + patience
    while not (value := condition()):
        if time.monotonic() > end:
            raise AssertionError(f"délai dépassé : {what}")
        while loop.iteration(False):
            pass
        time.sleep(0.02)
    return value


def settle(seconds=0.4):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        loop.iteration(False)
        time.sleep(0.01)


# ── Fenêtres, clavier ───────────────────────────────────────────────────────────────


def sway(*command):
    return subprocess.run(["swaymsg", *command], check=True, capture_output=True, text=True).stdout


def windows():
    found = {}

    def walk(node):
        if node.get("app_id") == CLASS:
            found[node["name"]] = node
        for child in node["nodes"] + node["floating_nodes"]:
            walk(child)

    walk(json.loads(sway("-t", "get_tree")))
    return found


def keys(*arguments):
    # Un clavier virtuel neuf perd ses premières touches tant que sa disposition n'est pas reçue.
    subprocess.run(["wtype", "-s", "300", *arguments, "-s", "100"], check=True)
    settle(0.3)


# ── Demandes ──────────────────────────────────────────────────────────────────────────────────


class Call:
    """Une demande au sélecteur, comme en ferait xdg-desktop-portal."""

    def __init__(self, method, options="{}", parent="", app=APP, connection=bus, shown=True):
        global serial
        serial += 1
        self.title = f"Essai {serial}"
        self.handle = f"{PATH}/request/essai/{serial}"
        self.answer = None
        self.connection = connection
        arguments = GLib.Variant.new_tuple(
            GLib.Variant("o", self.handle),
            GLib.Variant("s", app),
            GLib.Variant("s", parent),
            GLib.Variant("s", self.title),
            GLib.Variant.parse(GLib.VariantType("a{sv}"), options),
        )
        connection.call(
            BACKEND, PATH, "org.freedesktop.impl.portal.FileChooser", method, arguments,
            GLib.VariantType("(ua{sv})"), Gio.DBusCallFlags.NONE, 2**31 - 1, None, self._answered,
        )  # fmt: skip
        if shown:
            wait(lambda: self.title in windows(), f"fenêtre de {method}")
            settle(0.5)

    def _answered(self, connection, result):
        try:
            self.answer = connection.call_finish(result).unpack()
        except GLib.Error as error:
            self.answer = (None, {"erreur": error.message})

    def close(self, connection=bus):
        connection.call_sync(
            BACKEND, self.handle, "org.freedesktop.impl.portal.Request", "Close", None, None,
            Gio.DBusCallFlags.NONE, 5000, None,
        )  # fmt: skip

    def focus(self):
        sway(f'[title="^{self.title}$"]', "focus")
        settle(0.2)

    def expect(self, code, *names, folder=WORK):
        wait(lambda: self.answer, f"réponse à {self.title}")
        response, results = self.answer
        assert response == code, f"réponse {response}, attendu {code}"
        uris = [(folder / name).as_uri() for name in names]
        assert results.get("uris", []) == uris, f"{results.get('uris')} au lieu de {uris}"
        wait(lambda: self.title not in windows(), "fermeture de la fenêtre")
        return results


def in_folder(extra="", folder=WORK):
    return f"{{'current_folder': <b'{folder}'>{', ' if extra else ''}{extra}}}"


def connection():
    address = Gio.dbus_address_get_for_bus_sync(Gio.BusType.SESSION)
    flags = Gio.DBusConnectionFlags
    return Gio.DBusConnection.new_for_address_sync(
        address, flags.AUTHENTICATION_CLIENT | flags.MESSAGE_BUS_CONNECTION
    )


# ── Scénarios ─────────────────────────────────────────────────────────────────────────────────


def open_one():
    """Ouvrir un fichier au clavier"""
    call = Call("OpenFile", in_folder())
    keys("-k", "End", "-k", "Return")
    assert call.expect(0, "texte.txt")["writable"] is True


def open_filtered():
    """Ouvrir plusieurs fichiers, limités par le filtre MIME"""
    filters = "'multiple': <true>, 'filters': <[('Images', [(uint32 1, 'image/*')])]>"
    call = Call("OpenFile", in_folder(filters))
    keys("-M", "ctrl", "-k", "a", "-m", "ctrl", "-M", "ctrl", "-k", "Return", "-m", "ctrl")
    # Le sous-dossier reste visible, donc sélectionné : des fichiers et un dossier sont refusés.
    assert call.answer is None and call.title in windows()
    keys("-k", "Home", "-k", "Right", "-M", "shift", "-k", "End", "-m", "shift", "-k", "Return")
    results = call.expect(0, "a.png", "c é.png")
    assert results["current_filter"] == ("Images", [(1, "image/*")])


def open_all():
    """Tout sélectionner puis valider, sans avoir touché un élément"""
    inner = WORK / "Sous-dossier"
    call = Call("OpenFile", in_folder("'multiple': <true>", folder=inner))
    keys("-M", "ctrl", "-k", "a", "-m", "ctrl", "-k", "Return")
    call.expect(0, "1.txt", "2.txt", folder=inner)


def cancel():
    """Annuler avec Échap"""
    call = Call("OpenFile", in_folder())
    keys("-k", "Escape")
    call.expect(1)


def folder():
    """Choisir un dossier, et le retenir pour l'application"""
    call = Call("OpenFile", in_folder("'directory': <true>"))
    keys("-M", "ctrl", "-k", "Return", "-m", "ctrl")
    call.expect(0, "")
    call = Call("OpenFile", "{'directory': <true>}")
    keys("-M", "ctrl", "-k", "Return", "-m", "ctrl")
    call.expect(0, "")


def malformed():
    """Options mal typées, inconnues et parent invalide"""
    names = ("accept_label", "modal", "multiple", "directory", "filters", "current_filter",
             "choices", "current_folder", "current_name", "current_file", "files")  # fmt: skip
    options = ", ".join(f"'{name}': <(uint32 7, @as [])>" for name in names)
    for method in ("OpenFile", "SaveFile", "SaveFiles"):
        call = Call(method, f"{{{options}, 'inconnue': <1>}}", parent="wayland:absent")
        keys("-k", "Escape")
        call.expect(1)


def choices():
    """Choix ajoutés par l'application"""
    lists = "'choices': <[('enc', '<b>', [('u', 'UTF-8'), ('l', 'Latin')], 'l'), ('ro', 'R', @a(ss) [], 'true')]>"
    call = Call("OpenFile", in_folder(lists))
    keys("-k", "End", "-k", "Return")
    assert call.expect(0, "texte.txt")["choices"] == [("enc", "l"), ("ro", "true")]


def save_new():
    """Enregistrer sous un nouveau nom, sans créer le fichier"""
    call = Call("SaveFile", in_folder("'current_name': <'rapport.pdf'>"))
    # Le radical est sélectionné : la saisie garde l'extension.
    keys("bilan")
    keys("-k", "Return")
    call.expect(0, "bilan.pdf")
    assert not (WORK / "bilan.pdf").exists()


def save_existing():
    """Confirmer avant de remplacer, sans toucher au fichier"""
    call = Call("SaveFile", in_folder("'current_name': <'texte.txt'>"))
    keys("-k", "Return")
    keys("-k", "Escape")
    assert call.answer is None and call.title in windows(), "Échap ferme la confirmation seule"
    keys("-k", "Return")
    assert call.answer is None, "aucune réponse sans confirmation"
    keys("-k", "Tab", "-k", "Return")
    call.expect(0, "texte.txt")
    assert (WORK / "texte.txt").read_text() == "contenu"


def save_current_file():
    """Enregistrer à la place du fichier courant"""
    call = Call("SaveFile", f"{{'current_file': <b'{WORK}/neuf.txt'>}}")
    keys("-k", "Return")
    call.expect(0, "neuf.txt")


def save_dangerous():
    """Nom qui tente de sortir du dossier"""
    for name in ("../../evasion", "..", "/etc/passwd"):
        call = Call("SaveFile", in_folder(f"'current_name': <'{name}'>"))
        keys("-k", "Return")
        if call.answer:
            uri = call.answer[1]["uris"][0]
            assert GLib.path_get_dirname(uri) == WORK.as_uri() and ".." not in uri, uri
        else:
            keys("-k", "Escape")
            call.expect(1)


def save_files():
    """Enregistrer plusieurs fichiers : même nombre, même ordre"""
    files = "'files': <[b'z.txt', b'texte.txt', b'../x', b'\\377.bin', b'a.txt']>"
    call = Call("SaveFiles", in_folder(files))
    keys("-M", "ctrl", "-k", "Return", "-m", "ctrl")
    wait(lambda: call.answer, "réponse à SaveFiles")
    response, results = call.answer
    uris = [uri.removeprefix(WORK.as_uri() + "/") for uri in results["uris"]]
    assert response == 0 and len(uris) == 5, uris
    assert uris[0] == "z.txt" and uris[3] == "%FF.bin" and uris[4] == "a.txt", uris
    assert uris[1] != "texte.txt" and "/" not in uris[2] and ".." not in uris[2], uris


def close_request():
    """Close : refusé à un tiers, obéi pour l'auteur"""
    call = Call("OpenFile", in_folder())
    try:
        call.close(connection())
        raise AssertionError("un tiers a fermé la demande")
    except GLib.Error as error:
        assert "AccessDenied" in error.message, error.message
    assert call.title in windows()
    call.close()
    call.expect(2)


def close_during_confirmation():
    """Close pendant la confirmation de remplacement"""
    call = Call("SaveFile", in_folder("'current_name': <'texte.txt'>"))
    keys("-k", "Return")
    call.close()
    call.expect(2)


def simultaneous():
    """Deux demandes en même temps"""
    first, second = Call("OpenFile", in_folder()), Call("SaveFile", in_folder("'current_name': <'x'>"))
    first.focus()
    keys("-k", "End", "-k", "Return")
    first.expect(0, "texte.txt")
    assert second.answer is None and second.title in windows()
    second.focus()
    keys("-k", "Return")
    second.expect(0, "x")


def lost_caller():
    """Appelant disparu : sa fenêtre se ferme"""
    other = connection()
    call = Call("OpenFile", in_folder(), connection=other)
    other.close_sync()
    wait(lambda: call.title not in windows(), "fermeture de la fenêtre")


def narrow():
    """Tuile étroite"""
    call = Call("SaveFile", in_folder("'current_name': <'étroit.txt'>"))
    sway(f'[title="^{call.title}$"]', "floating", "enable")
    settle()
    sway(f'[title="^{call.title}$"]', "resize", "set", "360", "480")
    settle()
    rect = windows()[call.title]["rect"]
    assert rect["width"] == 360, f"largeur minimale de {rect['width']}"
    keys("-k", "Return")
    call.expect(0, "étroit.txt")


def resized():
    """Garder le clavier quand la fenêtre change de largeur"""
    call = Call("OpenFile", in_folder())
    for command in (("floating", "enable"), ("resize", "set", "360", "480"), ("floating", "disable")):
        sway(f'[title="^{call.title}$"]', *command)
        settle()
    keys("-k", "End", "-k", "Return")
    call.expect(0, "texte.txt")


def preferences():
    """config.toml n'est pas écrit par le sélecteur"""
    assert not (HOME / ".config/hdg-files/config.toml").exists()


def idle():
    """Arrêt sans demande, puis nouveau départ"""
    owner = lambda: bus.call_sync(  # noqa: E731
        "org.freedesktop.DBus", "/", "org.freedesktop.DBus", "NameHasOwner",
        GLib.Variant("(s)", (BACKEND,)), None, Gio.DBusCallFlags.NONE, 5000, None,
    ).unpack()[0]  # fmt: skip
    wait(lambda: not owner(), "arrêt du service", IDLE + 10)
    cancel()


def activation():
    """--set-portal et --unset-portal"""
    folder = HOME / ".config/xdg-desktop-portal"
    conf = folder / "hyprland-portals.conf"
    run = lambda option: subprocess.run(  # noqa: E731
        ["hdg-files", option], check=True, capture_output=True, text=True
    ).stdout
    assert "restart xdg-desktop-portal" in run("--set-portal")
    created = conf.read_text()
    assert "default=hyprland;gtk\n" in created, created
    assert "org.freedesktop.impl.portal.FileChooser=hdg-files;gtk\n" in created, created
    run("--unset-portal")
    assert not conf.exists()
    mine = "# à moi\n[preferred]\ndefault=gtk\norg.freedesktop.impl.portal.FileChooser=kde\n"
    conf.write_text(mine)
    run("--set-portal")
    assert "default=gtk\n" in conf.read_text() and "=hdg-files;kde\n" in conf.read_text()
    run("--unset-portal")
    assert conf.read_text() == mine, conf.read_text()
    conf.unlink()


def real_portal():
    """À travers xdg-desktop-portal"""
    program = next(
        (p for p in ("/usr/lib/xdg-desktop-portal", "/usr/libexec/xdg-desktop-portal")
         if os.path.exists(p)), None)  # fmt: skip
    if program is None:
        return "xdg-desktop-portal absent"
    subprocess.run(["hdg-files", "--set-portal"], check=True, capture_output=True)
    # Avant la version 1.21, un .portal du dossier personnel n'est pas lu : dossier imposé.
    folder = HOME / "portails"
    folder.mkdir()
    for file in (
        HOME / ".local/share/xdg-desktop-portal/portals/hdg-files.portal",
        HOME / ".config/xdg-desktop-portal/hyprland-portals.conf",
    ):
        (folder / file.name).write_bytes(file.read_bytes())
    process = subprocess.Popen(
        [program, "--replace"], env={**os.environ, "XDG_DESKTOP_PORTAL_DIR": str(folder)},
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )  # fmt: skip
    try:
        for method, options, press, code, names in (
            ("OpenFile", "'multiple': <true>", ("-k", "End", "-k", "Return"), 0, ["texte.txt"]),
            ("SaveFile", "'current_name': <'neuf.txt'>", ("-k", "Return"), 0, ["neuf.txt"]),
            ("SaveFiles", "'files': <[b'2.txt', b'1.txt']>",
             ("-M", "ctrl", "-k", "Return", "-m", "ctrl"), 0, ["2.txt", "1.txt"]),
            ("OpenFile", "'modal': <true>", ("-k", "Escape"), 1, []),
            ("OpenFile", "'modal': <true>", None, None, []),
        ):  # fmt: skip
            ask_portal(method, options, press, code, names)
    finally:
        process.terminate()
        process.wait()


def offers_files():
    """Le portail lancé par ce scénario a remplacé celui que Qt a pu démarrer, sans sélecteur."""
    try:
        return bus.call_sync(
            PORTAL, PATH, "org.freedesktop.DBus.Properties", "Get",
            GLib.Variant("(ss)", ("org.freedesktop.portal.FileChooser", "version")),
            None, Gio.DBusCallFlags.NONE, 5000, None,
        )  # fmt: skip
    except GLib.Error:
        return None


def ask_portal(method, options, press, code, names):
    global serial
    serial += 1
    title, token, answers = f"Portail {serial}", f"t{serial}", []
    handle = f"{PATH}/request/{bus.get_unique_name()[1:].replace('.', '_')}/{token}"
    signal = bus.signal_subscribe(
        PORTAL, "org.freedesktop.portal.Request", "Response", handle, None,
        Gio.DBusSignalFlags.NONE, lambda *a: answers.append(a[5].unpack()),
    )  # fmt: skip
    options = f"{{'handle_token': <'{token}'>, 'current_folder': <b'{WORK}'>, {options}}}"
    arguments = GLib.Variant.new_tuple(
        GLib.Variant("s", ""), GLib.Variant("s", title),
        GLib.Variant.parse(GLib.VariantType("a{sv}"), options),
    )  # fmt: skip
    call = lambda path, interface, name, body: bus.call_sync(  # noqa: E731
        PORTAL, path, interface, name, body, None, Gio.DBusCallFlags.NONE, 30000, None
    )
    wait(offers_files, "démarrage du portail")
    call(PATH, "org.freedesktop.portal.FileChooser", method, arguments)
    wait(lambda: title in windows(), "fenêtre demandée par le portail")
    settle(0.5)
    if press is None:
        call(handle, "org.freedesktop.portal.Request", "Close", None)
        wait(lambda: title not in windows(), "fermeture par le portail")
    else:
        keys(*press)
        response, results = wait(lambda: answers and answers[0], "signal Response")
        assert response == code, f"{method} : réponse {response}"
        assert results.get("uris", []) == [(WORK / n).as_uri() for n in names], results
    bus.signal_unsubscribe(signal)


SCENARIOS = (
    open_one, open_all, open_filtered, cancel, folder, malformed, choices, save_new,
    save_existing, save_current_file, save_dangerous, save_files, close_request,
    close_during_confirmation, simultaneous, lost_caller, narrow, resized, preferences, activation,
    real_portal, idle,
)  # fmt: skip


def main():
    (WORK / "Sous-dossier").mkdir(parents=True)
    for name in ("1.txt", "2.txt"):
        (WORK / "Sous-dossier" / name).touch()
    pixel = bytes.fromhex(
        "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c489"
        "0000000d49444154789c6360606060000000050001a5f645400000000049454e44ae426082"
    )
    for name in ("a.png", "c é.png"):
        (WORK / name).write_bytes(pixel)
    (WORK / "texte.txt").write_text("contenu")
    chosen = sys.argv[1:]
    failures = 0
    for scenario in SCENARIOS:
        if chosen and scenario.__name__ not in chosen:
            continue
        try:
            skipped = scenario()
            print("ignoré" if skipped else "réussi", "·", scenario.__doc__, skipped or "", flush=True)
        except (AssertionError, GLib.Error, subprocess.CalledProcessError) as error:
            failures += 1
            print("ÉCHEC  ·", scenario.__doc__, "·", error, flush=True)
            # Une fenêtre restée ouverte prendrait les touches du scénario suivant.
            for title in windows():
                sway(f'[title="^{title}$"]', "kill")
            settle()
    sys.exit(1 if failures else 0)


main()
