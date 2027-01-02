# Journal des versions

Format : [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/). Versions : [SemVer](https://semver.org/lang/fr/).

## [0.6.0] - 2027-01-02

### Ajouté

- **« Envoyer avec hdg-share »** dans le menu contextuel des fichiers et des dossiers, quand [`hdg-share`](https://github.com/hdg-zero/hdg-share) 0.2.0 ou plus est installé. Toute la sélection est proposée dans sa fenêtre d'envoi, où il reste à choisir le téléphone. L'entrée est absente pour un emplacement distant et dans la corbeille.

## [0.5.0] - 2026-12-29

### Ajouté

- **Aperçu des PDF** : la barre d'espace affiche toutes les pages, l'une sous l'autre, à la largeur de la fenêtre. <kbd>↑</kbd> <kbd>↓</kbd>, <kbd>Page</kbd>, <kbd>Origine</kbd> et <kbd>Fin</kbd> les parcourent, <kbd>←</kbd> <kbd>→</kbd> passent au fichier voisin. Un PDF illisible ou protégé par un mot de passe est signalé.
- **Vignettes des PDF**, sans programme externe. Les pages sont dessinées en Rust par [`hayro`](https://github.com/LaurenzV/hayro), dans un processus à part dont la mémoire est bornée : aucune dépendance système de plus.
- Extraction des `.lz`, `.Z`, `.tar.lzma` et `.tar.Z`.

### Modifié

- **Glisser-déposer déplace toujours**, y compris vers un autre volume ou un partage. <kbd>Ctrl</kbd> copie ; <kbd>Maj</kbd> n'a plus d'effet. L'original n'est supprimé qu'une fois la copie complète et écrite, et <kbd>Ctrl</kbd>+<kbd>Z</kbd> le ramène. Un fichier venu d'une application qui n'autorise que la copie, comme un navigateur, est toujours copié.
- **Ouvrir une archive l'extrait** à côté d'elle, même si une autre application est associée à ce type ; « Ouvrir avec… » permet de la choisir. Les images de disque et les paquets (`.iso`, `.deb`, `.rpm`…) gardent leur application, et « Extraire ici » dans leur menu.

### Corrigé

- Un fichier compressé seul (`journal.gz`, `.xz`, `.zst`, `.bz2`, `.lz4`) s'extrait : l'opération échouait toujours.

## [0.4.0] - 2026-12-29

### Modifié

- **Interface en Qt Quick avec Quickshell**, à la place de GTK 4 et libadwaita : même socle et même style que les autres outils hdg. Les fonctions, raccourcis, commandes, noms D-Bus, classes de fenêtres, préférences, signets et favoris sont inchangés.
- L'interface tourne dans son propre processus. Si elle s'arrête par accident, elle est relancée avec tout son état, et les opérations en cours continuent.
- Dépendances : `gtk4`, `libadwaita` et `adwaita-icon-theme` sont retirés, `gcc-libs` devient `libgcc` et `libstdc++`. `quickshell`, `qt6-base`, `qt6-declarative`, `qt6-svg`, `wayland`, `inter-font` et `ttf-jetbrains-mono-nerd` sont requis.
- **`gvfs` est optionnel.** Sans lui, « Réseau » est masqué et les volumes ne se montent pas depuis hdg-files. Installez-le pour les clés USB, SFTP, WebDAV et FTP.
- Un dossier de 100 000 fichiers s'affiche deux fois plus vite, et le service du sélecteur n'occupe qu'une dizaine de Mio sans demande.
- Pendant la lecture d'un grand dossier, l'élément choisi au clavier reste à l'écran quand d'autres arrivent avant lui.
- Dans la grille, un nom trop long est coupé à la fin, et non plus au milieu.
- Le thème « Système » garde les pictogrammes de hdg-files et suit le mode clair ou sombre du bureau.

### Corrigé

- Les fichiers du dossier précédent ne restent plus affichés quand le nouveau dossier s'ouvre mais tarde à donner son contenu, par exemple parce qu'il contient un montage injoignable.

## [0.3.0] - 2026-12-28

### Ajouté

- **Signets** : les glisser l'un entre l'autre change leur ordre, et « Renommer… » (menu contextuel ou F2) change leur nom affiché sans toucher au dossier. Un nom vide reprend celui du dossier.
- Un signet dont le dossier local a été déplacé, renommé ou supprimé par une autre application est estompé, et redevient normal si le dossier réapparaît.
- La corbeille de la barre latérale se surligne comme les autres cibles d'un dépôt, et refuse les éléments qui s'y trouvent déjà.

### Corrigé

- Un partage réseau injoignable ne fige plus la fenêtre : au survol de son signet pendant un glisser-déposer, après chaque opération (état de la corbeille), au démarrage et à l'ouverture de son dossier. Un volume qui ne répond pas refuse le dépôt.
- Un dossier qui tarde à répondre affiche l'attente, et non plus les fichiers du dossier précédent.
- Pendant un glisser-déposer, un signet lent à répondre devient une cible dès que son volume répond, sans avoir à bouger la souris.
- Le surlignement d'une cible de dépôt n'est plus masqué par celui du survol ou de la sélection.
- Une cible de dépôt est surlignée dès que la souris y entre, et un signet dont le dossier n'existe plus refuse le dépôt au lieu d'échouer après coup.
- La ligne survolée au début d'un glissement ne reste plus colorée pendant qu'une autre est visée.
- Une cible n'est plus refusée, ni un déplacement changé en copie, à cause de l'action retenue pour la cible survolée juste avant.
- La barre latérale ne remplace que les lignes qui changent : un montage ou une opération terminée n'efface plus le surlignement en cours.
- Thème « Verre noir » : la ligne sélectionnée réagit au survol. Un signet estompé garde un fond de survol normal.
- « Réseau » n'accepte plus de dépôt, qui échouait toujours.

## [0.2.0] - 2026-12-26

### Ajouté

- **Sélecteur de fichiers** : hdg-files fournit la fenêtre « Ouvrir » et « Enregistrer sous » des autres applications par le portail XDG (`org.freedesktop.impl.portal.FileChooser`) : un ou plusieurs fichiers, dossiers, filtres par motif et type MIME, choix ajoutés par l'application, confirmation avant remplacement et retour au dernier dossier de chaque application. Il s'active avec `hdg-files --set-portal` et se retire avec `--unset-portal`.
- `scripts/test-portal.sh` : scénarios du sélecteur sur un bus D-Bus privé et sans écran, dont un à travers `xdg-desktop-portal`.

### Corrigé

- Le programme ne s'interrompt plus sur une erreur quand le bus de session s'arrête, à la fin de la session.
- Entrée ouvre la sélection faite avec Ctrl+A dans un dossier que l'on vient d'afficher.
- Redimensionner la fenêtre ne fait plus perdre le clavier à la liste des fichiers.

## [0.1.0] - 2026-12-24

Première version.

### Ajouté

- **Navigation** : onglets, fenêtres multiples, historique, barre de chemin avec saisie et complétion, grille et liste avec zoom, tri naturel, fichiers cachés, barre latérale (dossiers XDG, signets partagés avec GTK, volumes, réseau), Récents, Favoris et Corbeille.
- **Opérations** : copie, déplacement, lien, corbeille et suppression en arrière-plan, avec progression et arrêt. Une copie n'apparaît sous son nom définitif qu'une fois complète, et un fichier remplacé va à la corbeille.
- **Annulation** : annuler et rétablir pour les copies, déplacements, renommages, créations, extractions, permissions et mises à la corbeille.
- **Conflits** : comparaison des deux éléments, remplacement, fusion, ignorer, garder les deux ou nouveau nom, pour un élément ou pour tous.
- **Recherche** : par nom sans casse ni accents, par contenu, par type et par date, sur tous les cœurs.
- **Outils** : renommage par lot avec aperçu, archives, vignettes FreeDesktop isolées dans `bubblewrap`, aperçu avec la barre d'espace, propriétés et permissions, modèles de documents, terminal dans le dossier.
- **Intégration** : service D-Bus `org.freedesktop.FileManager1`, activation par D-Bus, `--set-default`, analyse d'un dossier avec `hdg-disk`.
- **Apparence** : thème « Verre noir » de hdg-hyprland avec ses sept accents, ou thème Adwaita du système ; disposition adaptée aux tuiles étroites.

[0.4.0]: https://github.com/hdg-zero/hdg-files/releases/tag/v0.4.0
[0.3.0]: https://github.com/hdg-zero/hdg-files/releases/tag/v0.3.0
[0.2.0]: https://github.com/hdg-zero/hdg-files/releases/tag/v0.2.0
[0.1.0]: https://github.com/hdg-zero/hdg-files/releases/tag/v0.1.0
