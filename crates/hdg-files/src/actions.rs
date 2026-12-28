//! Actions et raccourcis clavier. [`SHORTCUTS`] est la seule source de l'aide affichée.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::config::{Config, SortBy, View};
use hdg_files_core::ops::{self, Mode, native_path};
use hdg_files_core::{Entry, trash};

use crate::clipboard::{self, Content};
use crate::host::Host;
use crate::location::Location;
use crate::page::{self, Page};
use crate::window::Window;
use crate::{app, dialogs, jobs, launch, preview, properties};

/// Raccourcis de la fenêtre : `(touches, action)`. Ceux de la vue sont dans `page/input.rs`.
const ACCELS: [(&str, &[&str]); 28] = [
    ("app.new-window", &["<Control>n"]),
    ("app.quit", &["<Control>q"]),
    ("app.show-hidden", &["<Control>h"]),
    ("win.new-tab", &["<Control>t"]),
    ("win.close-tab", &["<Control>w"]),
    ("win.reopen-tab", &["<Control><Shift>t"]),
    ("win.next-tab", &["<Control>Page_Down", "<Control>Tab"]),
    ("win.previous-tab", &["<Control>Page_Up", "<Control><Shift>Tab"]),
    ("win.go-back", &["<Alt>Left"]),
    ("win.go-forward", &["<Alt>Right"]),
    ("win.go-up", &["<Alt>Up"]),
    ("win.open", &["<Alt>Down"]),
    ("win.go-home", &["<Alt>Home"]),
    ("win.edit-location", &["<Control>l", "F6"]),
    ("win.search", &["<Control>f", "F3"]),
    ("win.reload", &["F5", "<Control>r"]),
    ("win.view-list", &["<Control>1", "<Control>ampersand"]),
    ("win.view-grid", &["<Control>2", "<Control>eacute"]),
    ("win.zoom-in", &["<Control>plus", "<Control>equal", "<Control>KP_Add"]),
    ("win.zoom-out", &["<Control>minus", "<Control>KP_Subtract"]),
    ("win.zoom-reset", &["<Control>0", "<Control>agrave", "<Control>KP_0"]),
    ("win.toggle-sidebar", &["F9"]),
    ("win.new-folder", &["<Control><Shift>n"]),
    ("win.bookmark-here", &["<Control>d"]),
    ("win.terminal-here", &["F4"]),
    ("win.preferences", &["<Control>comma"]),
    ("win.shortcuts", &["<Control>question", "F1"]),
    ("win.close", &["<Control><Shift>w"]),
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

/// Actions communes à toutes les fenêtres.
pub fn setup(app: &adw::Application) {
    let simple = |name: &str, run: fn()| {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(move |_, _| run());
        app.add_action(&action);
    };
    simple("new-window", || {
        let here = app::state().active_window().and_then(|w| w.page()).map(|p| p.location());
        Window::open(here.unwrap_or_else(Location::home), &[]);
    });
    simple("quit", || app::state().app.iter().for_each(|app| app.quit()));
    setup_display(app.upcast_ref());

    for (action, keys) in ACCELS {
        app.set_accels_for_action(action, keys);
    }
    for index in 1..=9 {
        app.set_accels_for_action(&format!("win.tab({})", index - 1), &[&format!("<Alt>{index}")]);
    }
}

/// Tri et fichiers cachés, communs au gestionnaire et au sélecteur.
pub fn setup_display(actions: &gio::ActionMap) {
    toggle(actions, "show-hidden", |c| c.show_hidden, |c, on| c.show_hidden = on);
    toggle(actions, "sort-descending", |c| c.sort_descending, |c, on| c.sort_descending = on);
    toggle(actions, "folders-first", |c| c.folders_first, |c, on| c.folders_first = on);

    let current = sort_name(app::state().config.borrow().sort_by);
    let sort = gio::SimpleAction::new_stateful(
        "sort-by",
        Some(glib::VariantTy::STRING),
        &current.to_variant(),
    );
    sort.connect_activate(|action, value| {
        let Some(value) = value else { return };
        let by = [SortBy::Name, SortBy::Modified, SortBy::Size, SortBy::Type]
            .into_iter()
            .find(|by| Some(sort_name(*by)) == value.str());
        if let Some(by) = by {
            action.set_state(value);
            app::state().update_config(|c| {
                c.sort_by = by;
                // Le plus récent ou le plus gros d'abord : c'est ce que l'on cherche.
                c.sort_descending = matches!(by, SortBy::Modified | SortBy::Size);
            });
        }
    });
    actions.add_action(&sort);
}

fn sort_name(by: SortBy) -> &'static str {
    match by {
        SortBy::Name => "name",
        SortBy::Modified => "modified",
        SortBy::Size => "size",
        SortBy::Type => "type",
    }
}

fn toggle(
    actions: &gio::ActionMap,
    name: &str,
    get: fn(&Config) -> bool,
    set: fn(&mut Config, bool),
) {
    let initial = get(&app::state().config.borrow());
    let action = gio::SimpleAction::new_stateful(name, None, &initial.to_variant());
    action.connect_activate(move |_, _| app::state().update_config(|c| set(c, !get(c))));
    actions.add_action(&action);
}

/// Remet l'état des menus en accord avec les préférences, modifiables ailleurs.
pub fn sync_states() {
    let state = app::state();
    let config = state.config.borrow().clone();
    let set = |name: &str, value: glib::Variant| {
        if let Some(action) = state.actions.lookup_action(name).and_downcast::<gio::SimpleAction>()
            && action.state().as_ref() != Some(&value)
        {
            action.set_state(&value);
        }
    };
    set("show-hidden", config.show_hidden.to_variant());
    set("sort-descending", config.sort_descending.to_variant());
    set("folders-first", config.folders_first.to_variant());
    set("sort-by", sort_name(config.sort_by).to_variant());
}

type Handler = fn(&Rc<Window>, &Rc<Page>);

const HANDLERS: [(&str, Handler); 60] = [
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
            w.widget.present();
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
    ("preview", |w, p| preview::toggle(w, p)),
    ("copy", |w, p| to_clipboard(w, p, false)),
    ("cut", |w, p| to_clipboard(w, p, true)),
    ("copy-path", |w, p| {
        let files = p.selected_files();
        clipboard::set_text(&clipboard::paths_text(&files));
        w.toast(if files.len() > 1 { "Chemins copiés" } else { "Chemin copié" });
    }),
    ("copy-path-here", |w, p| {
        clipboard::set_text(&p.location().text());
        w.toast("Chemin copié");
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
            properties::show(&w.widget, files);
        }
    }),
    ("properties-here", |w, p| {
        if let Some(folder) = p.location().folder() {
            properties::show(&w.widget, vec![folder.clone()]);
        }
    }),
    ("select-all", |_, p| p.select_all()),
    ("invert-selection", |_, p| p.invert_selection()),
    ("undo", |w, _| jobs::undo(w)),
    ("redo", |w, _| jobs::redo(w)),
    ("go-back", |_, p| p.go_back()),
    ("go-forward", |_, p| p.go_forward()),
    ("go-up", |_, p| p.go_up()),
    ("go-home", |w, _| w.go(Location::home())),
    ("edit-location", |w, _| w.path_bar().edit()),
    ("search", |w, _| w.toggle_search()),
    ("reload", |_, p| p.reload()),
    ("new-tab", |w, p| {
        w.add_tab(p.location(), true);
    }),
    ("close-tab", |w, _| w.close_tab()),
    ("close", |w, _| w.widget.close()),
    ("reopen-tab", |w, _| w.reopen_tab()),
    ("next-tab", |w, _| w.next_tab(true)),
    ("previous-tab", |w, _| w.next_tab(false)),
    ("toggle-view", |_, _| {
        app::state().update_config(|c| {
            c.view = if c.view == View::Grid { View::List } else { View::Grid };
        })
    }),
    ("toggle-sidebar", |w, _| w.toggle_sidebar()),
    ("connect-server", |w, _| dialogs::connect_server(w)),
    ("preferences", |w, _| dialogs::preferences(w)),
    ("shortcuts", |w, _| dialogs::shortcuts(w)),
    ("about", |w, _| dialogs::about(w)),
    ("view-list", |_, _| app::state().update_config(|c| c.view = View::List)),
];

const VIEW_HANDLERS: [(&str, fn()); 4] = [
    ("view-grid", || app::state().update_config(|c| c.view = View::Grid)),
    ("zoom-in", || page::zoom(1)),
    ("zoom-out", || page::zoom(-1)),
    ("zoom-reset", || page::zoom(0)),
];

pub fn add_to_window(window: &Rc<Window>) {
    for (name, handler) in HANDLERS {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(window);
        action.connect_activate(move |_, _| {
            if let Some(window) = weak.upgrade()
                && let Some(page) = window.page()
            {
                handler(&window, &page);
            }
        });
        window.actions.add_action(&action);
    }
    for (name, handler) in VIEW_HANDLERS {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(move |_, _| handler());
        window.actions.add_action(&action);
    }
    let tab = gio::SimpleAction::new("tab", Some(glib::VariantTy::INT32));
    let weak = Rc::downgrade(window);
    tab.connect_activate(move |_, index| {
        if let (Some(window), Some(index)) = (weak.upgrade(), index.and_then(|i| i.get())) {
            window.select_tab(index);
        }
    });
    window.actions.add_action(&tab);
    window.widget.insert_action_group("win", Some(&window.actions));
}

/// Désactive ce qui n'a pas de sens pour la sélection et l'emplacement affichés.
pub fn update(window: &Rc<Window>, page: &Rc<Page>) {
    let state = app::state();
    let location = page.location();
    let trash = location == Location::Trash;
    let folder = location.folder().is_some() && !page.is_searching();
    let some = !page.selection.selection().is_empty();
    let enable = |names: &[&str], on: bool| {
        for name in names {
            if let Some(action) =
                window.actions.lookup_action(name).and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(on);
            }
        }
    };
    enable(&["go-back"], page.can_go_back());
    enable(&["go-forward"], page.can_go_forward());
    enable(&["go-up"], location.parent().is_some());
    enable(&["undo"], !state.undo.borrow().is_empty());
    enable(&["redo"], !state.redo.borrow().is_empty());
    enable(&["open", "delete", "trash", "properties", "preview"], some);
    enable(
        &["copy", "cut", "copy-path", "rename", "move-to", "copy-to", "star", "unstar", "compress"],
        some && !trash,
    );
    enable(&["link"], some && folder);
    enable(&["restore"], some && trash);
    enable(&["empty-trash"], !trash || page.selection.n_items() > 0);
    enable(&["paste", "paste-link", "new-folder", "new-document"], folder);
    enable(&["terminal-here"], location.path().is_some());
}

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
    clipboard::set_files(&files, cut);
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
                    if let Some(display) = gtk::gdk::Display::default() {
                        let _ = display.clipboard().set_content(None::<&gtk::gdk::ContentProvider>);
                    }
                    app::state().cut.borrow_mut().clear();
                    app::emit(&app::Event::Clipboard);
                }
            }
            Content::Image(data) => save_image(&window, dest, data),
            Content::Nothing => window.toast("Rien à coller"),
        }
    });
}

/// Colle une capture d'écran sous forme de fichier.
fn save_image(window: &Rc<Window>, dest: gio::File, data: glib::Bytes) {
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

    #[test]
    fn every_accelerator_has_an_action() {
        let known = |name: &str| {
            HANDLERS.iter().any(|(n, _)| *n == name)
                || VIEW_HANDLERS.iter().any(|(n, _)| *n == name)
        };
        for (action, _) in ACCELS {
            if let Some(name) = action.strip_prefix("win.") {
                assert!(known(name), "{action}");
            }
        }
    }

    #[test]
    fn action_names_are_unique() {
        let mut names: Vec<_> = HANDLERS.iter().map(|(n, _)| *n).collect();
        names.extend(VIEW_HANDLERS.iter().map(|(n, _)| *n));
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }
}
