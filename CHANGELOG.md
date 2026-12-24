# Journal des versions

Format : [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/). Versions : [SemVer](https://semver.org/lang/fr/).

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

[0.1.0]: https://github.com/hdg-zero/hdg-files/releases/tag/v0.1.0
