# Architecture de hdg-files

La [documentation interactive](https://hdg-zero.github.io/hdg-files/) présente les mêmes mécanismes à manipuler. Ce document en donne le détail et les raisons.

- [Choix techniques](#choix-techniques)
- [Composants](#composants)
- [Afficher un dossier](#afficher-un-dossier)
- [Copier et déplacer](#copier-et-déplacer)
- [Annuler et rétablir](#annuler-et-rétablir)
- [Corbeille](#corbeille)
- [Recherche](#recherche)
- [Vignettes et fichiers non fiables](#vignettes-et-fichiers-non-fiables)
- [Intégration au bureau](#intégration-au-bureau)
- [Tests et mesures](#tests-et-mesures)
- [Chaîne de publication](#chaîne-de-publication)

## Choix techniques

| Choix | Raison | Écarté |
| :--- | :--- | :--- |
| **Rust 2024** | Sûreté mémoire et parallélisme sans course de données, là où une erreur coûte des fichiers. Le moteur interdit tout code `unsafe`. | C (Nautilus) |
| **GTK 4 et libadwaita** | Ergonomie de GNOME, Wayland natif, listes recyclées, méthodes de saisie, accessibilité, glisser-déposer entre applications. | egui, Iced, Qt |
| **GIO et GVfs** | Montages, SMB, SFTP, MTP et associations de fichiers partagés avec le reste du bureau. | Clients réseau maison |
| **Corbeille sans GVfs** | Connaître le fichier `.trashinfo` exact rend l'annulation sûre. | `g_file_trash`, qui ne dit pas où l'élément est allé |
| **`bsdtar`** | Lit et écrit tous les formats courants, présent sur tout Arch (dépendance de pacman), dans un processus séparé. | Une bibliothèque par format |
| **TOML** | Préférences lisibles, à versionner avec les dotfiles. | GSettings |

## Composants

```mermaid
flowchart TB
    subgraph ui["hdg-files (thread principal GTK)"]
        app["app.rs<br>état partagé, préférences, piles d'annulation"]
        window["window.rs<br>onglets, barre de chemin, barre latérale"]
        page["page/<br>modèle, vues, entrées, chargement"]
        jobs["jobs.rs<br>file des opérations, conflits, messages"]
        thumbs["thumbs.rs<br>file des vignettes visibles"]
        dbus["dbus.rs<br>FileManager1"]
    end
    subgraph core["hdg-files-core (threads de travail)"]
        listing["listing.rs"]
        search["search.rs"]
        ops["ops/"]
        trash["trash.rs"]
        archive["archive.rs"]
        thumbnail["thumbnail.rs"]
        fsutil["fsutil.rs<br>reflink, renommage atomique"]
    end
    dbus --> app --> window --> page
    window --> jobs
    page --> listing & search & thumbs
    thumbs --> thumbnail
    jobs --> ops & archive
    ops --> trash & fsutil
    trash --> fsutil
```

**Une règle** : le thread de l'interface ne touche jamais au disque pour lire un dossier, chercher ou copier. Le moteur ne connaît pas GTK ; il signale sa progression et pose ses questions par le trait `Observer`, ce qui permet de le tester sans écran.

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
    type -- "vidéo, PDF…" --> sandbox["bubblewrap<br>sans réseau, sans dossier personnel,<br>20 s au plus"]
    sandbox --> png[PNG relu par le décodeur Rust]
    rust --> cache[("~/.cache/thumbnails<br>partagé avec le bureau")]
    png --> cache
```

Les vignettes affichées occupent au plus 64 Mio, hors éléments visibles : les plus anciennes sont relues du cache au besoin.

Sans `bubblewrap`, les programmes externes ne sont pas lancés du tout. Par défaut, aucune vignette n'est créée pour un emplacement distant. Les archives sont extraites par `bsdtar` dans un nouveau dossier : il retire la racine des chemins absolus, refuse `..` et n'écrit pas à travers un lien symbolique. Un fichier exécutable s'ouvre avec son application ; il n'est jamais lancé.

## Intégration au bureau

| Élément | Rôle |
| :--- | :--- |
| `io.github.hdg_zero.Files` | Nom D-Bus de l'application : une seule instance, activable à la demande |
| `org.freedesktop.FileManager1` | « Afficher dans le dossier » des navigateurs et autres applications |
| `~/.config/gtk-3.0/bookmarks` | Signets partagés avec Nautilus et les sélecteurs de fichiers GTK |
| `~/.config/user-dirs.dirs` | Dossiers Documents, Images… de la barre latérale |
| `~/.config/hdg-files/config.toml` | Préférences. Un fichier illisible est gardé en `config.toml.bak` |
| `~/.local/share/hdg-files/starred` | Favoris |

Le paquet n'installe pas de service `org.freedesktop.FileManager1` dans `/usr/share`, car Nautilus en fournit un et D-Bus choisirait au hasard. `hdg-files --set-default` écrit ce service dans le dossier personnel, qui est prioritaire.

## Tests et mesures

- `crates/hdg-files-core/tests/ops.rs` : scénarios complets sur de vrais dossiers (conflits, fusion, volumes différents, arrêt en cours de route), chacun annulé puis rétabli, avec comparaison de l'arborescence.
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

## Chaîne de publication

```mermaid
flowchart LR
    pr[Pull request] --> ci["CI<br>format, Clippy, tests"]
    pr -. "si packaging/ change" .-> pkg
    pr -. "si les dépendances changent" .-> audit[cargo-deny]
    week[Chaque lundi] --> audit
    tag["Tag vX.Y.Z"] --> verify[Versions cohérentes ?] --> pkg["Paquet<br>makepkg sur Arch"] --> release["Release<br>paquet, archive, SHA-256, attestation"]
    site["site/ modifié sur main"] --> pages[GitHub Pages]
```

Pour rester économe : aucun lancement pour la documentation seule, exécution précédente annulée à chaque nouveau commit, cache écrit depuis `main` uniquement, une seule compilation pour le paquet et l'archive, artefacts gardés 7 jours, durée maximale fixée sur chaque tâche. Les actions sont épinglées par empreinte et les droits limités à la lecture, sauf pour publier.
