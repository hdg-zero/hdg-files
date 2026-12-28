//! Ligne d'un signet dans la barre latérale : ordre, nom et dossier disparu.

use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use hdg_files_core::bookmarks::{self, Bookmark};

use crate::host::HostRef;
use crate::page::{self, Choice, set_class};
use crate::window::Window;
use crate::{app, dialogs};

/// Signet glissé dans la liste, désigné par son adresse. Un type à part : ni les dossiers ni les
/// autres applications ne le prennent pour un fichier à déplacer.
#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "HdgDraggedBookmark")]
struct Dragged(String);

/// Rend le signet `uri` déplaçable, et renommable avec F2.
pub fn setup(row: &gtk::ListBoxRow, uri: &str, host: &HostRef) {
    add_reorder(row, uri);
    let (host, uri) = (host.clone(), uri.to_owned());
    let action = gtk::CallbackAction::new(move |_, _| {
        if let Some(window) = host.manager() {
            rename(&window, uri.clone());
        }
        glib::Propagation::Stop
    });
    let keys = gtk::ShortcutController::new();
    let trigger = gtk::ShortcutTrigger::parse_string("F2");
    keys.add_shortcut(gtk::Shortcut::new(trigger, Some(action)));
    row.add_controller(keys);
}

/// Glisser un signet entre deux autres change son rang.
fn add_reorder(row: &gtk::ListBoxRow, uri: &str) {
    let source = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
    let dragged = Dragged(uri.to_owned());
    source.connect_prepare(move |source, _, _| {
        // L'icône seule : la ligne entière cacherait le trait qui montre la place.
        let icon = source.widget().and_then(|row| row.first_child()?.first_child());
        source.set_icon(Some(&gtk::WidgetPaintable::new(icon.as_ref()).current_image()), -10, -10);
        Some(gdk::ContentProvider::for_value(&dragged.to_value()))
    });
    source.connect_drag_begin(page::watch_drag);
    row.add_controller(source);

    let mark = |target: &gtk::DropTarget, after: Option<bool>| {
        if let Some(row) = target.widget() {
            page::set_class(&row, "drop-before", after == Some(false));
            page::set_class(&row, "drop-after", after == Some(true));
        }
    };
    let is_after = |target: &gtk::DropTarget, y: f64| {
        target.widget().is_some_and(|r| y * 2.0 > r.height().into())
    };
    let target = gtk::DropTarget::new(Dragged::static_type(), gdk::DragAction::MOVE);
    target.set_preload(true);
    let anchor = uri.to_owned();
    page::follow_drag(&target, move |target, _, y| match target.value_as::<Dragged>() {
        None => Choice::Waiting,
        Some(dragged) if dragged.0 == anchor => Choice::Action(gdk::DragAction::empty()),
        Some(_) => {
            mark(target, Some(is_after(target, y)));
            Choice::Action(gdk::DragAction::MOVE)
        }
    });
    target.connect_leave(move |target| mark(target, None));
    let anchor = uri.to_owned();
    target.connect_drop(move |target, value, _, y| {
        mark(target, None);
        let Ok(dragged) = value.get::<Dragged>() else { return false };
        edit(|list| bookmarks::reorder(list, &dragged.0, &anchor, is_after(target, y)))
    });
    row.add_controller(target);
}

/// Modifie la liste des signets. `change` renvoie `false` s'il n'y a rien à enregistrer.
fn edit(change: impl FnOnce(&mut Vec<Bookmark>) -> bool) -> bool {
    let state = app::state();
    let mut list = state.bookmarks.borrow().clone();
    let changed = change(&mut list);
    if changed {
        state.set_bookmarks(list);
    }
    changed
}

/// Demande un nouveau nom pour le signet ; son dossier garde le sien.
pub fn rename(window: &Rc<Window>, uri: String) {
    let bookmark = app::state().bookmarks.borrow().iter().find(|b| b.uri == uri).cloned();
    let Some(bookmark) = bookmark else { return };
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        let Some(name) = dialogs::ask_bookmark_name(&window.widget, &bookmark).await else {
            return;
        };
        // La liste a pu changer pendant la saisie.
        edit(|list| {
            let found = list.iter_mut().find(|b| b.uri == uri);
            found.map(|bookmark| bookmark.rename(&name)).is_some()
        });
    });
}

/// Monte ou descend le signet d'un rang.
pub fn shift(uri: &str, offset: isize) {
    edit(|list| {
        let Some(index) = list.iter().position(|b| b.uri == uri) else { return false };
        let other = index.checked_add_signed(offset).filter(|i| *i < list.len());
        other.map(|other| list.swap(index, other)).is_some()
    });
}

pub fn remove(uri: &str) {
    edit(|list| {
        let count = list.len();
        list.retain(|b| b.uri != uri);
        list.len() != count
    });
}

/// Estompe les signets dont le dossier local n'existe plus, et rétablit ceux qui sont revenus.
pub fn mark_missing(rows: Vec<(glib::WeakRef<gtk::ListBoxRow>, PathBuf)>) {
    if rows.is_empty() {
        return;
    }
    glib::spawn_future_local(async move {
        let folders: Vec<_> = rows.iter().map(|(_, path)| path.clone()).collect();
        let Ok(missing) = gio::spawn_blocking(move || bookmarks::missing(&folders)).await else {
            return;
        };
        for ((row, path), missing) in rows.into_iter().zip(missing) {
            let Some(row) = row.upgrade() else { continue };
            set_class(&row, "missing", missing);
            let mut text = path.to_string_lossy().into_owned();
            if missing {
                text.push_str("\nDossier introuvable : déplacé, renommé ou supprimé");
            }
            row.set_tooltip_text(Some(&text));
        }
    });
}
