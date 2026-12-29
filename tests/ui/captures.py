#!/usr/bin/env python3
"""Refait les images de docs/images et du site, dans la vraie fenêtre et sans écran.

    python3 tests/ui/captures.py       demande aussi ImageMagick et bsdtar
"""

import shutil
import subprocess
import tempfile
import time
from pathlib import Path

import conftest
from conftest import ROOT, Desk, until

IMAGES = ROOT / "docs/images"
SIZE = (1080, 680)
conftest.CAPTURES = IMAGES


def session(work, size=SIZE):
    with tempfile.TemporaryDirectory() as folder:
        desk = Desk(Path(folder), size)
        try:
            desk.home.rmdir()
            subprocess.check_call([ROOT / "scripts/demo-home.sh", desk.home], stdout=subprocess.DEVNULL)
            work(desk)
            assert desk.errors() == []
        finally:
            desk.close()


def shoot(desk, name):
    # La souris dans un coin : aucune ligne n'est survolée.
    desk.move(desk.size[0] - 4, desk.size[1] - 70)
    time.sleep(0.5)
    desk.shot(name)


def place(desk, text):
    desk.key("ctrl+l", "ctrl+a")
    desk.type(text)
    desk.key("Return", pause=0.8)


def grid(desk):
    desk.open(desk.home / "Documents", title="Documents")
    desk.key("ctrl+t", pause=0.3)
    place(desk, "~/Images/Vacances")
    time.sleep(1.5)
    desk.key("Home", "Right", pause=0.3)
    shoot(desk, "grille")


def listing(desk):
    desk.config(view="list")
    desk.open(desk.home / "Documents", title="Documents")
    desk.click(400, 190, button=3)
    shoot(desk, "liste")


def conflict(desk):
    source = desk.write("Téléchargements/Budget 2026.csv", "poste,montant\nserveur,140\nlicences,95\nsupport,60\n")
    desk.open("--select", source, title="Téléchargements")
    desk.key("ctrl+c", pause=0.3)
    place(desk, "~/Documents")
    desk.key("ctrl+v", pause=1)
    shoot(desk, "conflit")


def batch(desk):
    desk.open(desk.home / "Images/Vacances", title="Vacances")
    time.sleep(1)
    desk.key("ctrl+a", "F2", pause=0.4)
    desk.type("Vacances {nn}", pause=0.5)
    shoot(desk, "lot")


def search(desk):
    desk.config(view="list")
    desk.open(title="Dossier personnel")
    desk.type("fact", pause=1)
    shoot(desk, "recherche")


def document(desk):
    desk.open("--select", desk.home / "Documents/Contrat.pdf", title="Documents")
    desk.key("space", pause=1)
    shoot(desk, "pdf")


def picker(desk):
    desk.start("service", [conftest.PROGRAM, "--portal-service"])
    # Octet par octet : gdbus altère les chaînes d'octets (b'…').
    folder = ", ".join(f"byte {byte}" for byte in f"{desk.home}/Images/Vacances\0".encode())
    filters = "<[('Images', [(uint32 1, 'image/*')]), ('Tous les fichiers', [(uint32 0, '*')])]>"
    options = f"{{'current_name': <'Lagon.webp'>, 'current_folder': <[{folder}]>, 'filters': {filters}}}"
    name, path = "org.freedesktop.impl.portal.desktop.hdg_files", "/org/freedesktop/portal/desktop"
    method = "org.freedesktop.impl.portal.FileChooser.SaveFile"
    time.sleep(1)
    desk.start("demande", ["gdbus", "call", "--session", "-d", name, "-o", path, "-m", method,
                           f"{path}/request/a/b", "org.mozilla.firefox", "", "Enregistrer l’image", options])  # fmt: skip
    until(desk.titles, what="sélecteur")
    size = f"resize set {desk.size[0]} {desk.size[1]}, move position 0 0"
    desk.sway(f'[app_id="{conftest.APP}.Portal"] floating enable, {size}')
    time.sleep(2)
    shoot(desk, "selecteur")


if __name__ == "__main__":
    conftest.build_mouse()
    for work in (grid, listing, conflict, batch, search, document):
        session(work)
    session(picker, (1100, 760))
    for image in IMAGES.glob("*.png"):
        subprocess.check_call(["magick", image, "-strip", "-colors", "256", f"PNG8:{image}"])
    shutil.copy(IMAGES / "grille.png", ROOT / "site/grille.png")
