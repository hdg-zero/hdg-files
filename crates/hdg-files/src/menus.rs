//! Menus. Ils ne montrent que ce qui s'applique à la sélection.
//!
//! L'interface reçoit des libellés et renvoie le rang choisi : ce que fait une entrée reste ici.

use std::rc::Rc;

use gio::prelude::*;
use hdg_files_core::config::SortBy;
use hdg_files_core::{Entry, archive};
use serde_json::json;

use crate::location::Location;
use crate::protocol::MenuPlace;
use crate::window::Window;
use crate::{actions, app, clipboard, launch};

pub type Run = Box<dyn FnOnce(&Rc<Window>)>;

/// Effet d'une entrée.
pub enum Effect {
    Action(&'static str),
    Run(Run),
}

pub struct Item {
    label: String,
    effect: Effect,
    /// Début d'un groupe : un trait la sépare de la précédente.
    first: bool,
    /// Coche, pour un réglage.
    check: Option<bool>,
    /// Titre du groupe.
    heading: Option<&'static str>,
}

type Menu = Vec<Item>;

impl Item {
    pub fn new(label: impl Into<String>, effect: Effect) -> Self {
        Self { label: label.into(), effect, first: false, check: None, heading: None }
    }

    fn checked(label: &str, action: &'static str, on: bool) -> Self {
        Self { check: Some(on), ..Self::new(label, Effect::Action(action)) }
    }
}

/// Menu affiché. Une réponse tardive à un menu précédent est ignorée.
pub struct Open {
    id: u64,
    window: u64,
    items: Vec<Item>,
}

fn group(menu: &mut Menu, items: Vec<Item>) {
    let start = menu.len();
    menu.extend(items);
    if let Some(item) = menu.get_mut(start) {
        item.first = start > 0;
    }
}

fn section(menu: &mut Menu, items: &[(&str, &'static str)]) {
    let items = items.iter().map(|(label, action)| Item::new(*label, Effect::Action(action)));
    group(menu, items.collect());
}

/// Ouvre le menu de `place`. Sur un élément hors de la sélection, il la remplace.
pub fn open(window: &Rc<Window>, place: MenuPlace) {
    let Some(page) = window.page() else { return };
    let manager = window.is_manager();
    let items = match place {
        MenuPlace::Main if manager => main(),
        MenuPlace::View => view(manager),
        // Le sélecteur n'agit pas sur les fichiers : il n'a pas de menu contextuel.
        _ if !manager => return,
        MenuPlace::Item(index) => {
            if !page.is_selected(index) {
                page.select_only(index);
            }
            selection(&page.selected(), &page.location(), page.is_searching())
        }
        MenuPlace::Selection if page.has_selection() => {
            selection(&page.selected(), &page.location(), page.is_searching())
        }
        MenuPlace::Selection => background(&page.location()),
        MenuPlace::Background => {
            page.select_none();
            background(&page.location())
        }
        MenuPlace::Sidebar(id) => app::state().sidebar.menu(id),
        MenuPlace::Main => return,
    };
    if items.is_empty() {
        return;
    }
    let off = actions::disabled(window, &page);
    let id = app::new_id();
    let list: Vec<_> = items
        .iter()
        .map(|item| {
            let action = match item.effect {
                Effect::Action(name) => Some(name),
                Effect::Run(_) => None,
            };
            json!({
                "label": item.label,
                "key": action.filter(|_| manager).and_then(actions::key_of),
                "enabled": action.is_none_or(|name| !off.contains(&name)),
                "first": item.first,
                "check": item.check,
                "heading": item.heading,
            })
        })
        .collect();
    app::state().menu.replace(Some(Open { id, window: window.id, items }));
    app::send(&json!({ "type": "menu", "id": id, "window": window.id, "items": list }));
}

pub fn pick(menu: u64, index: usize) {
    let open = app::state().menu.borrow_mut().take_if(|open| open.id == menu);
    let Some(mut open) = open.filter(|open| index < open.items.len()) else { return };
    let Some(window) = app::state().window(open.window) else { return };
    match open.items.swap_remove(index).effect {
        Effect::Action(name) => actions::run(&window, name),
        Effect::Run(run) => run(&window),
    }
}

/// Menu d'une sélection d'éléments.
fn selection(entries: &[Entry], location: &Location, searching: bool) -> Menu {
    let mut menu = Vec::new();
    if *location == Location::Trash {
        section(&mut menu, &[("Restaurer", "restore")]);
        section(&mut menu, &[("Supprimer définitivement…", "delete")]);
        section(&mut menu, &[("Propriétés", "properties")]);
        return menu;
    }
    let one = (entries.len() == 1).then(|| &entries[0]);
    let all_dirs = entries.iter().all(Entry::is_dir);
    let local = entries.iter().all(|e| e.file.is_native());

    let extracts = entries.iter().all(launch::extracts);

    let mut open = Vec::new();
    if all_dirs {
        open.push(("Ouvrir", "open"));
        open.push(("Ouvrir dans un nouvel onglet", "open-tab"));
        open.push(("Ouvrir dans une nouvelle fenêtre", "open-window"));
    } else {
        let app = one.and_then(|e| gio::AppInfo::default_for_type(&e.content_type, false));
        let label = match app {
            _ if extracts => "Extraire ici".into(),
            Some(app) => format!("Ouvrir avec {}", app.name()),
            None => "Ouvrir".into(),
        };
        let mut part = vec![Item::new(label, Effect::Action("open"))];
        if one.is_some() {
            part.push(Item::new("Ouvrir avec…", Effect::Action("open-with")));
        }
        group(&mut menu, part);
    }
    if one.is_some() && all_dirs && local {
        open.push(("Ouvrir dans le terminal", "terminal"));
        if launch::has_hdg_disk() {
            open.push(("Analyser avec hdg-disk", "hdg-disk"));
        }
    }
    if searching || matches!(location, Location::Recent | Location::Starred) {
        open.push(("Afficher dans son dossier", "show-in-folder"));
    }
    section(&mut menu, &open);

    let mut edit = vec![("Couper", "cut"), ("Copier", "copy")];
    if one.is_some() && all_dirs && clipboard::has_content() {
        edit.push(("Coller dans le dossier", "paste-into"));
    }
    edit.push(("Déplacer vers…", "move-to"));
    edit.push(("Copier vers…", "copy-to"));
    if local && launch::has_hdg_share() {
        edit.push(("Envoyer avec hdg-share", "hdg-share"));
    }
    section(&mut menu, &edit);

    let mut change = vec![("Renommer…", "rename")];
    if local {
        change.push(("Créer un lien", "link"));
        change.push(("Compresser…", "compress"));
        if entries.iter().all(|e| archive::is_archive(&e.content_type)) {
            // Déjà en tête du menu quand ouvrir veut dire extraire.
            if !extracts {
                change.push(("Extraire ici", "extract"));
            }
            change.push(("Extraire vers…", "extract-to"));
        }
    }
    section(&mut menu, &change);

    let starred = entries.iter().all(|e| app::state().is_starred(&e.file.uri()));
    let mut keep = vec![if starred {
        ("Retirer des favoris", "unstar")
    } else {
        ("Ajouter aux favoris", "star")
    }];
    if one.is_some() && all_dirs {
        keep.push(("Ajouter aux signets", "bookmark"));
    }
    keep.push(("Copier le chemin", "copy-path"));
    section(&mut menu, &keep);

    section(&mut menu, &[("Mettre à la corbeille", "trash")]);
    section(&mut menu, &[("Propriétés", "properties")]);
    menu
}

/// Menu du fond de la vue : il porte sur le dossier affiché.
fn background(location: &Location) -> Menu {
    let mut menu = Vec::new();
    match location {
        Location::Trash => {
            section(&mut menu, &[("Vider la corbeille…", "empty-trash")]);
            section(&mut menu, &[("Tout sélectionner", "select-all")]);
        }
        Location::Recent | Location::Starred => {
            section(&mut menu, &[("Tout sélectionner", "select-all")]);
        }
        Location::Folder(file) => {
            section(
                &mut menu,
                &[("Nouveau dossier…", "new-folder"), ("Nouveau document…", "new-document")],
            );
            let mut edit = Vec::new();
            if clipboard::has_content() {
                edit.push(("Coller", "paste"));
                if file.is_native() {
                    edit.push(("Coller comme lien", "paste-link"));
                }
            }
            edit.push(("Tout sélectionner", "select-all"));
            section(&mut menu, &edit);
            let mut here = Vec::new();
            if file.is_native() {
                here.push(("Ouvrir dans le terminal", "terminal-here"));
                if launch::has_hdg_disk() {
                    here.push(("Analyser avec hdg-disk", "hdg-disk-here"));
                }
            }
            here.push(("Ajouter aux signets", "bookmark-here"));
            here.push(("Copier le chemin", "copy-path-here"));
            section(&mut menu, &here);
            section(&mut menu, &[("Propriétés du dossier", "properties-here")]);
        }
    }
    menu
}

/// Menu principal, avec les annulations en cours de validité.
fn main() -> Menu {
    let state = app::state();
    let mut menu = Vec::new();
    section(&mut menu, &[("Nouvelle fenêtre", "new-window"), ("Nouvel onglet", "new-tab")]);
    let label = |word: &str, stack: &[app::Undoable]| {
        stack.last().map_or_else(|| word.to_owned(), |u| format!("{word} : {}", u.label))
    };
    section(
        &mut menu,
        &[
            (label("Annuler", &state.undo.borrow()).as_str(), "undo"),
            (label("Rétablir", &state.redo.borrow()).as_str(), "redo"),
        ],
    );
    let hidden = state.config.borrow().show_hidden;
    let connect = Item::new("Se connecter à un serveur…", Effect::Action("connect-server"));
    group(&mut menu, vec![connect, Item::checked("Fichiers cachés", "show-hidden", hidden)]);
    section(
        &mut menu,
        &[
            ("Préférences", "preferences"),
            ("Raccourcis clavier", "shortcuts"),
            ("À propos de hdg-files", "about"),
        ],
    );
    menu
}

/// Menu d'affichage : tri et zoom. Le sélecteur y range aussi la vue, qui n'a pas de bouton dans
/// une tuile étroite.
fn view(manager: bool) -> Menu {
    let config = app::state().config.borrow().clone();
    let sort = |label, action, by: SortBy| Item::checked(label, action, config.sort_by == by);
    let mut menu = vec![
        sort("Nom", "sort-by-name", SortBy::Name),
        sort("Date de modification", "sort-by-modified", SortBy::Modified),
        sort("Taille", "sort-by-size", SortBy::Size),
        sort("Type", "sort-by-type", SortBy::Type),
    ];
    menu[0].heading = Some("Trier par");
    group(
        &mut menu,
        vec![
            Item::checked("Ordre inverse", "sort-descending", config.sort_descending),
            Item::checked("Dossiers en premier", "folders-first", config.folders_first),
        ],
    );
    let hidden = Item::checked("Fichiers cachés", "show-hidden", config.show_hidden);
    let mut display = vec![
        Item::new("Agrandir", Effect::Action("zoom-in")),
        Item::new("Réduire", Effect::Action("zoom-out")),
        hidden,
    ];
    if !manager {
        display.insert(0, Item::new("Changer de vue", Effect::Action("toggle-view")));
    }
    group(&mut menu, display);
    menu
}
