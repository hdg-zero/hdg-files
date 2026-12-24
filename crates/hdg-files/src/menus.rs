//! Menus contextuels. Ils ne montrent que ce qui s'applique à la sélection.

use gtk::gio;
use gtk::prelude::*;
use hdg_files_core::{Entry, archive};

use crate::location::Location;
use crate::page::VIEW_KEYS;
use crate::{app, clipboard, launch};

/// Les raccourcis de la vue ne passent pas par GtkApplication : on les annonce ici.
fn item(label: &str, action: &str) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), Some(action));
    let keys = if action == "win.open" {
        Some("Return")
    } else {
        VIEW_KEYS.iter().find(|(_, a)| *a == action).map(|(keys, _)| *keys)
    };
    item.set_attribute_value("accel", keys.map(|k| k.to_variant()).as_ref());
    item
}

fn section(menu: &gio::Menu, items: &[(&str, &str)]) {
    let part = gio::Menu::new();
    for (label, action) in items {
        part.append_item(&item(label, action));
    }
    if part.n_items() > 0 {
        menu.append_section(None, &part);
    }
}

/// Menu d'une sélection d'éléments.
pub fn selection(entries: &[Entry], location: &Location, searching: bool) -> gio::Menu {
    let menu = gio::Menu::new();
    if *location == Location::Trash {
        section(&menu, &[("Restaurer", "win.restore")]);
        section(&menu, &[("Supprimer définitivement…", "win.delete")]);
        section(&menu, &[("Propriétés", "win.properties")]);
        return menu;
    }
    let one = (entries.len() == 1).then(|| &entries[0]);
    let all_dirs = entries.iter().all(Entry::is_dir);
    let local = entries.iter().all(|e| e.file.is_native());

    let mut open = Vec::new();
    if all_dirs {
        open.push(("Ouvrir", "win.open"));
        open.push(("Ouvrir dans un nouvel onglet", "win.open-tab"));
        open.push(("Ouvrir dans une nouvelle fenêtre", "win.open-window"));
    } else {
        let app = one.and_then(|e| gio::AppInfo::default_for_type(&e.content_type, false));
        let label = app.map_or_else(|| "Ouvrir".into(), |a| format!("Ouvrir avec {}", a.name()));
        let part = gio::Menu::new();
        part.append_item(&item(&label, "win.open"));
        if one.is_some() {
            part.append(Some("Ouvrir avec…"), Some("win.open-with"));
        }
        menu.append_section(None, &part);
    }
    if one.is_some() && all_dirs && local {
        open.push(("Ouvrir dans le terminal", "win.terminal"));
        if launch::has_hdg_disk() {
            open.push(("Analyser avec hdg-disk", "win.hdg-disk"));
        }
    }
    if searching || matches!(location, Location::Recent | Location::Starred) {
        open.push(("Afficher dans son dossier", "win.show-in-folder"));
    }
    section(&menu, &open);

    let mut edit = vec![("Couper", "win.cut"), ("Copier", "win.copy")];
    if one.is_some() && all_dirs && clipboard::has_content() {
        edit.push(("Coller dans le dossier", "win.paste-into"));
    }
    edit.push(("Déplacer vers…", "win.move-to"));
    edit.push(("Copier vers…", "win.copy-to"));
    section(&menu, &edit);

    let mut change = vec![("Renommer…", "win.rename")];
    if local {
        change.push(("Créer un lien", "win.link"));
        change.push(("Compresser…", "win.compress"));
        if entries.iter().all(|e| archive::is_archive(&e.content_type)) {
            change.push(("Extraire ici", "win.extract"));
            change.push(("Extraire vers…", "win.extract-to"));
        }
    }
    section(&menu, &change);

    let starred = entries.iter().all(|e| app::state().is_starred(&e.file.uri()));
    let mut keep = vec![if starred {
        ("Retirer des favoris", "win.unstar")
    } else {
        ("Ajouter aux favoris", "win.star")
    }];
    if one.is_some() && all_dirs {
        keep.push(("Ajouter aux signets", "win.bookmark"));
    }
    keep.push(("Copier le chemin", "win.copy-path"));
    section(&menu, &keep);

    section(&menu, &[("Mettre à la corbeille", "win.trash")]);
    section(&menu, &[("Propriétés", "win.properties")]);
    menu
}

/// Menu du fond de la vue : il porte sur le dossier affiché.
pub fn background(location: &Location) -> gio::Menu {
    let menu = gio::Menu::new();
    match location {
        Location::Trash => {
            section(&menu, &[("Vider la corbeille…", "win.empty-trash")]);
            section(&menu, &[("Tout sélectionner", "win.select-all")]);
        }
        Location::Recent | Location::Starred => {
            section(&menu, &[("Tout sélectionner", "win.select-all")]);
        }
        Location::Folder(file) => {
            let create = gio::Menu::new();
            create.append(Some("Nouveau dossier…"), Some("win.new-folder"));
            create.append(Some("Nouveau document…"), Some("win.new-document"));
            menu.append_section(None, &create);
            let mut edit = Vec::new();
            if clipboard::has_content() {
                edit.push(("Coller", "win.paste"));
                if file.is_native() {
                    edit.push(("Coller comme lien", "win.paste-link"));
                }
            }
            edit.push(("Tout sélectionner", "win.select-all"));
            section(&menu, &edit);
            let mut here = Vec::new();
            if file.is_native() {
                here.push(("Ouvrir dans le terminal", "win.terminal-here"));
                if launch::has_hdg_disk() {
                    here.push(("Analyser avec hdg-disk", "win.hdg-disk-here"));
                }
            }
            here.push(("Ajouter aux signets", "win.bookmark-here"));
            here.push(("Copier le chemin", "win.copy-path-here"));
            section(&menu, &here);
            section(&menu, &[("Propriétés du dossier", "win.properties-here")]);
        }
    }
    menu
}

/// Menu principal, avec les annulations en cours de validité.
pub fn main() -> gio::Menu {
    let state = app::state();
    let menu = gio::Menu::new();
    section(&menu, &[("Nouvelle fenêtre", "app.new-window"), ("Nouvel onglet", "win.new-tab")]);
    let label = |word: &str, stack: &[app::Undoable]| {
        stack.last().map_or_else(|| word.to_owned(), |u| format!("{word} : {}", u.label))
    };
    section(
        &menu,
        &[
            (label("Annuler", &state.undo.borrow()).as_str(), "win.undo"),
            (label("Rétablir", &state.redo.borrow()).as_str(), "win.redo"),
        ],
    );
    section(
        &menu,
        &[
            ("Se connecter à un serveur…", "win.connect-server"),
            ("Fichiers cachés", "app.show-hidden"),
        ],
    );
    section(
        &menu,
        &[
            ("Préférences", "win.preferences"),
            ("Raccourcis clavier", "win.shortcuts"),
            ("À propos de hdg-files", "win.about"),
        ],
    );
    menu
}

/// Menu d'affichage : tri et zoom.
pub fn view() -> gio::Menu {
    let menu = gio::Menu::new();
    let sort = gio::Menu::new();
    for (label, target) in [
        ("Nom", "name"),
        ("Date de modification", "modified"),
        ("Taille", "size"),
        ("Type", "type"),
    ] {
        sort.append(Some(label), Some(&format!("app.sort-by::{target}")));
    }
    menu.append_section(Some("Trier par"), &sort);
    section(
        &menu,
        &[("Ordre inverse", "app.sort-descending"), ("Dossiers en premier", "app.folders-first")],
    );
    section(
        &menu,
        &[
            ("Agrandir", "win.zoom-in"),
            ("Réduire", "win.zoom-out"),
            ("Fichiers cachés", "app.show-hidden"),
        ],
    );
    menu
}
