"use strict";

// Contenu de la documentation interactive. L'affichage est dans app.js.

/** Étapes d'installation. Une commande contient ses retours à la ligne. */
const INSTALLS = [
  {
    name: "Arch Linux",
    steps: [
      ["Téléchargez le paquet de la dernière version, puis installez-le.", "sudo pacman -U hdg-files-*-x86_64.pkg.tar.zst"],
      ["Au besoin, vérifiez d’abord qu’il vient bien de ce dépôt.", "gh attestation verify hdg-files-*-x86_64.pkg.tar.zst --repo hdg-zero/hdg-files"],
      ["Ajoutez les vignettes de vidéos, si vous en voulez.", "sudo pacman -S --needed bubblewrap ffmpegthumbnailer"],
    ],
  },
  {
    name: "Sans pacman",
    steps: [
      ["Extrayez l’archive portable.", "tar -xzf hdg-files-*-x86_64-linux.tar.gz\ncd hdg-files-*/"],
      ["Installez dans ~/.local, sans droits d’administrateur.", "./install.sh"],
      ["Pour tout retirer.", "./install.sh --uninstall"],
    ],
  },
  {
    name: "Depuis les sources",
    steps: [
      ["Installez les dépendances.", "sudo pacman -S --needed base-devel cmake git inter-font libarchive qt6-declarative qt6-svg quickshell rust ttf-jetbrains-mono-nerd wayland-protocols"],
      ["Compilez.", "git clone https://github.com/hdg-zero/hdg-files.git\ncd hdg-files\ncargo build --release --locked\nscripts/build-native.sh"],
      ["Installez dans ~/.local.", "scripts/install.sh"],
    ],
  },
  {
    name: "Remplacer Nautilus",
    steps: [
      ["Confiez les dossiers à hdg-files, ainsi que « Afficher dans le dossier » des navigateurs.", "hdg-files --set-default"],
      ["Avec hdg-hyprland, changez la valeur dans ~/.config/hypr/programs.lua pour que Super+E l’ouvre.", "file_manager = \"hdg-files -w\""],
    ],
  },
  {
    name: "Sélecteur de fichiers",
    steps: [
      ["Confiez à hdg-files les fenêtres « Ouvrir » et « Enregistrer sous » des autres applications.", "hdg-files --set-portal"],
      ["Appliquez, hors partage d’écran.", "systemctl --user daemon-reload && systemctl --user restart xdg-desktop-portal.service"],
      ["Pour revenir au sélecteur précédent, puis appliquez de même.", "hdg-files --unset-portal"],
    ],
  },
  {
    name: "Revenir à Nautilus",
    steps: [
      ["Rendez-lui les dossiers.", "xdg-mime default org.gnome.Nautilus.desktop inode/directory"],
      ["Rendez-lui « Afficher dans le dossier ».", "rm ~/.local/share/dbus-1/services/org.freedesktop.FileManager1.service"],
    ],
  },
];

/** Mêmes clés, valeurs et défauts que crates/hdg-files-core/src/config.rs, vérifiés par scripts/check-site.sh. */
const SETTINGS = [
  { key: "theme", label: "Thème", value: "verre-noir", options: { "verre-noir": "Verre noir", system: "Clair ou sombre, selon le bureau" } },
  { key: "accent", label: "Accent", value: "#9fb6c6", options: {
    "#9fb6c6": "Ardoise", "#7fd2ff": "Isométrie", "#7fdcc6": "Ondes", "#8fb8ff": "Prisme", "#f5c58c": "Éclipse", "#f3c97a": "Aube", "#8297a6": "Noir pur" } },
  { key: "view", label: "Affichage", value: "grid", options: { grid: "Grille", list: "Liste" } },
  { key: "grid-zoom", label: "Taille des icônes, grille", value: 2, min: 0, max: 4 },
  { key: "list-zoom", label: "Taille des icônes, liste", value: 1, min: 0, max: 4 },
  { key: "sort-by", label: "Trier par", value: "name", options: { name: "Nom", modified: "Date", size: "Taille", type: "Type" } },
  { key: "sort-descending", label: "Ordre décroissant", value: false },
  { key: "folders-first", label: "Dossiers en premier", value: true },
  { key: "show-hidden", label: "Fichiers cachés", value: false },
  { key: "single-click", label: "Ouvrir d’un seul clic", value: false },
  { key: "show-sidebar", label: "Barre latérale", value: true },
  { key: "thumbnails", label: "Vignettes", value: "local", options: { local: "Fichiers locaux", always: "Partout", never: "Jamais" } },
  { key: "thumbnail-max-mib", label: "Vignettes jusqu’à (Mio)", value: 50, min: 1, max: 100000 },
  { key: "terminal", label: "Terminal (vide : automatique)", value: "" },
];

const FOLDERS = { docs: "Documents", save: "Sauvegarde", trash: "Corbeille" };

const FILES = [
  { name: "Budget.csv", folder: "docs", note: "12 Kio" },
  { name: "Photo.jpg", folder: "docs", note: "2,1 Mio" },
  { name: "Rapport.odt", folder: "docs", note: "48 Kio, aujourd’hui" },
  { name: "Rapport.odt", folder: "save", note: "41 Kio, la semaine dernière" },
];

/** État du disque : ok = complet, wait = en cours, none = absent. */
const COPIES = [
  {
    name: "Copie",
    steps: [
      { name: "Vérifier", text: "L’espace libre est comparé à la taille totale, et le nom d’arrivée est contrôlé.", cut: "Rien n’a changé.",
        disk: [["Documents/film.mkv", "ok", "Complet"], ["Sauvegarde/film.mkv", "none", "Absent"]] },
      { name: "Écrire", text: "Les données vont dans un fichier caché au nom temporaire. Sur btrfs ou XFS, un reflink rend cette étape instantanée. Sinon, le noyau copie lui-même et les trous des fichiers creux sont conservés.", cut: "Un fichier caché « .hdg-files-….part » peut rester. Rien ne laisse croire que la copie est faite.",
        disk: [["Documents/film.mkv", "ok", "Complet"], ["Sauvegarde/.hdg-files-….part", "wait", "En cours"], ["Sauvegarde/film.mkv", "none", "Absent"]] },
      { name: "Nommer", text: "Le fichier complet prend son nom d’un seul coup, avec RENAME_NOREPLACE : si un autre programme a créé ce nom entre-temps, l’opération échoue au lieu de l’écraser.", cut: "La copie est visible, ou absente. Jamais à moitié.",
        disk: [["Documents/film.mkv", "ok", "Complet"], ["Sauvegarde/film.mkv", "ok", "Complet"]] },
    ],
  },
  {
    name: "Déplacement vers une clé USB",
    steps: [
      { name: "Écrire", text: "Deux volumes différents : un renommage est impossible, il faut copier. Les données vont d’abord dans un fichier temporaire de la clé.", cut: "L’original est intact.",
        disk: [["Documents/film.mkv", "ok", "Complet"], ["Clé/.hdg-files-….part", "wait", "En cours"]] },
      { name: "Synchroniser", text: "hdg-files attend que la clé confirme l’écriture (fsync). Sans cela, les données pourraient n’être encore qu’en mémoire.", cut: "L’original est intact.",
        disk: [["Documents/film.mkv", "ok", "Complet"], ["Clé/.hdg-files-….part", "ok", "Complet, écrit"]] },
      { name: "Nommer", text: "Le fichier prend son nom définitif sur la clé.", cut: "Deux exemplaires complets existent.",
        disk: [["Documents/film.mkv", "ok", "Complet"], ["Clé/film.mkv", "ok", "Complet, écrit"]] },
      { name: "Supprimer", text: "L’original n’est supprimé qu’à ce moment. Si un seul fichier d’un dossier a échoué, l’original du dossier est conservé en entier.", cut: "Le fichier est sur la clé.",
        disk: [["Documents/film.mkv", "none", "Supprimé"], ["Clé/film.mkv", "ok", "Complet, écrit"]] },
    ],
  },
  {
    name: "Remplacement",
    steps: [
      { name: "Écrire", text: "Vous avez répondu « Remplacer ». L’ancien fichier ne bouge pas tant que le nouveau n’est pas complet.", cut: "L’ancien fichier est toujours en place.",
        disk: [["Sauvegarde/Rapport.odt", "ok", "Ancien, complet"], ["Sauvegarde/.hdg-files-….part", "wait", "En cours"]] },
      { name: "Écarter", text: "L’ancien fichier part à la corbeille. Il n’est pas supprimé.", cut: "L’ancien fichier est dans la corbeille, le nouveau sous son nom temporaire.",
        disk: [["Corbeille/Rapport.odt", "ok", "Ancien, complet"], ["Sauvegarde/.hdg-files-….part", "ok", "Nouveau, complet"]] },
      { name: "Nommer", text: "Le nouveau fichier prend la place. Ctrl+Z remet l’ancien.", cut: "Les deux versions existent.",
        disk: [["Corbeille/Rapport.odt", "ok", "Ancien, complet"], ["Sauvegarde/Rapport.odt", "ok", "Nouveau, complet"]] },
    ],
  },
];

const PHOTOS = [
  ["Aube sur la crête.jpg", "2026-07-02"],
  ["Brume.jpg", "2026-07-03"],
  ["Crépuscule.jpg", "2026-07-03"],
  ["Dunes.jpg", "2026-07-05"],
  ["Sauvegarde photos.tar.gz", "2026-07-09"],
];

const ZONES = [
  { label: "hdg-files : interface, thread principal", y: 10, h: 172 },
  { label: "hdg-files-core : moteur, threads de travail", y: 196, h: 156 },
  { label: "Système", y: 366, h: 98 },
];

const NODES = {
  window: { x: 30, y: 42, w: 200, label: "Fenêtre", sub: "onglets, chemin, lieux", src: "crates/hdg-files/src/window.rs", text: "Assemble les onglets, la barre de chemin, la barre latérale et la recherche, puis envoie leur état à l’interface Qt Quick, un processus Quickshell qui affiche et ne décide de rien. S’il s’arrête, il est relancé avec tout l’état." },
  dbus: { x: 490, y: 42, w: 200, label: "D-Bus", sub: "FileManager1", src: "crates/hdg-files/src/dbus.rs", text: "Reçoit « Afficher dans le dossier » des navigateurs et des autres applications, et démarre hdg-files à la demande." },
  portal: { x: 260, y: 42, w: 200, label: "Sélecteur", sub: "portail XDG", src: "crates/hdg-files/src/portal/", text: "Affiche les fenêtres « Ouvrir » et « Enregistrer sous » des autres applications, dans son propre processus. Réutilise la page et la barre latérale, sans aucune action qui supprime ou renomme, et ne rend qu’une adresse." },
  page: { x: 30, y: 114, w: 200, label: "Page", sub: "grille et liste", src: "crates/hdg-files/src/page/", text: "Garde le contenu d’un onglet. Seuls les éléments visibles partent vers l’interface : un dossier de 100 000 fichiers n’en affiche que quelques dizaines." },
  jobs: { x: 260, y: 114, w: 200, label: "Travaux", sub: "progression, annulation", src: "crates/hdg-files/src/jobs.rs", text: "Lance chaque opération dans un thread, affiche sa progression, pose les questions de conflit et garde les 100 derniers journaux pour annuler et rétablir." },
  thumbs: { x: 490, y: 114, w: 200, label: "File des vignettes", sub: "éléments visibles d’abord", src: "crates/hdg-files/src/thumbs.rs", text: "Ne demande que les vignettes des éléments à l’écran, les plus récents d’abord." },
  listing: { x: 30, y: 222, w: 200, label: "Lecture et recherche", sub: "par lots, en parallèle", src: "crates/hdg-files-core/src/listing.rs, search.rs", text: "Envoie les 200 premiers éléments aussitôt lus, puis le reste par lots. La recherche parcourt les sous-dossiers sur plusieurs cœurs." },
  ops: { x: 260, y: 222, w: 200, label: "Opérations", sub: "copie sûre et journal", src: "crates/hdg-files-core/src/ops/", text: "Copie sous un nom temporaire, renomme sans écraser, et rend la liste exacte de ce qui a changé. Cette liste s’inverse." },
  thumbnail: { x: 490, y: 222, w: 200, label: "Vignettes", sub: "décodeurs Rust, PDF", src: "crates/hdg-files-core/src/thumbnail.rs", text: "Décode les images en Rust, avec une limite de mémoire. Les PDF sont dessinés en Rust aussi, dans un processus à part qui ne peut ouvrir aucun autre fichier. Le cache est celui du bureau." },
  trash: { x: 145, y: 286, w: 200, label: "Corbeille", sub: "norme FreeDesktop", src: "crates/hdg-files-core/src/trash.rs", text: "Écrit la corbeille directement, pour savoir exactement quel élément restaurer lors d’une annulation." },
  archive: { x: 375, y: 286, w: 200, label: "Archives", sub: "zip, tar, 7z, iso…", src: "crates/hdg-files-core/src/archive.rs", text: "Ouvrir une archive l’extrait. Pilote bsdtar dans un processus séparé. L’extraction se fait dans un nouveau dossier, jamais par-dessus vos fichiers." },
  kernel: { x: 30, y: 394, w: 200, label: "Noyau Linux", sub: "reflink, renameat2, inotify", src: "crates/hdg-files-core/src/fsutil.rs", text: "Les copies restent dans le noyau quand le système de fichiers le permet, et inotify signale les changements." },
  gvfs: { x: 260, y: 394, w: 200, label: "GVfs", sub: "smb, sftp, mtp", src: "bibliothèque GIO", text: "Donne accès aux partages réseau et aux téléphones, avec les montages communs à tout le bureau." },
  bwrap: { x: 490, y: 394, w: 200, label: "bubblewrap", sub: "vidéos", src: "crates/hdg-files-core/src/thumbnail.rs", text: "Enferme les programmes de vignettes : pas de réseau, pas de dossier personnel, 20 secondes au plus. Sans bubblewrap, ils ne sont pas lancés." },
};

const LINKS = [
  ["window", "page"], ["window", "jobs"], ["dbus", "window"], ["portal", "page"], ["page", "listing"], ["page", "thumbs"], ["jobs", "ops"],
  ["jobs", "archive"], ["thumbs", "thumbnail"], ["ops", "trash"], ["listing", "kernel"], ["trash", "kernel"],
  ["ops", "kernel"], ["ops", "gvfs"], ["thumbnail", "bwrap"],
];

/** [touches ou commande, effet, vrai si c'est une commande à copier] */
const COMMANDS = [
  ["Frappe directe", "Rechercher dans le dossier et ses sous-dossiers"],
  ["Ctrl+F", "Rechercher, avec filtres de type, de date et de contenu"],
  ["Ctrl+L", "Saisir un chemin ou une adresse ; Tab complète"],
  ["/ ou ~", "Saisir un chemin depuis la racine ou le dossier personnel"],
  ["Alt+← / Alt+→", "Précédent, suivant"],
  ["Alt+↑ ou Retour arrière", "Dossier parent"],
  ["Alt+Origine", "Dossier personnel"],
  ["Entrée", "Ouvrir"],
  ["Ctrl+Entrée", "Ouvrir dans un nouvel onglet"],
  ["Espace", "Aperçu d’une image, d’un texte ou d’un PDF ; ← et → passent au fichier voisin"],
  ["F2", "Renommer, par lot si plusieurs éléments ; ou le signet qui a le focus"],
  ["Ctrl+C / Ctrl+X / Ctrl+V", "Copier, couper, coller"],
  ["Ctrl+Z / Ctrl+Maj+Z", "Annuler, rétablir"],
  ["Ctrl+M", "Créer un lien"],
  ["Ctrl+Maj+N", "Nouveau dossier"],
  ["Suppr", "Mettre à la corbeille"],
  ["Maj+Suppr", "Supprimer définitivement, après confirmation"],
  ["Alt+Entrée", "Propriétés et permissions"],
  ["Ctrl+A / Ctrl+Maj+I", "Tout sélectionner, inverser la sélection"],
  ["Ctrl+T / Ctrl+W", "Ouvrir, fermer un onglet"],
  ["Ctrl+Maj+T", "Rouvrir l’onglet fermé"],
  ["Alt+1 … Alt+9", "Aller à un onglet"],
  ["Ctrl+N", "Nouvelle fenêtre"],
  ["Ctrl+1 / Ctrl+2", "Liste, grille"],
  ["Ctrl++ / Ctrl+- / Ctrl+0", "Zoom"],
  ["Ctrl+H", "Fichiers cachés"],
  ["Ctrl+D", "Ajouter le dossier aux signets"],
  ["F4", "Terminal dans le dossier"],
  ["F5", "Actualiser"],
  ["F9", "Barre latérale"],
  ["Ctrl+,", "Préférences"],
  ["F1", "Aide des raccourcis"],
  ["hdg-files --set-default", "Remplacer Nautilus comme gestionnaire par défaut", true],
  ["hdg-files --set-portal", "Choisir les fichiers des autres applications avec hdg-files", true],
  ["hdg-files --unset-portal", "Rendre ce choix au sélecteur précédent", true],
  ["hdg-files -w ~/Images", "Ouvrir un dossier dans une nouvelle fenêtre", true],
  ["hdg-files -s ~/Images/photo.jpg", "Ouvrir le dossier et sélectionner le fichier", true],
  ["hdg-files smb://serveur/partage", "Ouvrir un partage Windows (gvfs-smb)", true],
  ["hdg-files -q", "Fermer toutes les fenêtres", true],
];
