<div align="center">

<img src="packaging/arch/io.github.hdg_zero.Files.svg" alt="Logo hdg-files" width="96" />

# hdg-files

**Gestionnaire de fichiers pour Arch Linux et Hyprland**  
*L'ergonomie de GNOME Fichiers, un moteur en Rust, et tout s'annule.*

[![CI](https://img.shields.io/github/actions/workflow/status/hdg-zero/hdg-files/ci.yml?branch=main&style=flat-square&label=CI&labelColor=000000&color=8297a6)](https://github.com/hdg-zero/hdg-files/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/hdg-zero/hdg-files?style=flat-square&label=Version&labelColor=000000&color=8297a6)](https://github.com/hdg-zero/hdg-files/releases)
![Arch Linux](https://img.shields.io/badge/Arch_Linux-x86__64-8297a6?style=flat-square&labelColor=000000&logo=arch-linux&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-2024-8297a6?style=flat-square&labelColor=000000&logo=rust&logoColor=white)
![Qt Quick](https://img.shields.io/badge/Qt_Quick-6-8297a6?style=flat-square&labelColor=000000&logo=qt&logoColor=white)
![Licence](https://img.shields.io/badge/Licence-MIT%20%2F%20Apache--2.0-8297a6?style=flat-square&labelColor=000000)

**[Documentation interactive](https://hdg-zero.github.io/hdg-files/)** · [Installer](#installer) · [Remplacer Nautilus](#remplacer-nautilus) · [Sélecteur de fichiers](#sélecteur-de-fichiers) · [Utiliser](#utiliser) · [Fonctionnement](#fonctionnement) · [Développer](#développer)

<img src="docs/images/grille.png" alt="Vue en grille d'un dossier de photos, avec onglets et barre latérale" width="900" />

</div>

## En bref

| | |
| :--- | :--- |
| **Rien ne se perd** | Copies, déplacements, renommages, extractions, permissions et mises à la corbeille s'annulent et se rétablissent. Un fichier remplacé va à la corbeille. |
| **Jamais de fichier à moitié copié** | Une copie n'apparaît sous son nom définitif qu'une fois complète. Un déplacement entre deux volumes ne supprime l'original qu'après écriture sur le disque. |
| **Gros dossiers sans attente** | Affichage dès le premier lot, tri étalé, vues recyclées. Un dossier de 100 000 fichiers est lu en une demi-seconde. |
| **Recherche immédiate** | Commencez à taper. Par nom sans casse ni accents, par contenu, par type et par date, sur tous les cœurs. |
| **Archives et PDF intégrés** | Un double clic extrait une archive ; la barre d'espace feuillette un PDF. Aucune autre application n'est nécessaire. |
| **Fichiers non fiables isolés** | Images et PDF décodés en Rust, les PDF dans un processus à part ; vidéos traitées dans `bubblewrap`, sans réseau ni accès au dossier personnel. |
| **Fait pour Hyprland** | Thème « Verre noir » de [hdg-hyprland](https://github.com/hdg-zero/hdg-hyprland), tuiles étroites prises en charge, tout au clavier. Même socle [Quickshell](https://quickshell.org) que le bureau, fluide sans carte graphique. |

## Installer

### Paquet Arch (recommandé)

Téléchargez le paquet de la dernière [version](https://github.com/hdg-zero/hdg-files/releases), puis :

```bash
sudo pacman -U hdg-files-*-x86_64.pkg.tar.zst
```

L'origine du fichier se vérifie avec `gh attestation verify <fichier> --repo hdg-zero/hdg-files`.

| Paquet optionnel | Ce qu'il apporte |
| :--- | :--- |
| `bubblewrap` et `ffmpegthumbnailer` | Vignettes des vidéos |
| `gvfs` | Montage des clés USB et des disques, SFTP, WebDAV et FTP. Les fichiers locaux et la corbeille n'en dépendent pas. |
| `gvfs-smb`, `gvfs-mtp`, `gvfs-gphoto2` | Partages Windows, téléphones, appareils photo |
| `xdg-desktop-portal` | [Sélecteur de fichiers](#sélecteur-de-fichiers) des autres applications |
| [`hdg-disk`](https://github.com/hdg-zero/hdg-disk) | « Analyser avec hdg-disk » dans le menu d'un dossier |
| [`hdg-share`](https://github.com/hdg-zero/hdg-share) 0.2.0 ou plus | « Envoyer avec hdg-share » dans le menu des fichiers et des dossiers locaux, vers un téléphone |

### Sans pacman

```bash
tar -xzf hdg-files-*-x86_64-linux.tar.gz
cd hdg-files-*/
./install.sh               # dans ~/.local ; --uninstall pour retirer
```

### Depuis les sources

```bash
sudo pacman -S --needed base-devel cmake git inter-font libarchive qt6-declarative qt6-svg \
    quickshell rust ttf-jetbrains-mono-nerd wayland-protocols
git clone https://github.com/hdg-zero/hdg-files.git
cd hdg-files
cargo build --release --locked
scripts/build-native.sh
scripts/install.sh
```

## Remplacer Nautilus

```bash
hdg-files --set-default
```

Les dossiers s'ouvrent alors avec hdg-files, et « Afficher dans le dossier » des navigateurs aussi. Tout s'écrit dans votre dossier personnel ; Nautilus reste installé et intact.

Dans [hdg-hyprland](https://github.com/hdg-zero/hdg-hyprland), changez la valeur dans `~/.config/hypr/programs.lua` pour que <kbd>Super</kbd>+<kbd>E</kbd> ouvre hdg-files :

```lua
file_manager = "hdg-files -w"
```

<details>
<summary>Revenir à Nautilus</summary>

```bash
xdg-mime default org.gnome.Nautilus.desktop inode/directory
rm ~/.local/share/dbus-1/services/org.freedesktop.FileManager1.service
```

</details>

## Sélecteur de fichiers

hdg-files peut aussi remplacer la fenêtre « Ouvrir » et « Enregistrer sous » des navigateurs, des applications Flatpak et de toutes celles qui passent par le portail XDG.

<img src="docs/images/selecteur.png" alt="Enregistrer une image depuis un navigateur : dossiers, nom et type de fichier" width="720" />

```bash
hdg-files --set-portal
systemctl --user daemon-reload && systemctl --user restart xdg-desktop-portal.service
```

La seconde commande applique le changement ; elle interrompt un partage d'écran en cours. `--set-portal` ne modifie que la ligne du sélecteur dans `~/.config/xdg-desktop-portal/` : la capture d'écran reste à Hyprland, et `xdg-desktop-portal-gtk` reste installé pour les autres services.

| Touches | Effet |
| :--- | :--- |
| <kbd>Entrée</kbd> ou double clic | Ouvrir le dossier, ou valider le fichier |
| <kbd>Ctrl</kbd>+<kbd>Entrée</kbd> | Valider ; pour un dossier, celui qui est affiché ou sélectionné |
| <kbd>Échap</kbd> | Annuler |

Le sélecteur ne crée, ne remplace et ne supprime aucun fichier : il rend une adresse à l'application. Rien ne s'y supprime ni ne s'y renomme.

<details>
<summary>Revenir au sélecteur précédent</summary>

```bash
hdg-files --unset-portal
systemctl --user daemon-reload && systemctl --user restart xdg-desktop-portal.service
```

</details>

<details>
<summary>Une application garde son ancienne fenêtre</summary>

Chaque application choisit de passer ou non par le portail :

- **Flatpak** : toujours.
- **Chromium et dérivés** : si le portail répond, sauf avec la variable `NO_CHROME_XDG_PORTAL_FILE_DIALOG`.
- **Firefox** : par défaut depuis la version 149 ; avant, mettre `widget.use-xdg-desktop-portal.file-picker` à `1` dans `about:config`.
- **GTK 4** hors Flatpak : selon l'application et la version de GTK ; `GDK_DEBUG=portals` le force.

Installé dans `~/.local`, hdg-files n'est vu que par `xdg-desktop-portal` 1.21 ou plus récent. Le journal du portail dit quel sélecteur il retient : `journalctl --user -u xdg-desktop-portal`.

</details>

## Utiliser

| Touches | Effet | Touches | Effet |
| :--- | :--- | :--- | :--- |
| *frappe directe* | Rechercher | <kbd>Espace</kbd> | Aperçu |
| <kbd>Ctrl</kbd>+<kbd>L</kbd>, <kbd>/</kbd> ou <kbd>~</kbd> | Saisir un chemin | <kbd>F2</kbd> | Renommer, par lot si plusieurs éléments ; ou le signet qui a le focus |
| <kbd>Alt</kbd>+<kbd>←</kbd> <kbd>→</kbd> <kbd>↑</kbd> | Précédent, suivant, parent | <kbd>Ctrl</kbd>+<kbd>Z</kbd>, <kbd>Ctrl</kbd>+<kbd>Maj</kbd>+<kbd>Z</kbd> | Annuler, rétablir |
| <kbd>Ctrl</kbd>+<kbd>T</kbd>, <kbd>Ctrl</kbd>+<kbd>Maj</kbd>+<kbd>T</kbd> | Nouvel onglet, rouvrir | <kbd>Suppr</kbd>, <kbd>Maj</kbd>+<kbd>Suppr</kbd> | Corbeille, suppression définitive |
| <kbd>Ctrl</kbd>+<kbd>1</kbd>, <kbd>Ctrl</kbd>+<kbd>2</kbd> | Liste, grille | <kbd>Alt</kbd>+<kbd>Entrée</kbd> | Propriétés |
| <kbd>Ctrl</kbd>+<kbd>H</kbd> | Fichiers cachés | <kbd>F4</kbd> | Terminal dans le dossier |

<kbd>F1</kbd> affiche la liste complète, qui se filtre aussi dans la [documentation interactive](https://hdg-zero.github.io/hdg-files/#raccourcis).

**Glisser-déposer.** Déposer déplace, même vers un autre volume ; <kbd>Ctrl</kbd> copie. Un fichier venu d'une application qui n'autorise que la copie est copié. Dossiers, signets, volumes, barre de chemin et corbeille se surlignent quand ils acceptent le dépôt.

**Archives.** Ouvrir une archive l'extrait à côté d'elle, dans un nouveau dossier si elle contient plusieurs éléments : `zip`, `7z`, `rar`, `tar` et ses variantes, `cab`, `lha`, `xar`. Un fichier compressé seul (`gz`, `xz`, `zst`, `bz2`, `lz4`, `lzma`, `lz`, `Z`) redonne le fichier d'origine. « Extraire vers… » choisit le dossier, « Compresser… » crée un `zip`, `tar.zst`, `tar.xz` ou `7z`.

**Aperçu.** <kbd>Espace</kbd> montre une image, un texte ou un PDF. Dans un PDF, <kbd>↑</kbd> <kbd>↓</kbd>, <kbd>Page</kbd>, <kbd>Origine</kbd> et <kbd>Fin</kbd> font défiler les pages ; <kbd>←</kbd> <kbd>→</kbd> passent au fichier voisin.

**Signets.** <kbd>Ctrl</kbd>+<kbd>D</kbd> ajoute le dossier affiché. Glissez un signet entre deux autres pour changer son rang ; clic droit pour le renommer ou le retirer. Un signet estompé vise un dossier local qui n'existe plus.

<table>
<tr>
<td width="50%"><img src="docs/images/liste.png" alt="Vue en liste et menu contextuel" /><br><sub>Liste et menu contextuel</sub></td>
<td width="50%"><img src="docs/images/conflit.png" alt="Dialogue de conflit : les deux éléments sont comparés" /><br><sub>Conflit : l'ancien fichier ira à la corbeille</sub></td>
</tr>
<tr>
<td><img src="docs/images/lot.png" alt="Renommage par lot avec aperçu des noms" /><br><sub>Renommage par lot, avec aperçu</sub></td>
<td><img src="docs/images/recherche.png" alt="Recherche dans un dossier" /><br><sub>Recherche dans les sous-dossiers</sub></td>
</tr>
<tr>
<td colspan="2"><img src="docs/images/pdf.png" alt="Aperçu d'un PDF par-dessus la fenêtre" /><br><sub>Aperçu d'un PDF, avec la barre d'espace</sub></td>
</tr>
</table>

```text
hdg-files [OPTIONS] [EMPLACEMENT]...

  -w, --new-window   Ouvre toujours une nouvelle fenêtre
  -s, --select       Ouvre le dossier parent et sélectionne l'élément
  -q, --quit         Ferme toutes les fenêtres
      --set-default  Définit hdg-files comme gestionnaire par défaut
      --set-portal   Confie à hdg-files le choix des fichiers des autres applications
      --unset-portal Rend ce choix au sélecteur précédent
```

Un emplacement est un chemin ou une adresse : `smb://serveur/partage`, `sftp://hôte`, `trash:///`, `recent:///`. Les préférences (<kbd>Ctrl</kbd>+<kbd>,</kbd>) sont dans `~/.config/hdg-files/config.toml`. `HDG_FILES_LOG=debug` détaille le journal.

## Fonctionnement

```mermaid
flowchart LR
    Q["Interface Qt Quick<br>processus Quickshell"]
    subgraph GUI["hdg-files · décide de tout"]
        W[Fenêtre et onglets] --> P[Page<br>grille ou liste]
        W --> J[Travaux<br>progression, conflits, annulation]
    end
    Q <-- "socket privée :<br>état affiché, demandes précises" --> W
    subgraph CORE["hdg-files-core · sans interface"]
        L[Lecture par lots]
        S[Recherche parallèle]
        O[Opérations et journal]
        T[Corbeille FreeDesktop]
        V[Vignettes]
        A[Archives]
    end
    P --> L & S & V
    J --> O & A
    O --> T
    O -- reflink, copy_file_range --> K[(Noyau Linux)]
    O -- smb, sftp, mtp --> G[GVfs]
    V -- vidéos --> B[bubblewrap]
    V -- PDF --> D[Lecteur de PDF<br>processus à part]
    A --> C[bsdtar, bsdcat]
```

Le détail, avec les garanties de chaque opération et leurs limites, est dans [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

### Limites actuelles

- Interface en français uniquement.
- Archives et PDF protégés par un mot de passe non pris en charge.
- Aperçu d'un PDF : ni zoom, ni sélection du texte. Une police chinoise, japonaise ou coréenne absente du document est remplacée par une police latine.
- Sélecteur de fichiers : les emplacements distants sans chemin local (GVfs sans FUSE) sont signalés, mais pas transmis à l'application.
- L'annulation est conservée tant que l'application tourne, pas d'une session à l'autre.
- Une suppression définitive et le vidage de la corbeille ne s'annulent pas ; une confirmation est demandée.

## Développer

```bash
scripts/build-native.sh                                  # module QML natif, une fois
cargo run -p hdg-files                                   # lancer
cargo test --workspace                                   # tests
cargo clippy --workspace --all-targets -- -D warnings    # analyse
cargo bench -p hdg-files-core                            # mesures du moteur
scripts/qmllint.sh                                       # analyse du QML
python -m pytest tests/ui                                # fenêtre, sans écran (sway, wtype, grim)
scripts/test-portal.sh                                   # sélecteur de fichiers, sans écran
python tests/ui/captures.py                              # refait les images de la documentation
scripts/demo-home.sh /tmp/demo                           # dossier de démonstration
scripts/package.sh dist                                  # paquet Arch et archive portable
```

| Vérification | Quand elle s'exécute |
| :--- | :--- |
| [CI](.github/workflows/ci.yml) : format, Clippy, tests, scripts, accord du site avec le code | PR et `main`, sauf documentation seule |
| [Fenêtre](.github/workflows/fenetre.yml) : QML, clavier, souris, tuile étroite et sélecteur, dans un compositeur sans écran | Code, interface ou scripts modifiés |
| [Audit](.github/workflows/audit.yml) : vulnérabilités, licences, provenance | Dépendances modifiées, et chaque lundi |
| [Paquet](.github/workflows/package.yml) : construction sur Arch | Empaquetage modifié, et chaque version |
| [Site](.github/workflows/site.yml) : contrôle, puis publication sur GitHub Pages | `site/` modifié |

**Documentation interactive** : pages statiques dans `site/`, sans compilation. Ouvrez `site/index.html` pour la lire, et lancez `scripts/check-site.sh` après l'avoir modifiée. La publication demande une fois *Settings → Pages → Source → GitHub Actions*.

**Publier une version** : mettre à jour `Cargo.toml`, `PKGBUILD` et `CHANGELOG.md` (contrôlés par `scripts/check-version.sh`), puis pousser le tag `vX.Y.Z`. La release contient le paquet, l'archive portable, les empreintes SHA-256 et une attestation de provenance.

## Licence

Au choix : [MIT](LICENSE-MIT) ou [Apache 2.0](LICENSE-APACHE). Historique : [CHANGELOG.md](CHANGELOG.md).
