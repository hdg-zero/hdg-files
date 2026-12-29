# Architecture de hdg-files

La [documentation interactive](https://hdg-zero.github.io/hdg-files/) présente les mêmes mécanismes à manipuler. Ce document en donne le détail et les raisons.

- [Choix techniques](#choix-techniques)
- [Composants](#composants)
- [Interface et pont](#interface-et-pont)
- [Afficher un dossier](#afficher-un-dossier)
- [Glisser-déposer et barre latérale](#glisser-déposer-et-barre-latérale)
- [Copier et déplacer](#copier-et-déplacer)
- [Annuler et rétablir](#annuler-et-rétablir)
- [Corbeille](#corbeille)
- [Recherche](#recherche)
- [Vignettes et fichiers non fiables](#vignettes-et-fichiers-non-fiables)
- [Intégration au bureau](#intégration-au-bureau)
- [Sélecteur de fichiers](#sélecteur-de-fichiers)
- [Tests et mesures](#tests-et-mesures)
- [Chaîne de publication](#chaîne-de-publication)

## Choix techniques

| Choix | Raison | Écarté |
| :--- | :--- | :--- |
| **Rust 2024** | Sûreté mémoire et parallélisme sans course de données, là où une erreur coûte des fichiers. Le moteur interdit tout code `unsafe`. | C (Nautilus) |
| **Qt Quick avec Quickshell** | Socle et style communs aux outils hdg et au bureau hdg-hyprland : sur un système qui l'a déjà, l'interface n'ajoute presque rien. Wayland natif, méthodes de saisie, glisser-déposer entre applications, rendu logiciel fluide. | GTK 4 et libadwaita, utilisés jusqu'à la version 0.3 : plus de 100 Mo de dépendances propres à cette seule application |
| **Interface dans un autre processus** | Le programme Rust garde l'état et les opérations. Une panne de l'interface n'interrompt aucune copie. | Lier Qt à Rust, ou écrire la logique en QML |
| **Module natif d'environ 60 lignes de C++** | Quickshell ne sait ni rattacher une fenêtre à celle d'une autre application, ni dire si Ctrl est tenue pendant un glissement. API publique de Qt uniquement. | Un sélecteur non rattaché |
| **Pictogrammes de police** | Une seule police, déjà présente sur le bureau, remplace un thème d'icônes complet. Les icônes des applications viennent toujours du thème installé. | `adwaita-icon-theme` |
| **GIO et GVfs** | Montages, SMB, SFTP, MTP et associations de fichiers partagés avec le reste du bureau. GVfs est optionnel : sans lui, « Réseau » disparaît et le reste fonctionne. | Clients réseau maison |
| **Corbeille sans GVfs** | Connaître le fichier `.trashinfo` exact rend l'annulation sûre. | `g_file_trash`, qui ne dit pas où l'élément est allé |
| **`bsdtar` et `bsdcat`** | Lit et écrit tous les formats courants, présent sur tout Arch (dépendance de pacman), dans un processus séparé. | Une bibliothèque par format |
| **`hayro`** pour les PDF | Dessine en Rust, sans code `unsafe` dans le moteur de rendu, et se compile avec le programme : aucun paquet de plus. Rapide : 10 à 25 ms par page. | Poppler, une bibliothèque C++ exposée à des fichiers non fiables ; Qt PDF, livré par Arch avec tout Qt WebEngine |
| **TOML** | Préférences lisibles, à versionner avec les dotfiles. | GSettings |

## Composants

```mermaid
flowchart TB
    qml["ui/<br>Qt Quick, dans Quickshell"]
    subgraph ui["hdg-files (thread principal)"]
        bridge["bridge.rs, protocol.rs<br>processus de l'interface, demandes admises"]
        app["app.rs<br>état partagé, préférences, piles d'annulation"]
        window["window.rs<br>onglets, barre de chemin, barre latérale"]
        page["page/<br>modèle, sélection, lignes visibles, chargement"]
        jobs["jobs.rs<br>file des opérations, conflits, messages"]
        thumbs["thumbs.rs<br>file des vignettes visibles"]
        dbus["dbus.rs<br>FileManager1"]
        portal["portal/<br>sélecteur, dans son propre processus"]
    end
    subgraph core["hdg-files-core (threads de travail)"]
        listing["listing.rs"]
        search["search.rs"]
        ops["ops/"]
        trash["trash.rs"]
        archive["archive.rs"]
        thumbnail["thumbnail.rs"]
        pdf["pdf.rs<br>lecteur dans un processus à part"]
        chooser["chooser/, portals_conf.rs<br>demandes du portail, activation"]
        probe["probe.rs<br>métadonnées, attente bornée"]
        fsutil["fsutil.rs<br>reflink, renommage atomique"]
    end
    qml <--> bridge <--> app
    dbus --> app --> window --> page
    window --> jobs
    portal --> page & chooser
    page --> listing & search & thumbs
    thumbs --> thumbnail --> pdf
    jobs --> ops & archive
    ops --> trash & fsutil
    trash --> fsutil & probe
    page --> probe
```

**Une règle** : le thread de l'interface ne touche jamais au disque pour lire un dossier, chercher ou copier. Le moteur ne connaît pas l'interface ; il signale sa progression et pose ses questions par le trait `Observer`, ce qui permet de le tester sans écran.

Un simple `stat` compte aussi : sur un partage injoignable ou un automontage systemd hors de portée, il peut bloquer des dizaines de secondes. Quand l'interface a besoin d'une métadonnée, par exemple pour savoir si le dossier survolé peut recevoir un dépôt, elle passe par `probe.rs` : la lecture se fait dans un thread, l'attente est bornée à 50 ms et au plus un thread par chemin reste bloqué.

## Interface et pont

```mermaid
sequenceDiagram
    participant R as hdg-files (Rust)
    participant Q as Quickshell (QML)
    R->>Q: lancement à la première fenêtre
    Q->>R: hello
    R-->>Q: préférences, lieux, fenêtres, page affichée
    Q->>R: range (lignes visibles)
    R-->>Q: ces lignes seulement
    Q->>R: press, open, action…
    R-->>Q: ce qui a changé
    Note over R,Q: dernière fenêtre fermée : les deux s'arrêtent
```

- Les deux processus échangent des lignes JSON par une socket Unix, dans un dossier temporaire que seul l'utilisateur peut lire.
- **L'interface affiche, le programme décide.** `protocol.rs` énumère les demandes admises ; un champ inconnu ou mal typé fait refuser la demande entière. Aucune ne contient de commande, et un élément affiché est désigné par son rang. Seuls un chemin saisi et les adresses d'un dépôt arrivent en toutes lettres.
- La vue ne connaît qu'un nombre d'éléments. Elle recycle quelques dizaines d'emplacements et demande les lignes visibles, avec une marge : 100 000 fichiers ne traversent jamais le pont.
- Tout texte venu de l'extérieur (nom de fichier, titre d'une demande) est affiché en `Text.PlainText`.
- Aucun effet ne dépend d'un shader : l'interface est la même avec `QT_QUICK_BACKEND=software`.
- Si l'interface s'arrête par accident, elle est relancée et reçoit de nouveau tout l'état. Une interface qui s'arrête en moins de 3 secondes n'est pas relancée.
- Le presse-papiers est tenu par Rust, avec le protocole Wayland `data-control` : il propose les formats de Nautilus, Thunar et Dolphin, et reste lisible quand l'interface est relancée.
- Le mode clair ou sombre du bureau est lu dans le portail XDG, seulement avec le thème « Système ».

## Afficher un dossier

```mermaid
sequenceDiagram
    participant U as Interface
    participant T as Thread de lecture
    participant D as Disque
    U->>T: read_dir(dossier)
    T->>D: getdents, statx
    T-->>U: 200 premiers éléments
    Note over U: affichage immédiat
    loop toutes les 120 ms, ou 4 000 éléments
        T-->>U: lot suivant
        U->>U: insertion, tri étalé au-delà de 20 000
    end
    T-->>U: terminé
    U->>U: retour en haut, ou à l'élément attendu
```

- Le type d'un fichier vient de son nom. Seuls les fichiers sans extension sont ouverts, dans la limite de 4 000 par dossier.
- Le tri compare des clés calculées une fois : sans casse ni accents, et `Facture 2` avant `Facture 10`.
- `inotify` signale les changements, regroupés sur 120 ms. Au-delà de 400 changements, le dossier est relu.
- Changer de dossier annule la lecture en cours.

## Glisser-déposer et barre latérale

Toutes les cibles (vue, barre de chemin, barre latérale) partagent `drops.rs`. Une cible est surlignée si, et seulement si, elle accepterait le dépôt.

| Situation | Réponse |
| :--- | :--- |
| Dossier de n'importe quel volume | Déplacer. Ctrl copie. Entre deux volumes, l'original n'est supprimé qu'après une [copie complète](#copier-et-déplacer). |
| Origine qui n'autorise que la copie, par exemple un navigateur | Copier |
| Volume sans réponse | Refus, puis nouvelle demande toutes les 50 ms : la cible s'active sans que la souris bouge. |
| Dossier disparu, dossier où se trouvent déjà les fichiers, élément déposé dans lui-même ou déjà à la corbeille | Refus |

- Le choix est gardé tant que la souris reste sur la même cible avec les mêmes touches : la liste des fichiers glissés n'est pas relue à chaque mouvement.
- Les actions que l'origine propose sont lues à l'entrée dans la fenêtre : pendant le survol, sous Wayland, on ne voit plus que l'action retenue pour la cible précédente.
- Ctrl est lu par le module natif : pendant un glissement, QML ne donne pas l'état des touches.
- Un fichier venu d'une application Flatpak passe par le portail `FileTransfer`, dans les deux sens.

La barre latérale est recalculée à chaque montage, signet modifié ou opération terminée. Elle compare alors les lignes voulues aux lignes affichées et ne remplace que la partie qui diffère : une ligne survolée ou visée par un dépôt garde son état. Les dossiers des signets sont vérifiés en une seule tâche, sans interroger les partages, ce qui lancerait leur montage.

## Copier et déplacer

```mermaid
flowchart TD
    start([Un élément à placer]) --> exists{Nom déjà pris ?}
    exists -- non --> mode
    exists -- oui --> ask[Question à l'utilisateur<br>ou réponse « pour tous »]
    ask -- ignorer --> skipped([Suivant])
    ask -- nouveau nom --> exists
    ask -- fusionner deux dossiers --> merge[Même règle pour chaque enfant]
    ask -- remplacer --> mode
    mode{Copie ou déplacement ?}
    mode -- "déplacement, même volume" --> rename["renameat2(RENAME_NOREPLACE)"]
    mode -- "copie, ou autre volume" --> temp[Écriture sous un nom temporaire caché]
    temp --> data["reflink, sinon copy_file_range,<br>sinon lecture et écriture"]
    data --> meta[Attributs étendus, dates, permissions]
    meta --> old[L'ancien fichier part à la corbeille]
    old --> final["Nom définitif : RENAME_NOREPLACE"]
    final --> across{Déplacement ?}
    across -- non --> journal
    across -- oui --> sync[Synchronisation sur le disque] --> remove[Suppression de l'original] --> journal
    rename --> journal([Étape inscrite au journal])
```

| Garantie, pour un volume local | Mécanisme |
| :--- | :--- |
| Pas de fichier tronqué | Nom temporaire, puis renommage. Une copie interrompue efface son fichier temporaire. |
| Pas d'écrasement silencieux | `RENAME_NOREPLACE` : si un fichier apparaît entre la question et l'écriture, l'opération échoue au lieu de l'écraser. |
| Pas de perte entre deux volumes | L'original n'est supprimé qu'après une copie complète et `fsync` du fichier et de son dossier, ou `syncfs` pour une arborescence. |
| Pas de disque rempli pour rien | L'espace nécessaire est comparé à l'espace libre avant de commencer. |
| Fichiers creux conservés | Les trous sont repérés avec `SEEK_DATA` et `SEEK_HOLE`. |

Un échec sur un fichier n'arrête pas les autres ; la liste des échecs est montrée à la fin. Un disque plein arrête tout.

**Limites.** Sur un partage distant (SMB, SFTP, MTP), l'écriture passe par GVfs, sans nom temporaire ; une copie interrompue est effacée. Une coupure de courant pendant une copie peut laisser un fichier temporaire caché, `.hdg-files-*`.

## Annuler et rétablir

Chaque opération rend un **journal**, la liste de ce qui a réellement changé, même si elle a été arrêtée en route. Inverser un journal produit un journal : annuler et rétablir sont donc la même fonction.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Annulable: opération
    Annulable --> Rétablissable: Ctrl+Z
    Rétablissable --> Annulable: Ctrl+Maj+Z
    Rétablissable --> [*]: nouvelle opération
```

| Étape inscrite | Son inverse |
| :--- | :--- |
| `Create` : élément créé ou copié | Mis à la corbeille. Il peut avoir été modifié depuis, il n'est donc jamais supprimé. |
| `Trash` : élément mis à la corbeille | Restauré à sa place |
| `Move` : déplacé ou renommé | Déplacé en sens inverse |
| `RemoveDir`, `MakeDir` : dossier vidé par une fusion | Recréé, ou retiré s'il est vide |
| `Chmod` : permissions | Anciennes permissions |

Si la place d'origine est occupée, l'inversion échoue pour cet élément et le signale. Les 100 dernières opérations sont conservées, le temps de la session.

## Corbeille

Implémentation de la [spécification FreeDesktop 1.0](https://specifications.freedesktop.org/trash-spec/latest/), partagée avec les autres applications.

- Dossier personnel : `~/.local/share/Trash`. Autres volumes : `.Trash/$UID` si l'administrateur l'a préparé, sinon `.Trash-$UID`.
- Un élément n'est jamais copié d'un volume à l'autre pour être jeté. Si le volume n'a pas de corbeille possible, une suppression définitive est proposée, avec confirmation.
- Le vidage ne retire que les éléments affichés au moment de la confirmation.

## Recherche

Parcours parallèle avec la bibliothèque `ignore` (celle de `ripgrep`), sans suivre les liens symboliques ni appliquer `.gitignore`.

- Nom : tous les mots, dans n'importe quel ordre, sans casse ni accents.
- Contenu : fichiers texte jusqu'à 32 Mio ; un fichier binaire est écarté dès ses premiers octets.
- Arrêt à 10 000 résultats. Une nouvelle frappe annule la recherche précédente.

## Vignettes et fichiers non fiables

Un fichier téléchargé est traité avant même d'être ouvert : son nom, son type et son image sont lus à l'affichage. C'est la principale surface d'attaque.

```mermaid
flowchart LR
    file[Fichier visible] --> type{Type}
    type -- "PNG, JPEG, WebP, GIF…" --> rust["Décodeur Rust<br>512 Mio au plus"]
    type -- "PDF" --> pdf["Lecteur de PDF en Rust<br>processus à part, 2 Gio,<br>aucun fichier à ouvrir, 20 s au plus"]
    type -- "vidéo…" --> sandbox["bubblewrap<br>sans réseau, sans dossier personnel,<br>20 s au plus"]
    sandbox --> png[PNG relu par le décodeur Rust]
    rust --> cache[("~/.cache/thumbnails<br>partagé avec le bureau")]
    png --> cache
    pdf --> cache
```

Les vignettes affichées occupent au plus 64 Mio, hors éléments visibles : les plus anciennes sont relues du cache au besoin.

Sans `bubblewrap`, les programmes externes ne sont pas lancés du tout. Par défaut, aucune vignette n'est créée pour un emplacement distant. Une archive s'extrait quand on l'ouvre, sauf une image de disque ou un paquet, qui ont d'autres usages. Les archives sont extraites par `bsdtar` dans un nouveau dossier : il retire la racine des chemins absolus, refuse `..` et n'écrit pas à travers un lien symbolique. Un flux compressé seul (`journal.gz`) n'est pas une archive pour `bsdtar` : `bsdcat`, du même paquet, le décompresse. Un fichier exécutable s'ouvre avec son application ; il n'est jamais lancé.

### Lecteur de PDF

`pdf.rs` relance le programme avec `--pdf-worker` et le chemin du document. Ce processus lit le fichier entier, puis s'interdit d'en ouvrir ou d'en écrire un autre (`RLIMIT_NOFILE` et `RLIMIT_FSIZE` à zéro) ; sa mémoire est limitée à 2 Gio. Il répond par des pixels bruts sur sa sortie standard.

```mermaid
sequenceDiagram
    participant Q as Interface
    participant R as hdg-files
    participant W as Lecteur de PDF
    R->>W: lancement, avec le chemin
    W-->>R: dimensions des pages, ou refus
    R-->>Q: proportions des pages
    loop pages à l'écran et voisines
        Q->>R: page, largeur en pixels
        R->>W: page, largeur
        W-->>R: pixels
        R-->>Q: adresse d'un PNG du dossier privé
    end
    Note over R,W: aperçu fermé : lecteur arrêté, images effacées
```

- Une page qui échoue ou dépasse 20 secondes arrête le lecteur ; la suivante en a un neuf.
- La dernière page demandée est dessinée d'abord, et 16 images au plus sont gardées.
- Un document de plus de 512 Mio est refusé ; seules les 20 000 premières pages sont montrées.

## Intégration au bureau

| Élément | Rôle |
| :--- | :--- |
| `io.github.hdg_zero.Files` | Nom D-Bus de l'application : une seule instance, activable à la demande |
| `org.freedesktop.FileManager1` | « Afficher dans le dossier » des navigateurs et autres applications |
| `~/.config/gtk-3.0/bookmarks` | Signets partagés avec Nautilus et les sélecteurs de fichiers GTK |
| `~/.config/user-dirs.dirs` | Dossiers Documents, Images… de la barre latérale |
| `~/.config/hdg-files/config.toml` | Préférences. Un fichier illisible est gardé en `config.toml.bak` |
| `~/.local/share/hdg-files/starred` | Favoris |
| `org.freedesktop.impl.portal.desktop.hdg_files` | Nom D-Bus du [sélecteur de fichiers](#sélecteur-de-fichiers) |
| `~/.local/state/hdg-files/portal.toml` | Taille, affichage et derniers dossiers du sélecteur |

Le paquet n'installe pas de service `org.freedesktop.FileManager1` dans `/usr/share`, car Nautilus en fournit un et D-Bus choisirait au hasard. `hdg-files --set-default` écrit ce service dans le dossier personnel, qui est prioritaire.

## Sélecteur de fichiers

hdg-files implémente la partie `FileChooser` du portail XDG. Les applications ne parlent jamais à hdg-files : `xdg-desktop-portal` reçoit leur demande, choisit le programme qui affiche la fenêtre et contrôle la réponse.

```mermaid
sequenceDiagram
    participant A as Application
    participant X as xdg-desktop-portal
    participant S as hdg-files --portal-service
    A->>X: OpenFile, SaveFile ou SaveFiles
    X->>S: même demande, avec app_id et handle
    Note over S: lancé par D-Bus si besoin
    S->>S: une fenêtre par demande
    alt l'application abandonne
        X->>S: Request.Close(handle)
        S-->>X: 2
    else l'utilisateur répond
        S-->>X: 0 et les adresses file://, ou 1
    end
    X-->>A: Response, par le portail de documents pour un Flatpak
    Note over S: arrêt après 5 minutes sans demande
```

| Choix | Raison |
| :--- | :--- |
| Processus séparé, lancé par D-Bus | Une panne du sélecteur ne ferme pas le gestionnaire de fichiers. Aucune mémoire occupée sans demande. |
| Même `Page`, même barre latérale et même barre de chemin | Dans le sélecteur, les actions qui suppriment, déplacent ou renomment n'existent pas, au lieu d'être masquées. |
| Aucune question au portail pendant le démarrage du service | `xdg-desktop-portal` attend ce service pour démarrer : l'interroger à ce moment bloquerait les deux jusqu'au délai de D-Bus. |
| Interface lancée à la demande, arrêtée avec la dernière fenêtre | Le service sans demande n'occupe qu'une dizaine de Mio. |
| Fenêtre rattachée par `xdg-foreign` avant son premier affichage | Le compositeur la place d'emblée sur l'application qui demande. Sans identifiant valide, elle s'ouvre seule. |
| `portal.toml` séparé de `config.toml` | Deux processus n'écrivent pas le même fichier. Thème et fichiers cachés viennent de `config.toml`, relu à chaque demande. |
| Activation par `--set-portal`, jamais implicite | Un fichier `portals.conf` personnel remplace celui du système : la ligne `default` y est recopiée, pour garder la capture d'écran. |

**Une demande n'est pas de confiance.** Elle peut venir d'un Flatpak.

- Une option absente, inconnue ou mal typée est ignorée ; elle ne fait pas échouer la demande.
- `current_name` et `files` sont des noms : `/`, `.`, `..` et l'octet nul sont refusés. `SaveFiles` remplace un nom refusé par « Sans nom », car le portail attend autant d'adresses que de noms, dans le même ordre.
- Titre, bouton, filtres et choix sont affichés sans balisage, nettoyés et raccourcis. Leur nombre est limité, comme celui des fenêtres ouvertes (20).
- La fenêtre indique l'application d'après son `app_id`, transmis par le portail. Une application hors Flatpak peut ne pas en avoir.
- Seul l'auteur d'une demande peut la fermer par `Close`.

Le sélecteur n'écrit jamais le fichier choisi. Entre sa réponse et l'écriture, un autre programme peut créer ce fichier : la confirmation de remplacement porte sur l'état du disque au moment de valider.

**Où le portail cherche.** `~/.config/xdg-desktop-portal/hyprland-portals.conf` l'emporte sur `portals.conf` et sur les fichiers du système ; un seul fichier est lu. Les `.portal` de `/usr/share` sont lus par toutes les versions, ceux de `~/.local/share` depuis `xdg-desktop-portal` 1.21. La valeur `hdg-files;gtk` est une préférence au démarrage : `gtk` sert si `hdg-files.portal` est absent, pas si hdg-files échoue.

## Tests et mesures

- `tests/ui` : la vraie fenêtre dans une session `sway` sans écran, avec clavier et souris virtuels : opérations annulées et rétablies, glisser-déposer entre deux volumes, extraction, aperçu d'un PDF, onglets, tuile étroite, noms hostiles, 100 000 fichiers, interface tuée puis relancée. Les fichiers du disque font foi, et toute erreur QML fait échouer l'essai. GVfs y est coupé.
- `scripts/test-portal.sh` : le sélecteur piloté au clavier dans une session `sway` sans écran, sur un bus D-Bus privé (ouvrir, enregistrer, annuler, `Close`, demandes simultanées, appelant disparu), puis à travers le vrai `xdg-desktop-portal`.
- `crates/hdg-files-core/tests/ops.rs` : scénarios complets sur de vrais dossiers (conflits, fusion, volumes différents, arrêt en cours de route), chacun annulé puis rétabli, avec comparaison de l'arborescence.
- `crates/hdg-files/tests/pdf.rs` : le lecteur de PDF dans son vrai processus.
- Tests unitaires des noms, du tri, de la corbeille, des vignettes, des préférences, de la recherche et du presse-papiers.
- Le test de déplacement entre volumes utilise `/dev/shm` et s'ignore s'il est absent.

`cargo bench -p hdg-files-core`, sur une machine virtuelle de développement partagée :

| Mesure | Médiane |
| :--- | ---: |
| Premier lot affichable, dossier de 100 000 fichiers | 1 ms |
| Lecture complète des 100 000 fichiers | 522 ms |
| Tri naturel de 100 000 noms | 22 ms |
| Recherche par nom dans 100 000 fichiers | 71 ms |
| Copie d'un fichier de 512 Mio | 151 ms |

Le cache du noyau est chaud et ces valeurs dépendent de la machine : elles servent à repérer une régression, pas à comparer des logiciels.

**Interface, avant et après.** Médiane de 6 ouvertures à chaud, machine virtuelle à 4 cœurs, `sway` sans écran et rendu logiciel (`cairo` pour GTK, `software` pour Qt Quick). La mémoire est la somme des PSS de tous les processus de l'application, 1,5 s après l'affichage.

| Mesure | 0.3.0, GTK 4 | 0.4.0, Qt Quick |
| :--- | ---: | ---: |
| Contenu affiché, 60 fichiers | 0,27 s | 0,20 s |
| Contenu définitif, 100 000 fichiers | 1,56 s | 0,65 s |
| Mémoire, 60 fichiers, aucune autre application Qt ni GTK | 44 Mio | 89 Mio |
| Mémoire ajoutée à côté d'un autre outil Quickshell | non mesurée | 55 Mio |
| Mémoire, 100 000 fichiers | 165 Mio | 172 Mio |
| Sélecteur affiché, service déjà lancé | 0,04 s | 0,20 s |
| Service du sélecteur sans demande | 41 Mio | 9 Mio |
| Processeur au repos | 0 | 0 |

L'interface Qt Quick occupe plus de mémoire tant qu'une fenêtre est ouverte, et le sélecteur démarre son interface à chaque demande : c'est le prix d'un service presque vide le reste du temps.

## Chaîne de publication

```mermaid
flowchart LR
    pr[Pull request] --> ci["CI<br>format, Clippy, tests"]
    pr -. "si le code ou l'interface changent" .-> win["Fenêtre<br>QML, clavier, souris, sélecteur"]
    pr -. "si packaging/ change" .-> pkg
    pr -. "si les dépendances changent" .-> audit[cargo-deny]
    week[Chaque lundi] --> audit
    tag["Tag vX.Y.Z"] --> verify[Versions cohérentes ?] --> pkg["Paquet<br>makepkg sur Arch"] --> release["Release<br>paquet, archive, SHA-256, attestation"]
    site["site/ modifié sur main"] --> pages[GitHub Pages]
```

Pour rester économe : aucun lancement pour la documentation seule, exécution précédente annulée à chaque nouveau commit, cache écrit depuis `main` uniquement, une seule compilation pour le paquet et l'archive, artefacts gardés 7 jours, durée maximale fixée sur chaque tâche. Les actions sont épinglées par empreinte et les droits limités à la lecture, sauf pour publier.
