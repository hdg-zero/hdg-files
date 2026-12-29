"""Vraie fenêtre, dans un compositeur sans écran, avec un clavier et une souris virtuels."""

import json
import os
import re
import shutil
import signal
import subprocess
import time
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
PROGRAM = os.environ.get("HDG_FILES", str(ROOT / "target/debug/hdg-files"))
CAPTURES = Path(os.environ.get("CAPTURES", ROOT / "target/captures"))
TOOLS = ROOT / "target/ui"
MOUSE = TOOLS / "souris"
ERRORS = re.compile(r"ERROR|TypeError|ReferenceError|Unable to assign|[Bb]inding loop|Cannot|is not a type|demande refusée")
SCREEN = (1600, 1000)
APP = "io.github.hdg_zero.Files"


def until(check, seconds=10, what="condition"):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        found = check()
        if found:
            return found
        time.sleep(0.03)
    raise AssertionError(f"délai dépassé : {what}")


def build_mouse():
    source = ROOT / "tests/ui/souris.c"
    if MOUSE.exists() and MOUSE.stat().st_mtime >= source.stat().st_mtime:
        return
    protocol = os.environ.get("WLR_POINTER_XML")
    if not protocol:
        command = ["pkg-config", "--variable=pkgdatadir", "wlr-protocols"]
        folder = subprocess.check_output(command, text=True).strip()
        protocol = f"{folder}/unstable/wlr-virtual-pointer-unstable-v1.xml"
    TOOLS.mkdir(parents=True, exist_ok=True)
    header = TOOLS / "wlr-virtual-pointer-unstable-v1-client-protocol.h"
    code = TOOLS / "wlr-virtual-pointer.c"
    subprocess.check_call(["wayland-scanner", "client-header", protocol, header])
    subprocess.check_call(["wayland-scanner", "private-code", protocol, code])
    flags = subprocess.check_output(["pkg-config", "--cflags", "--libs", "wayland-client"], text=True).split()
    subprocess.check_call(["cc", "-std=gnu11", "-Wall", "-O1", "-o", MOUSE, source, code, f"-I{TOOLS}", *flags])


class Desk:
    """Bureau sans écran : bus privé, sway, dossier personnel neuf, clavier et souris."""

    def __init__(self, folder, size=(1000, 680), scale=1):
        self.folder = folder
        self.size = size
        # Erreur que l'essai provoque lui-même.
        self.expected = None
        self.home = folder / "home"
        run = folder / "run"
        self.home.mkdir()
        run.mkdir(mode=0o700)
        self.log = folder / "fenetre.log"
        self.processes = []
        self.window = None
        self.env = {
            "PATH": os.environ["PATH"],
            "HOME": str(self.home),
            "XDG_RUNTIME_DIR": str(run),
            "LANG": "C.UTF-8",
            "WLR_BACKENDS": "headless",
            "WLR_RENDERER": "pixman",
            "WLR_LIBINPUT_NO_DEVICES": "1",
            "QT_QPA_PLATFORM": "wayland",
            "QT_QUICK_BACKEND": "software",
            "HDG_FILES_LOG": "info",
            "GIO_USE_VFS": os.environ.get("GIO_USE_VFS", "local"),
        }
        bus = subprocess.check_output(["dbus-daemon", "--session", "--fork", "--print-address", "--print-pid"], env=self.env, text=True)
        address, self.bus = bus.split()
        self.env["DBUS_SESSION_BUS_ADDRESS"] = address
        config = folder / "sway.conf"
        config.write_text(
            f"output HEADLESS-1 resolution {SCREEN[0] * scale}x{SCREEN[1] * scale} scale {scale}\n"
            "default_border none\nfocus_follows_mouse no\nxwayland disable\nfocus_on_window_activation focus\n"
            f'for_window [app_id="{APP}"] floating enable, resize set {size[0]} {size[1]}, move position 0 0\n'
        )
        # Le paquet donne à sway une capacité que les conteneurs refusent ; une copie ne l'a pas.
        sway = shutil.copy(shutil.which("sway"), folder / "sway")
        self.start("sway", [str(sway), "-c", str(config)])
        display = lambda: [p for p in run.glob("wayland-*") if not p.name.endswith(".lock")]
        self.env["WAYLAND_DISPLAY"] = until(display, what="compositeur")[0].name
        self.env["SWAYSOCK"] = str(until(lambda: list(run.glob("sway-ipc*")), what="commandes de sway")[0])
        # Clavier et souris restent branchés : leur départ retirerait le focus à la fenêtre.
        self.start("clavier", ["wtype", "-s", "600000"])
        self.mouse = self.start("souris", [MOUSE, *map(str, SCREEN)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        assert self.mouse.stdout.readline() == "prête\n"

    def start(self, name, command, **options):
        with open(self.folder / f"{name}.log", "ab") as log:
            options.setdefault("stdout", log)
            process = subprocess.Popen(command, env=self.env, stderr=log, **options)
        self.processes.append(process)
        return process

    def write(self, path, content="x"):
        target = self.home / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content)
        return target

    def config(self, **values):
        self.write(".config/hdg-files/config.toml", "".join(f"{key.replace('_', '-')} = {json.dumps(value)}\n" for key, value in values.items()))

    def open(self, *arguments, title=None):
        self.window = self.start("fenetre", [PROGRAM, *map(str, arguments)])
        until(lambda: self.titles(), what="fenêtre")
        if title:
            self.wait_title(title)
        time.sleep(0.6)

    def nodes(self):
        tree = json.loads(subprocess.check_output(["swaymsg", "-t", "get_tree"], env=self.env, text=True))
        found, queue = [], [tree]
        while queue:
            node = queue.pop()
            queue += node["nodes"] + node["floating_nodes"]
            if node.get("app_id"):
                found.append(node)
        return found

    def titles(self):
        return [node["name"] for node in self.nodes() if node["app_id"].startswith(APP)]

    def wait_title(self, title):
        until(lambda: title in self.titles(), what=f"titre « {title} » parmi {self.titles()}")
        time.sleep(0.2)

    def sway(self, command):
        subprocess.check_call(["swaymsg", command], env=self.env, stdout=subprocess.DEVNULL)

    def resize(self, width, height):
        self.sway(f'[app_id="{APP}"] resize set {width} {height}, move position 0 0')
        self.size = (width, height)
        time.sleep(0.5)

    def key(self, *keys, pause=0.12):
        """Une touche par argument : « ctrl+shift+n », « Return »…"""
        for combination in keys:
            *held, key = combination.split("+") if combination != "+" else ["+"]
            command = [part for name in held for part in ("-M", name)]
            command += ["-k", key]
            command += [part for name in reversed(held) for part in ("-m", name)]
            subprocess.check_call(["wtype", *command], env=self.env)
            time.sleep(pause)

    def type(self, text, pause=0.15):
        subprocess.check_call(["wtype", "-d", "8", text], env=self.env)
        time.sleep(pause)

    def tell(self, line):
        self.mouse.stdin.write(line + "\n")
        self.mouse.stdin.flush()
        assert self.mouse.stdout.readline() == "fait\n"

    def move(self, x, y):
        self.tell(f"{int(x)} {int(y)}")
        time.sleep(0.05)

    def click(self, x, y, button=1, count=1):
        self.move(x, y)
        for _ in range(count):
            # À la vitesse d'une main : Qt ignore un double clic tenu dans la même milliseconde.
            self.tell(f"+{button}")
            time.sleep(0.03)
            self.tell(f"-{button}")
            time.sleep(0.03)
        time.sleep(0.25)

    def drag(self, start, *points, hold=0.25, drop=True):
        self.move(*start)
        self.tell("+1")
        x, y = start
        for end in points:
            for step in range(1, 13):
                self.move(x + (end[0] - x) * step / 12, y + (end[1] - y) * step / 12)
            x, y = end
            time.sleep(hold)
        if drop:
            self.tell("-1")
            time.sleep(0.3)

    def shot(self, name):
        CAPTURES.mkdir(parents=True, exist_ok=True)
        path = CAPTURES / f"{name}.png"
        subprocess.check_call(["grim", "-g", f"0,0 {self.size[0]}x{self.size[1]}", str(path)], env=self.env)
        return path

    def errors(self):
        text = self.log.read_text(errors="replace") if self.log.exists() else ""
        return [line for line in text.splitlines() if ERRORS.search(line) and not (self.expected and self.expected in line)]

    def close(self):
        for process in reversed(self.processes):
            process.terminate()
        for process in self.processes:
            try:
                process.wait(5)
            except subprocess.TimeoutExpired:
                process.kill()
        os.kill(int(self.bus), signal.SIGTERM)


@pytest.fixture
def desk(tmp_path):
    build_mouse()
    desk = Desk(tmp_path)
    try:
        yield desk
        assert desk.errors() == []
    finally:
        desk.close()
