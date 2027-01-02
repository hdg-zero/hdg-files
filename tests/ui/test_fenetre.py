"""Ce que l'on voit et ce que l'on fait dans la fenêtre. Les fichiers du disque font foi."""

import gzip
import os
import subprocess
import tempfile
import time
from pathlib import Path

from conftest import until


def names(folder):
    return sorted(p.name for p in folder.iterdir() if not p.name.startswith("."))


def trash(desk):
    folder = desk.home / ".local/share/Trash/files"
    return names(folder) if folder.exists() else []


# Position des éléments : fenêtre de 1000 sur 680, grille de cinq colonnes, icônes de 96.
def tile(index):
    return 308 + 151 * (index % 5), 100 + 179 * (index // 5)


def side(index):
    """Ligne de la barre latérale, sans compter les titres."""
    return 100, 24 + 32 * index


def fill(desk):
    for name in ("a.txt", "b.txt", "c.txt"):
        desk.write(f"essai/{name}", name)
    desk.write("essai/Dossier/dedans.txt")
    return desk.home / "essai"


def test_clavier_seul(desk):
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.key("Down", "Return")
    desk.wait_title("Dossier")
    desk.key("BackSpace")
    desk.wait_title("essai")
    # Le dossier quitté est sélectionné : la touche suivante part de lui.
    desk.key("Right", "F2")
    desk.type("renommé")
    desk.key("Return")
    until(lambda: "renommé.txt" in names(folder), what="renommage")
    desk.key("ctrl+z")
    until(lambda: "a.txt" in names(folder), what="annulation")
    desk.key("ctrl+shift+n")
    desk.type("Neuf")
    desk.key("Return")
    until(lambda: (folder / "Neuf").is_dir(), what="nouveau dossier")
    desk.key("ctrl+a", "Delete")
    until(lambda: names(folder) == [], what="corbeille")
    assert trash(desk) == ["Dossier", "Neuf", "a.txt", "b.txt", "c.txt"]
    desk.key("ctrl+z")
    until(lambda: len(names(folder)) == 5, what="retour de la corbeille")
    desk.key("ctrl+shift+z")
    until(lambda: names(folder) == [], what="action rétablie")


def test_copier_couper_coller(desk):
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.key("End", "ctrl+c", "Home", "Return")
    desk.wait_title("Dossier")
    desk.key("ctrl+v")
    until(lambda: "c.txt" in names(folder / "Dossier"), what="copie")
    # Un nom pris demande quoi faire ; Échap ne touche à rien.
    (folder / "c.txt").write_text("nouveau")
    desk.key("ctrl+v", pause=0.8)
    desk.shot("conflit")
    desk.key("Escape", pause=0.5)
    assert (folder / "Dossier/c.txt").read_text() == "c.txt"
    desk.key("alt+Up", "End", "Left", "ctrl+x", "Home", "Return")
    desk.wait_title("Dossier")
    desk.key("ctrl+v")
    until(lambda: "b.txt" in names(folder / "Dossier"), what="déplacement")
    assert "b.txt" not in names(folder)


def test_recherche_a_la_frappe(desk):
    folder = fill(desk)
    desk.write("essai/Dossier/Été à la mer.md")
    desk.open(folder, title="essai")
    # Sans casse ni accents, et sans perdre la première lettre.
    desk.type("ete a", pause=0.8)
    desk.wait_title("Recherche : ete a")
    desk.shot("recherche")
    desk.key("Return", "F2")
    desk.type("trouvé")
    desk.key("Return")
    until(lambda: "trouvé.md" in names(folder / "Dossier"), what="renommage d'un résultat")
    desk.key("Escape")
    desk.wait_title("essai")
    # « / » commence un chemin, et Tab le complète.
    desk.type("/")
    desk.type("tm")
    desk.key("Tab", pause=0.4)
    desk.key("Return")
    desk.wait_title("tmp")


def test_souris(desk):
    folder = fill(desk)
    desk.open(folder, title="essai")
    # Rectangle depuis le fond : les trois fichiers, pas le dossier.
    desk.drag((950, 330), (420, 70))
    desk.shot("rectangle")
    # Glissés sur le dossier, ils y vont tous.
    desk.drag(tile(2), tile(0), drop=False)
    desk.shot("glisser")
    desk.tell("-1")
    until(lambda: names(folder) == ["Dossier"], what="dépôt sur un dossier")
    desk.key("ctrl+z")
    until(lambda: len(names(folder)) == 4, what="annulation du dépôt")
    # L'annulation sélectionne ce qui revient : un clic dans le vide l'oublie.
    time.sleep(0.4)
    desk.click(900, 600)
    # Vers la corbeille de la barre latérale.
    desk.drag(tile(1), (100, 88 + 32))
    until(lambda: trash(desk) == ["a.txt"], what="dépôt dans la corbeille")
    # Menu contextuel : la première lettre y mène.
    desk.click(*tile(1), button=3)
    desk.shot("menu")
    desk.key("m", "Return")
    until(lambda: trash(desk) == ["a.txt", "b.txt"], what="menu contextuel")
    desk.click(*tile(0), count=2)
    desk.wait_title("Dossier")


def test_onglets_et_fenetres(desk):
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.key("ctrl+t", pause=0.4)
    desk.shot("onglets")
    desk.click(*tile(0), count=2)
    desk.wait_title("Dossier")
    desk.key("alt+1")
    desk.wait_title("essai")
    desk.key("ctrl+Tab")
    desk.wait_title("Dossier")
    desk.key("ctrl+w")
    desk.wait_title("essai")
    desk.key("ctrl+shift+t")
    desk.wait_title("Dossier")
    # Sorti de sa bande, un onglet ouvre sa fenêtre.
    desk.drag((520, 62), (600, 500))
    until(lambda: sorted(desk.titles()) == ["Dossier", "essai"], what="onglet détaché")
    desk.key("ctrl+q")
    until(lambda: desk.window.poll() == 0, what="arrêt")
    until(lambda: desk.titles() == [], what="fenêtres fermées")


def test_signets(desk):
    folder = fill(desk)
    desk.write(".config/gtk-3.0/bookmarks", f"{folder.as_uri()}\n{(folder / 'Dossier').as_uri()} Second\n")
    desk.open(folder, title="essai")
    desk.shot("signets")
    marks = desk.home / ".config/gtk-3.0/bookmarks"
    # Sans dossiers XDG : personnel, récents, favoris, corbeille, puis le titre et les signets.
    desk.drag((100, 184), (100, 232))
    until(lambda: marks.read_text().splitlines()[0].endswith("Second"), what="signets réordonnés")
    desk.click(100, 184)
    desk.wait_title("Dossier")


def test_noms_hostiles(desk):
    folder = desk.home / "essai"
    for name in ("<b>gras<b> & <img src='file:x'>.txt", "retour\nligne", "‮inversé", "-rf", "très_long" * 25):
        desk.write(f"essai/{name}")
    raw = os.fsencode(folder) + b"/\xff\xfe.bin"
    with open(raw, "w"):
        pass
    desk.open(folder, title="essai")
    desk.shot("noms")
    desk.key("ctrl+1", "End", "Home", "ctrl+a", "Delete")
    until(lambda: names(folder) == [], what="corbeille")
    desk.key("ctrl+z")
    until(lambda: len(os.listdir(os.fsencode(folder))) == 6, what="annulation")
    assert os.path.exists(raw)


def test_tuile_etroite(desk):
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.resize(360, 420)
    assert desk.nodes()[0]["rect"]["width"] == 360
    desk.shot("etroit")
    # La barre latérale couvre les fichiers, se parcourt au clavier, puis se referme.
    desk.key("F9", pause=0.3)
    desk.shot("etroit-barre")
    desk.key("Down", "Up", "Return")
    desk.wait_title("Dossier personnel")
    desk.key("alt+Left")
    desk.wait_title("essai")
    desk.key("End", "F2", pause=0.3)
    desk.shot("etroit-renommer")
    desk.type("d")
    desk.key("Return")
    until(lambda: "d.txt" in names(folder), what="renommage")


def test_dialogues(desk):
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.key("ctrl+comma", pause=0.4)
    desk.shot("preferences")
    desk.key("Escape", "ctrl+a", "F2", pause=0.4)
    desk.type("essai {n}", pause=0.4)
    desk.shot("lot")
    desk.key("Return")
    until(lambda: "essai 2.txt" in names(folder), what="renommage par lot")
    desk.key("F1", pause=0.4)
    desk.shot("raccourcis")
    desk.key("Escape", "Home", "alt+Return", pause=0.5)
    desk.shot("proprietes")
    desk.key("Escape", "End", "space", pause=0.5)
    desk.shot("apercu")
    desk.key("Left", "space")
    desk.key("shift+Delete", pause=0.4)
    # La suppression définitive ne part pas avec Entrée seule.
    desk.key("Return", pause=0.4)
    assert len(names(folder)) == 4


def test_grand_dossier(desk):
    folder = desk.home / "grand"
    folder.mkdir()
    for index in range(100_000):
        (folder / f"{index}.txt").touch()
    begin = time.monotonic()
    desk.open(folder, title="grand")
    assert time.monotonic() - begin < 10
    # Pendant la lecture, « Fin » mène au dernier élément déjà lu.
    until(lambda: "dossier lu : 100000" in desk.log.read_text(), seconds=30, what="dossier entier")
    desk.key("End", pause=0.4)
    desk.key("F2", pause=0.4)
    desk.type("dernier")
    desk.key("Return")
    until(lambda: (folder / "dernier.txt").exists(), what="dernier élément renommé")
    assert not (folder / "99999.txt").exists()
    desk.key("ctrl+1", "Home", pause=0.5)
    desk.shot("grand")


def test_panne_de_l_interface(desk):
    """L'interface tuée se relance avec tout son état ; le programme continue."""
    folder = fill(desk)
    desk.open(folder, title="essai")
    time.sleep(3.2)
    desk.key("ctrl+t")
    pids = os.popen(f"pgrep -P {desk.window.pid}").read().split()
    assert len(pids) == 1
    os.kill(int(pids[0]), 9)
    until(lambda: desk.titles() == [], what="fenêtre disparue")
    until(lambda: desk.titles() == ["essai"], what="fenêtre revenue")
    time.sleep(0.8)
    desk.shot("relance")
    desk.key("End", "Delete")
    until(lambda: trash(desk) == ["c.txt"], what="corbeille")
    # La panne est dite, une fois ; rien d'autre ne l'est.
    assert "relancée" in "".join(desk.errors())
    desk.expected = "relancée"


def test_compresser_extraire(desk):
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.key("ctrl+a", "Menu", pause=0.3)
    desk.shot("menu-clavier")
    # Une lettre mène à l'entrée suivante qui commence par elle : « Compresser… » est la cinquième.
    desk.key("c", "c", "c", "c", "c")
    desk.key("Return", pause=0.5)
    desk.shot("compresser")
    desk.key("Return")
    archive = until(lambda: [p for p in folder.iterdir() if p.suffix == ".zip"], what="archive")[0]
    until(lambda: not list(folder.glob(".*")), what="fin de la compression")
    desk.key("ctrl+a", "Delete", "ctrl+z", pause=0.6)
    assert archive.exists()


def test_double_clic_extrait(desk):
    folder = desk.home / "essai"
    folder.mkdir()
    (folder / "journal.txt.gz").write_bytes(gzip.compress(b"bonjour"))
    desk.write("lot/un.txt")
    desk.write("lot/deux.txt")
    subprocess.check_call(["bsdtar", "-czf", folder / "lot.tar.gz", "-C", desk.home / "lot", "un.txt", "deux.txt"])
    desk.open(folder, title="essai")
    desk.click(*tile(0), count=2)
    until(lambda: "journal.txt" in names(folder), what="fichier sorti du .gz")
    assert (folder / "journal.txt").read_text() == "bonjour"
    time.sleep(0.4)
    desk.key("End", "Menu", pause=0.3)
    desk.shot("menu-archive")
    # « Extraire ici » est la première entrée.
    desk.key("Return")
    until(lambda: "lot" in names(folder) and names(folder / "lot") == ["deux.txt", "un.txt"], what="extraction dans un dossier")
    time.sleep(0.4)
    desk.key("ctrl+z")
    until(lambda: "lot" not in names(folder), what="extraction annulée")


def pdf(pages):
    """PDF sans police : un aplat de couleur par page."""
    objects = [b"<</Type/Catalog/Pages 2 0 R>>"]
    kids = " ".join(f"{3 + 2 * i} 0 R" for i in range(len(pages)))
    objects.append(f"<</Type/Pages/Count {len(pages)}/Kids[{kids}]>>".encode())
    for i, (width, height, color) in enumerate(pages):
        objects.append(f"<</Type/Page/Parent 2 0 R/MediaBox[0 0 {width} {height}]/Contents {4 + 2 * i} 0 R>>".encode())
        content = f"{color} rg 0 0 {width} {height} re f".encode()
        objects.append(b"<</Length %d>>stream\n%s\nendstream" % (len(content), content))
    data, offsets = b"%PDF-1.4\n", []
    for number, body in enumerate(objects, 1):
        offsets.append(len(data))
        data += b"%d 0 obj%s endobj\n" % (number, body)
    table = b"".join(b"%010d 00000 n \n" % offset for offset in offsets)
    end = b"trailer<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, len(data))
    return data + b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1) + table + end


def color(desk):
    """Couleur au milieu de la fenêtre."""
    return tuple(subprocess.check_output(["grim", "-t", "ppm", "-g", "500,400 1x1", "-"], env=desk.env)[-3:])


def test_apercu_pdf(desk):
    folder = desk.home / "essai"
    folder.mkdir()
    (folder / "a.pdf").write_bytes(pdf([(600, 800, "1 0 0"), (800, 600, "0 1 0"), *[(600, 800, "0 0 1")] * 300]))
    (folder / "b.pdf").write_bytes(pdf([(600, 800, "1 1 0")]))
    (folder / "c.pdf").write_text("pas un PDF")
    desk.open(folder, title="essai")
    # Les pages arrivent d'un autre processus.

    def see(wanted, name):
        until(lambda: color(desk) == wanted, what=f"couleur {wanted}")
        desk.shot(name)

    desk.key("Home", "space")
    see((255, 0, 0), "pdf")
    desk.key("End")
    see((0, 0, 255), "pdf-fin")
    desk.key("Home")
    see((255, 0, 0), "pdf-debut")
    for _ in range(2):
        desk.key("Next")
    see((0, 255, 0), "pdf-page")
    desk.resize(700, 680)
    time.sleep(0.5)
    desk.shot("pdf-etroit")
    desk.resize(1000, 680)
    desk.key("Right")
    see((255, 255, 0), "pdf-voisin")
    desk.key("Right", pause=0.6)
    desk.shot("pdf-illisible")
    # Rien ne reste quand l'aperçu se ferme : ni image, ni lecteur.
    desk.key("space", pause=0.5)
    left = lambda: list((desk.folder / "run").glob("hdg-files-*/page-*"))
    until(lambda: not left(), what="images effacées")
    assert "--pdf-worker" not in subprocess.check_output(["ps", "-o", "args", "--ppid", str(desk.window.pid)], text=True)


def test_depot_sur_un_autre_volume(desk):
    """Déposer déplace, même vers un autre volume ; Ctrl copie."""
    folder = fill(desk)
    with tempfile.TemporaryDirectory(dir="/dev/shm") as other:
        assert os.stat(other).st_dev != os.stat(folder).st_dev
        desk.write(".config/gtk-3.0/bookmarks", f"{Path(other).as_uri()} Ailleurs\n")
        desk.open(folder, title="essai")
        # D'abord Ctrl : sway n'annonce plus une touche tenue après le départ d'un clavier virtuel.
        desk.drag(tile(2), (100, 184), drop=False)
        held = subprocess.Popen(["wtype", "-M", "ctrl", "-s", "1500", "-m", "ctrl"], env=desk.env)
        time.sleep(0.6)
        desk.tell("-1")
        until(lambda: names(Path(other)) == ["b.txt"], what="copie avec Ctrl")
        held.wait()
        time.sleep(0.4)
        assert "b.txt" in names(folder)
        desk.click(900, 600)
        desk.drag(tile(1), (100, 184))
        until(lambda: names(Path(other)) == ["a.txt", "b.txt"], what="fichier arrivé")
        until(lambda: "a.txt" not in names(folder), what="original parti")
        time.sleep(0.4)
        desk.key("ctrl+z")
        until(lambda: "a.txt" in names(folder) and names(Path(other)) == ["b.txt"], what="retour")


def test_corbeille_et_recents(desk):
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.key("End", "Delete")
    until(lambda: trash(desk) == ["c.txt"], what="corbeille")
    desk.key("ctrl+l", "ctrl+a")
    desk.type("trash:///")
    desk.key("Return")
    desk.wait_title("Corbeille")
    desk.key("Home", pause=0.3)
    desk.shot("corbeille")
    desk.key("Menu", pause=0.3)
    desk.key("r", "Return")
    until(lambda: "c.txt" in names(folder), what="restauration")
    desk.key("ctrl+l", "ctrl+a")
    desk.type("recent:///")
    desk.key("Return")
    desk.wait_title("Récents")


def test_theme_du_systeme(desk):
    desk.config(theme="system", view="list", single_click=True)
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.shot("systeme")
    # Un seul clic ouvre.
    desk.click(330, 95)
    desk.wait_title("Dossier")
    assert (desk.home / ".config/hdg-files/config.toml").read_text().count("single-click = true") == 1


def test_selection_en_ligne_de_commande(desk):
    folder = fill(desk)
    desk.open("--select", folder / "b.txt", title="essai")
    desk.key("Delete")
    until(lambda: trash(desk) == ["b.txt"], what="corbeille")
    # Un second lancement ouvre une fenêtre dans le même programme, puis --quit ferme tout.
    desk.start("second", [desk.window.args[0], "-w", str(folder / "Dossier")])
    until(lambda: sorted(desk.titles()) == ["Dossier", "essai"], what="seconde fenêtre")
    desk.start("fin", [desk.window.args[0], "--quit"])
    until(lambda: desk.window.poll() == 0, what="arrêt")
    until(lambda: desk.titles() == [], what="fenêtres fermées")


def test_presse_papiers_partage(desk):
    """Les formats que lisent Nautilus, Thunar et Dolphin."""
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.key("End", "ctrl+x", pause=0.3)
    paste = lambda kind: subprocess.check_output(["wl-paste", "-n", "-t", kind], env=desk.env, text=True, timeout=5)
    uri = (folder / "c.txt").as_uri()
    assert paste("x-special/gnome-copied-files") == f"cut\n{uri}"
    assert paste("text/uri-list").split() == [uri]
    assert paste("application/x-kde-cutselection") == "1"
    # Et ce que les autres y mettent.
    source = desk.write("ailleurs/été.txt")
    copy = ["wl-copy", "-t", "text/uri-list", source.as_uri() + "\r\n"]
    subprocess.check_call(copy, env=desk.env)
    time.sleep(0.3)
    desk.key("ctrl+v")
    until(lambda: "été.txt" in names(folder), what="fichier collé")
    assert source.exists()


def test_dossier_absent(desk):
    folder = desk.home / "essai"
    desk.open(folder, title="essai")
    path = desk.shot("absent")
    folder.mkdir()
    desk.write("essai/a.txt")
    desk.key("F5", pause=0.5)
    desk.key("End", "Delete")
    until(lambda: trash(desk) == ["a.txt"], what="dossier relu")
    assert path.exists()


def test_filtres_et_rectangle(desk):
    folder = desk.home / "essai"
    for index in range(300):
        desk.write(f"essai/{index:03}.txt", "une aiguille" if index == 222 else "du foin")
    desk.open(folder, title="essai")
    # Tenu au bord, le rectangle fait défiler et prend ce qui passe.
    desk.drag((610, 208), (320, 677), hold=1.5)
    desk.shot("rectangle-bord")
    desk.key("Delete")
    until(lambda: len(trash(desk)) > 15, what="sélection au-delà de l'écran")
    desk.key("ctrl+z")
    until(lambda: len(names(folder)) == 300, what="annulation")
    # Recherche dans le contenu, depuis les filtres.
    desk.key("ctrl+f")
    desk.type("aiguille", pause=0.5)
    desk.click(815, 22)
    desk.click(622, 60)
    time.sleep(0.8)
    desk.shot("filtres")
    desk.click(300, 180)
    desk.key("Delete")
    until(lambda: trash(desk) == ["222.txt"], what="résultat du contenu")


def test_favoris_et_permissions(desk):
    folder = fill(desk)
    desk.open(folder, title="essai")
    desk.key("End", "Menu", pause=0.3)
    desk.key("a", "Return", pause=0.4)
    starred = desk.home / ".local/share/hdg-files/starred"
    assert starred.read_text().strip() == (folder / "c.txt").as_uri()
    before = (folder / "c.txt").stat().st_mode
    desk.key("alt+Return", pause=0.6)
    # Emplacement, application, puis les droits du propriétaire : lecture seule.
    desk.key("Tab", "Tab", "Tab", "Down", "shift+Tab", "Return", pause=0.3)
    until(lambda: (folder / "c.txt").stat().st_mode != before, what="permissions")
    desk.key("Escape", pause=0.4)
    desk.key("ctrl+z")
    until(lambda: (folder / "c.txt").stat().st_mode == before, what="permissions rétablies")


def test_envoyer_avec_hdg_share(desk):
    folder = fill(desk)
    tools = desk.folder / "outils"
    tools.mkdir()
    desk.env["PATH"] = f"{tools}:{desk.env['PATH']}"
    sent = desk.folder / "envoi"
    desk.open(folder, title="essai")
    # Programme absent : pas d'entrée, la lettre ne mène nulle part.
    desk.key("ctrl+a", "Menu", pause=0.3)
    desk.shot("menu-sans-hdg-share")
    desk.key("e", "Escape", pause=0.3)
    # Installé pendant que la fenêtre est ouverte, il apparaît au menu suivant.
    program = tools / "hdg-share"
    program.write_text(f"#!/bin/sh\nprintf '%s\\n' \"$@\" > '{sent}.part'\nmv '{sent}.part' '{sent}'\nexit 1\n")
    program.chmod(0o755)
    desk.key("Menu", pause=0.3)
    desk.shot("menu-hdg-share")
    assert not sent.exists()
    desk.key("e", "Return")
    until(sent.exists, what="envoi de la sélection")
    paths = [str(folder / name) for name in ("Dossier", "a.txt", "b.txt", "c.txt")]
    assert sent.read_text().splitlines() == ["ui", *paths]
    # Son refus est dit.
    time.sleep(0.4)
    desk.shot("refus-hdg-share")
    sent.unlink()
    # Un seul élément, au clic droit.
    desk.click(900, 600)
    desk.click(*tile(0), button=3)
    desk.key("e", "Return")
    until(sent.exists, what="envoi d'un dossier")
    assert sent.read_text().splitlines() == ["ui", str(folder / "Dossier")]
