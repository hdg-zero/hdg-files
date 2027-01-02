//! Actions et raccourcis clavier. [`SHORTCUTS`] est la seule source de l'aide affichée.
//!
//! L'interface ne connaît que des noms : elle les prend dans les tables qu'on lui envoie, et
//! seules les actions de la table de la fenêtre peuvent être lancées.

use std::rc::Rc;

use gio::prelude::*;
use hdg_files_core::config::{SortBy, View};
use hdg_files_core::ops::{self, Mode, native_path};
use hdg_files_core::{Entry, trash};
use serde_json::json;

use crate::clipboard::{self, Content};
use crate::location::Location;
use crate::page::{self, Page};
use crate::portal::Picker;
use crate::window::Window;
use crate::{app, dialogs, jobs, launch, preview, properties};

type Table = [(&'static str, &'static [&'static str])];

/// Raccourcis de la fenêtre, notés comme les attend Qt. Les touches `&`, `É` et `À` sont celles
/// des chiffres 1, 2 et 0 sur un clavier français.
const WINDOW_KEYS: &Table = &[
    ("new-window", &["Ctrl+N"]),
    ("quit", &["Ctrl+Q"]),
    ("show-hidden", &["Ctrl+H"]),
    ("new-tab", &["Ctrl+T"]),
    ("close-tab", &["Ctrl+W"]),
    ("reopen-tab", &["Ctrl+Shift+T"]),
    ("next-tab", &["Ctrl+PgDown", "Ctrl+Tab"]),
    ("previous-tab", &["Ctrl+PgUp", "Ctrl+Shift+Tab", "Ctrl+Shift+Backtab"]),
    ("go-back", &["Alt+Left"]),
    ("go-forward", &["Alt+Right"]),
    ("go-up", &["Alt+Up"]),
    ("open", &["Alt+Down"]),
    ("go-home", &["Alt+Home"]),
    ("edit-location", &["Ctrl+L", "F6"]),
    ("search", &["Ctrl+F", "F3"]),
    ("reload", &["F5", "Ctrl+R"]),
    ("view-list", &["Ctrl+1", "Ctrl+&"]),
    ("view-grid", &["Ctrl+2", "Ctrl+É"]),
    ("zoom-in", &["Ctrl++", "Ctrl+="]),
    ("zoom-out", &["Ctrl+-"]),
    ("zoom-reset", &["Ctrl+0", "Ctrl+À"]),
    ("toggle-sidebar", &["F9"]),
    ("new-folder", &["Ctrl+Shift+N"]),
    ("bookmark-here", &["Ctrl+D"]),
    ("terminal-here", &["F4"]),
    ("preferences", &["Ctrl+,"]),
    ("shortcuts", &["Ctrl+?", "F1"]),
    ("close", &["Ctrl+Shift+W"]),
    ("tab-1", &["Alt+1", "Alt+&"]),
    ("tab-2", &["Alt+2", "Alt+É"]),
    ("tab-3", &["Alt+3", "Alt+\""]),
    ("tab-4", &["Alt+4", "Alt+'"]),
    ("tab-5", &["Alt+5", "Alt+("]),
    ("tab-6", &["Alt+6", "Alt+-"]),
    ("tab-7", &["Alt+7", "Alt+È"]),
    ("tab-8", &["Alt+8", "Alt+_"]),
    ("tab-9", &["Alt+9", "Alt+Ç"]),
];

/// Raccourcis de la vue : ils laissent les champs de texte utiliser les mêmes touches.
const VIEW_KEYS: &Table = &[
    ("copy", &["Ctrl+C"]),
    ("cut", &["Ctrl+X"]),
    ("paste", &["Ctrl+V"]),
    ("link", &["Ctrl+M"]),
    ("select-all", &["Ctrl+A"]),
    ("invert-selection", &["Ctrl+Shift+I"]),
    ("toggle-item", &["Ctrl+Space"]),
    ("undo", &["Ctrl+Z"]),
    ("redo", &["Ctrl+Shift+Z"]),
    ("trash", &["Del"]),
    ("delete", &["Shift+Del"]),
    ("rename", &["F2"]),
    ("preview", &["Space"]),
    ("go-up", &["Backspace"]),
    ("properties", &["Alt+Return"]),
    ("open-tab", &["Ctrl+Return"]),
    ("open", &["Return"]),
];

const PICKER_WINDOW_KEYS: &Table = &[
    ("show-hidden", &["Ctrl+H"]),
    ("accept", &["Ctrl+Return"]),
    ("go-back", &["Alt+Left"]),
    ("go-forward", &["Alt+Right"]),
    ("go-up", &["Alt+Up"]),
    ("open", &["Alt+Down"]),
    ("go-home", &["Alt+Home"]),
    ("edit-location", &["Ctrl+L", "F6"]),
    ("search", &["Ctrl+F", "F3"]),
    ("reload", &["F5", "Ctrl+R"]),
    ("view-list", &["Ctrl+1", "Ctrl+&"]),
    ("view-grid", &["Ctrl+2", "Ctrl+É"]),
    ("zoom-in", &["Ctrl++", "Ctrl+="]),
    ("zoom-out", &["Ctrl+-"]),
    ("toggle-sidebar", &["F9"]),
    ("new-folder", &["Ctrl+Shift+N"]),
];

/// Les mêmes pour la vue du sélecteur, où aucune touche ne modifie de fichier.
const PICKER_VIEW_KEYS: &Table = &[
    ("select-all", &["Ctrl+A"]),
    ("invert-selection", &["Ctrl+Shift+I"]),
    ("toggle-item", &["Ctrl+Space"]),
    ("go-up", &["Backspace"]),
    ("open", &["Return"]),
];

/// Aide affichée, par groupe : `(touches, effet)`.
pub const SHORTCUTS: [(&str, &[(&str, &str)]); 4] = [
    (
        "Navigation",
        &[
            ("Alt+← / Alt+→", "Précédent, suivant"),
            ("Alt+↑ ou Retour arrière", "Dossier parent"),
            ("Alt+Origine", "Dossier personnel"),
            ("Ctrl+L", "Saisir un chemin"),
            ("Ctrl+F ou frappe directe", "Rechercher"),
            ("Ctrl+D", "Ajouter le dossier aux signets"),
            ("F5", "Actualiser"),
        ],
    ),
    (
        "Fichiers",
        &[
            ("Entrée", "Ouvrir"),
            ("Ctrl+Entrée", "Ouvrir dans un nouvel onglet"),
            ("Espace", "Aperçu"),
            ("F2", "Renommer (par lot si plusieurs éléments), ou le signet qui a le focus"),
            ("Ctrl+C / Ctrl+X / Ctrl+V", "Copier, couper, coller"),
            ("Ctrl+M", "Créer un lien"),
            ("Ctrl+Maj+N", "Nouveau dossier"),
            ("Suppr", "Mettre à la corbeille"),
            ("Maj+Suppr", "Supprimer définitivement"),
            ("Ctrl+Z / Ctrl+Maj+Z", "Annuler, rétablir"),
            ("Alt+Entrée", "Propriétés"),
        ],
    ),
    (
        "Onglets et fenêtres",
        &[
            ("Ctrl+T / Ctrl+W", "Ouvrir, fermer un onglet"),
            ("Ctrl+Maj+T", "Rouvrir l'onglet fermé"),
            ("Ctrl+Page préc. / Page suiv.", "Changer d'onglet"),
            ("Alt+1 … Alt+9", "Aller à un onglet"),
            ("Ctrl+N", "Nouvelle fenêtre"),
            ("F4", "Terminal dans le dossier"),
        ],
    ),
    (
        "Affichage",
        &[
            ("Ctrl+1 / Ctrl+2", "Liste, grille"),
            ("Ctrl++ / Ctrl+- / Ctrl+0", "Zoom"),
            ("Ctrl+H", "Fichiers cachés"),
            ("F9", "Barre latérale"),
            ("Ctrl+A", "Tout sélectionner"),
            ("Ctrl+Maj+I", "Inverser la sélection"),
        ],
    ),
];

/// Raccourcis envoyés à l'interface, pour le gestionnaire et pour le sélecteur.
pub fn keys() -> serde_json::Value {
    let table = |keys: &Table| -> serde_json::Value {
        let entry = |(name, keys): &(&str, &[&str])| ((*name).to_owned(), json!(keys));
        keys.iter().map(entry).collect::<serde_json::Map<_, _>>().into()
    };
    json!({
        "window": table(WINDOW_KEYS),
        "view": table(VIEW_KEYS),
        "pickerWindow": table(PICKER_WINDOW_KEYS),
        "pickerView": table(PICKER_VIEW_KEYS),
    })
}

/// Touche affichée à droite d'une entrée de menu.
pub fn key_of(action: &str) -> Option<String> {
    let known = VIEW_KEYS.iter().chain(WINDOW_KEYS).find(|(name, _)| *name == action)?;
    let names = [
        ("Shift", "Maj"),
        ("Return", "Entrée"),
        ("Del", "Suppr"),
        ("Space", "Espace"),
        ("Backspace", "Retour arrière"),
    ];
    let french = |key: &str| {
        names.iter().find(|(name, _)| *name == key).map_or(key.to_owned(), |(_, n)| (*n).into())
    };
    Some(known.1[0].split('+').map(french).collect::<Vec<_>>().join("+"))
}

pub fn sort_name(by: SortBy) -> &'static str {
    match by {
        SortBy::Name => "name",
        SortBy::Modified => "modified",
        SortBy::Size => "size",
        SortBy::Type => "type",
    }
}

const SORTS: [SortBy; 4] = [SortBy::Name, SortBy::Modified, SortBy::Size, SortBy::Type];

/// Choix d'un critère de tri dans le menu.
fn sort_by(name: &str) {
    if let Some(by) = SORTS.into_iter().find(|by| sort_name(*by) == name) {
        app::state().update_config(|c| {
            c.sort_by = by;
            // Le plus récent ou le plus gros d'abord : c'est ce que l'on cherche.
            c.sort_descending = matches!(by, SortBy::Modified | SortBy::Size);
        });
    }
}

/// Clic sur l'en-tête d'une colonne : trie, ou inverse le tri.
pub fn sort_by_column(name: &str) {
    if sort_name(app::state().config.borrow().sort_by) == name {
        app::state().update_config(|c| c.sort_descending = !c.sort_descending);
    } else {
        sort_by(name);
    }
}

type Handler = fn(&Rc<Window>, &Rc<Page>);
type PickerHandler = fn(&Rc<Picker>, &Rc<Window>, &Rc<Page>);

/// Navigation, commune au gestionnaire et au sélecteur.
const SHARED: &[(&str, Handler)] = &[
    ("go-back", |_, p| p.go_back()),
    ("go-forward", |_, p| p.go_forward()),
    ("go-up", |_, p| p.go_up()),
    ("go-home", |w, _| w.go(Location::home())),
    ("edit-location", |w, _| w.focus("path", None)),
    ("search", |w, _| w.toggle_search()),
    ("reload", |_, p| p.reload()),
    ("toggle-sidebar", |w, _| w.toggle_sidebar()),
    // Sans effet quand le sélecteur n'attend qu'un fichier.
    ("select-all", |_, p| p.select_all()),
    ("invert-selection", |_, p| p.invert_selection()),
    ("toggle-item", |_, p| p.toggle_cursor()),
    // Entrée dans le champ de recherche.
    ("browse-results", |w, p| {
        p.select_first();
        w.focus("view", None);
    }),
];

/// Ce que le sélecteur ajoute. Aucune de ces actions ne supprime, ne déplace ni ne renomme.
const PICKER_HANDLERS: &[(&str, PickerHandler)] = &[
    ("accept", |k, w, p| k.accept(w, p)),
    ("cancel", |k, _, _| k.cancel()),
    ("open", |k, w, p| k.activate(w, p)),
    ("new-folder", |k, w, p| k.new_folder(w, p)),
];

/// Actions du gestionnaire de fichiers.
const HANDLERS: &[(&str, Handler)] = &[
    ("open", |w, p| open(w, p, OpenIn::Here)),
    ("open-tab", |w, p| open(w, p, OpenIn::Tab)),
    ("open-window", |w, p| open(w, p, OpenIn::Window)),
    ("open-with", |w, p| {
        if let [one] = &p.selected()[..] {
            dialogs::open_with(w, vec![one.file.clone()], &one.content_type);
        }
    }),
    ("show-in-folder", |w, p| {
        if let Some(file) = p.selected_files().first()
            && let Some(parent) = file.parent()
        {
            p.go_and_select(Location::Folder(parent), vec![file.clone()]);
            w.present();
        }
    }),
    ("terminal", |w, p| {
        if let Some(path) = p.selected_files().first().and_then(native_path) {
            launch::terminal(w, &path);
        }
    }),
    ("terminal-here", |w, p| {
        if let Some(path) = p.location().path() {
            launch::terminal(w, &path);
        }
    }),
    ("hdg-disk", |w, p| {
        if let Some(path) = p.selected_files().first().and_then(native_path) {
            launch::hdg_disk(w, &path);
        }
    }),
    ("hdg-disk-here", |w, p| {
        if let Some(path) = p.location().path() {
            launch::hdg_disk(w, &path);
        }
    }),
    ("hdg-share", |w, p| {
        let paths: Vec<_> = p.selected_files().iter().filter_map(native_path).collect();
        if !paths.is_empty() {
            launch::hdg_share(w, &paths);
        }
    }),
    ("preview", |w, p| preview::toggle(w, p)),
    ("copy", |w, p| to_clipboard(w, p, false)),
    ("cut", |w, p| to_clipboard(w, p, true)),
    ("copy-path", |w, p| {
        let files = p.selected_files();
        copy_text(w, &clipboard::paths_text(&files), files.len());
    }),
    ("copy-path-here", |w, p| {
        copy_text(w, &p.location().text(), 1);
    }),
    ("paste", |w, p| {
        if let Some(dest) = p.location().folder() {
            paste(w, dest.clone(), None);
        }
    }),
    ("paste-link", |w, p| {
        if let Some(dest) = p.location().folder() {
            paste(w, dest.clone(), Some(Mode::Link));
        }
    }),
    ("paste-into", |w, p| {
        if let Some(dest) = p.selected_files().first() {
            paste(w, dest.clone(), None);
        }
    }),
    ("link", |w, p| {
        if let Some(dest) = p.location().folder() {
            jobs::transfer(w, p.selected_files(), dest.clone(), Mode::Link);
        }
    }),
    ("move-to", |w, p| {
        dialogs::choose_folder(w, p.selected_files(), "Déplacer ici", |w, f, d| {
            jobs::transfer(w, f, d, Mode::Move);
        })
    }),
    ("copy-to", |w, p| {
        dialogs::choose_folder(w, p.selected_files(), "Copier ici", |w, f, d| {
            jobs::transfer(w, f, d, Mode::Copy);
        })
    }),
    ("rename", |w, p| dialogs::rename(w, p)),
    ("compress", |w, p| dialogs::compress(w, p)),
    ("extract", |w, p| {
        for file in p.selected_files() {
            if let Some(parent) = file.parent() {
                jobs::extract(w, vec![file], parent);
            }
        }
    }),
    ("extract-to", |w, p| {
        dialogs::choose_folder(w, p.selected_files(), "Extraire ici", jobs::extract)
    }),
    ("trash", |w, p| {
        if p.location() == Location::Trash {
            dialogs::confirm_purge(w, trashed(p));
        } else {
            jobs::trash(w, p.selected_files());
        }
    }),
    ("delete", |w, p| {
        if p.location() == Location::Trash {
            dialogs::confirm_purge(w, trashed(p));
        } else {
            dialogs::confirm_delete(w, p.selected_files(), false);
        }
    }),
    ("restore", |w, p| jobs::restore(w, trashed(p))),
    ("empty-trash", |w, _| empty_trash(w)),
    ("star", |_, p| star(p, true)),
    ("unstar", |_, p| star(p, false)),
    ("bookmark", |_, p| {
        for entry in p.selected().iter().filter(|e| e.is_dir()) {
            app::state().add_bookmark(&entry.file);
        }
    }),
    ("bookmark-here", |w, p| {
        if let Some(folder) = p.location().folder() {
            app::state().add_bookmark(folder);
            w.toast("Dossier ajouté aux signets");
        }
    }),
    ("new-folder", |w, p| dialogs::new_folder(w, p)),
    ("new-document", |w, p| dialogs::new_document(w, p)),
    ("properties", |w, p| {
        let files = p.selected_files();
        if !files.is_empty() {
            properties::show(w, files);
        }
    }),
    ("properties-here", |w, p| {
        if let Some(folder) = p.location().folder() {
            properties::show(w, vec![folder.clone()]);
        }
    }),
    ("undo", |w, _| jobs::undo(w)),
    ("redo", |w, _| jobs::redo(w)),
    ("new-tab", |w, p| {
        w.add_tab(p.location(), true);
    }),
    ("close-tab", |w, _| w.close_current_tab()),
    ("close", |w, _| w.ask_close()),
    ("reopen-tab", |w, _| w.reopen_tab()),
    ("next-tab", |w, _| w.next_tab(1)),
    ("previous-tab", |w, _| w.next_tab(-1)),
    ("connect-server", |w, _| dialogs::connect_server(w)),
    ("preferences", |w, _| dialogs::preferences(w)),
    ("shortcuts", |w, _| dialogs::shortcuts(w)),
    ("about", |w, _| dialogs::about(w)),
    ("quit", |_, _| {
        if let Some(app) = &app::state().app {
            app.quit();
        }
    }),
    ("new-window", |_, p| {
        Window::open(p.location(), &[]);
    }),
];

/// Affichage, commun au gestionnaire et au sélecteur.
const VIEW_HANDLERS: &[(&str, fn())] = &[
    ("view-list", || app::state().update_config(|c| c.view = View::List)),
    ("toggle-view", || {
        app::state().update_config(|c| {
            c.view = if c.view == View::Grid { View::List } else { View::Grid };
        });
    }),
    ("show-hidden", || app::state().update_config(|c| c.show_hidden = !c.show_hidden)),
    ("folders-first", || app::state().update_config(|c| c.folders_first = !c.folders_first)),
    ("sort-descending", || app::state().update_config(|c| c.sort_descending = !c.sort_descending)),
    ("sort-by-name", || sort_by("name")),
    ("sort-by-modified", || sort_by("modified")),
    ("sort-by-size", || sort_by("size")),
    ("sort-by-type", || sort_by("type")),
    ("view-grid", || app::state().update_config(|c| c.view = View::Grid)),
    ("zoom-in", || page::zoom(1)),
    ("zoom-out", || page::zoom(-1)),
    ("zoom-reset", || page::zoom(0)),
];

/// Lance l'action `name` si la fenêtre la connaît et si elle est permise en ce moment.
pub fn run(window: &Rc<Window>, name: &str) {
    fn find<T: Copy>(table: &[(&str, T)], name: &str) -> Option<T> {
        table.iter().find(|(n, _)| *n == name).map(|(_, run)| *run)
    }
    let Some(page) = window.page() else { return };
    if disabled(window, &page).contains(&name) {
        return;
    }
    if let Some(run) = find(VIEW_HANDLERS, name) {
        run();
    } else if let Some(run) = find(SHARED, name) {
        run(window, &page);
    } else if let Some(picker) = window.picker() {
        if let Some(run) = find(PICKER_HANDLERS, name) {
            run(&picker, window, &page);
        }
    } else if let Some(run) = find(HANDLERS, name) {
        run(window, &page);
    } else if let Some(index) = name.strip_prefix("tab-").and_then(|n| n.parse::<usize>().ok()) {
        window.select_nth(index.wrapping_sub(1));
    } else {
        tracing::warn!("action inconnue");
    }
}

/// Ce qui n'a pas de sens pour la sélection et l'emplacement affichés.
pub fn disabled(window: &Window, page: &Page) -> Vec<&'static str> {
    let state = app::state();
    let location = page.location();
    let trash = location == Location::Trash;
    let folder = location.folder().is_some() && !page.is_searching();
    let some = page.has_selection();
    let mut off = Vec::new();
    let mut enable = |names: &[&'static str], on: bool| {
        if !on {
            off.extend_from_slice(names);
        }
    };
    enable(&["go-back"], page.can_go_back());
    enable(&["go-forward"], page.can_go_forward());
    enable(&["go-up"], location.parent().is_some());
    enable(&["new-folder"], folder);
    enable(&["open"], some);
    if let Some(picker) = window.picker() {
        enable(&["accept"], picker.is_ready(page));
        enable(&["new-folder"], picker.creates_folders());
        return off;
    }
    enable(&["undo"], !state.undo.borrow().is_empty());
    enable(&["redo"], !state.redo.borrow().is_empty());
    enable(&["delete", "trash", "properties", "preview"], some);
    enable(
        &["copy", "cut", "copy-path", "rename", "move-to", "copy-to", "star", "unstar", "compress"],
        some && !trash,
    );
    enable(&["link"], some && folder);
    enable(&["restore"], some && trash);
    enable(&["empty-trash"], !trash || page.count() > 0);
    enable(&["paste", "paste-link", "new-document"], folder);
    enable(&["terminal-here"], location.path().is_some());
    off
}

fn copy_text(window: &Rc<Window>, text: &str, count: usize) {
    window.toast(match clipboard::set_text(text) {
        false => NO_CLIPBOARD,
        true if count > 1 => "Chemins copiés",
        true => "Chemin copié",
    });
}

const NO_CLIPBOARD: &str = "Le presse-papiers n'est pas disponible";

/// Au-delà, on demande confirmation : Ctrl+A puis Entrée ne doit pas ouvrir mille onglets.
const MANY: usize = 20;

#[derive(Clone, Copy)]
enum OpenIn {
    Here,
    Tab,
    Window,
}

fn open(window: &Rc<Window>, page: &Rc<Page>, target: OpenIn) {
    let entries = page.selected();
    // Ouvrir un élément supprimé le ferait modifier dans la corbeille.
    if page.location() == Location::Trash && entries.iter().any(|e| !e.is_dir()) {
        window.toast("Restaurez l'élément avant de l'ouvrir");
        return;
    }
    if entries.len() <= MANY {
        open_all(window, entries, target);
        return;
    }
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        if dialogs::confirm_open(&window, entries.len()).await {
            open_all(&window, entries, target);
        }
    });
}

fn open_all(window: &Rc<Window>, entries: Vec<Entry>, target: OpenIn) {
    let mut files = Vec::new();
    let mut folders = Vec::new();
    for entry in entries {
        match &entry.target_uri {
            Some(uri) => folders.push(Location::for_file(gio::File::for_uri(uri))),
            None if entry.is_dir() || entry.kind == hdg_files_core::Kind::Mountable => {
                folders.push(Location::Folder(entry.file.clone()));
            }
            None => files.push(entry),
        }
    }
    let alone = folders.len() == 1 && files.is_empty();
    for location in folders {
        match target {
            OpenIn::Here if alone => window.go(location),
            OpenIn::Here | OpenIn::Tab => {
                window.add_tab(location, false);
            }
            OpenIn::Window => {
                Window::open(location, &[]);
            }
        }
    }
    if !files.is_empty() {
        launch::open(window, &files);
    }
}

/// La liste se lit hors de l'interface : la corbeille d'un volume peut être lente à répondre.
fn empty_trash(window: &Rc<Window>) {
    let window = Rc::downgrade(window);
    glib::spawn_future_local(async move {
        let items = gio::spawn_blocking(trash::list).await;
        if let (Some(window), Ok(items)) = (window.upgrade(), items) {
            dialogs::confirm_purge(&window, items);
        }
    });
}

fn trashed(page: &Page) -> Vec<trash::TrashedItem> {
    page.selected().into_iter().filter_map(|e| e.trash).collect()
}

fn star(page: &Page, on: bool) {
    let uris: Vec<String> = page.selected_files().iter().map(|f| f.uri().into()).collect();
    app::state().set_starred(&uris, on);
}

fn to_clipboard(window: &Rc<Window>, page: &Page, cut: bool) {
    let files = page.selected_files();
    if files.is_empty() {
        return;
    }
    if !clipboard::set_files(&files, cut) {
        window.toast(NO_CLIPBOARD);
        return;
    }
    let word = if cut { "prêt à être déplacé" } else { "copié dans le presse-papiers" };
    let plural = if files.len() > 1 {
        word.replace("prêt", "prêts").replace("déplacé", "déplacés").replace("copié", "copiés")
    } else {
        word.into()
    };
    window.toast(&format!("{} {plural}", jobs::describe(&files)));
}

fn paste(window: &Rc<Window>, dest: gio::File, force: Option<Mode>) {
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        match clipboard::read().await {
            Content::Files { files, cut } => {
                let mode = force.unwrap_or(if cut { Mode::Move } else { Mode::Copy });
                jobs::transfer(&window, files, dest, mode);
                if cut && mode == Mode::Move {
                    // Un second collage chercherait des fichiers qui ont bougé.
                    clipboard::clear();
                }
            }
            Content::Image(data) => save_image(&window, dest, data),
            Content::Nothing => window.toast("Rien à coller"),
        }
    });
}

/// Colle une capture d'écran sous forme de fichier.
fn save_image(window: &Rc<Window>, dest: gio::File, data: Vec<u8>) {
    jobs::create(window, "collage d'une image".into(), move || {
        let name = hdg_files_core::names::free_name("Image collée.png", false, |n| {
            dest.child(n).query_exists(gio::Cancellable::NONE)
        });
        let step = ops::create_file(&dest, &name, None)?;
        dest.child(&name).replace_contents(
            &data,
            None,
            false,
            gio::FileCreateFlags::NONE,
            gio::Cancellable::NONE,
        )?;
        Ok(step)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(picker: bool) -> Vec<&'static str> {
        let mut names: Vec<_> = VIEW_HANDLERS.iter().map(|(n, _)| *n).collect();
        names.extend(SHARED.iter().map(|(n, _)| *n));
        if picker {
            names.extend(PICKER_HANDLERS.iter().map(|(n, _)| *n));
        } else {
            names.extend(HANDLERS.iter().map(|(n, _)| *n));
        }
        names
    }

    #[test]
    fn every_key_has_an_action() {
        for (tables, picker) in
            [([WINDOW_KEYS, VIEW_KEYS], false), ([PICKER_WINDOW_KEYS, PICKER_VIEW_KEYS], true)]
        {
            let known = names(picker);
            for (action, _) in tables.into_iter().flatten() {
                assert!(known.contains(action) || action.starts_with("tab-"), "{action}");
            }
        }
    }

    #[test]
    fn action_names_and_keys_are_unique() {
        for picker in [false, true] {
            let mut names = names(picker);
            let count = names.len();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), count);
        }
        for tables in [[WINDOW_KEYS, VIEW_KEYS], [PICKER_WINDOW_KEYS, PICKER_VIEW_KEYS]] {
            let mut keys: Vec<_> = tables.into_iter().flatten().flat_map(|(_, k)| *k).collect();
            let count = keys.len();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), count);
        }
    }

    #[test]
    fn picker_changes_no_file() {
        let picker = names(true);
        for (name, _) in HANDLERS {
            assert!(!picker.contains(name) || ["open", "new-folder"].contains(name), "{name}");
        }
    }

    #[test]
    fn keys_are_shown_in_french() {
        assert_eq!(key_of("trash").as_deref(), Some("Suppr"));
        assert_eq!(key_of("redo").as_deref(), Some("Ctrl+Maj+Z"));
        assert_eq!(key_of("restore"), None);
    }
}
