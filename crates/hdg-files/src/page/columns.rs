//! Colonnes de la vue en liste.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;
use hdg_files_core::config::SortBy;
use hdg_files_core::{Kind, format};

use super::Page;
use crate::item::FileItem;
use crate::location::Location;
use crate::{app, clipboard};

pub struct Columns {
    pub name: gtk::ColumnViewColumn,
    place: gtk::ColumnViewColumn,
    size: gtk::ColumnViewColumn,
    kind: gtk::ColumnViewColumn,
    modified: gtk::ColumnViewColumn,
    /// Fenêtre étroite : seuls le nom et la taille restent.
    narrow: Cell<bool>,
    mixed: Cell<bool>,
}

impl Columns {
    pub fn new(view: &gtk::ColumnView) -> Self {
        let column = |title: &str, width: i32, sortable: bool| {
            let column = gtk::ColumnViewColumn::builder().title(title).resizable(true).build();
            if width > 0 {
                column.set_fixed_width(width);
            } else {
                column.set_expand(true);
            }
            if sortable {
                // Le vrai tri est celui du modèle : ce trieur ne sert qu'à rendre l'en-tête cliquable.
                column.set_sorter(Some(&gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal)));
            }
            view.append_column(&column);
            column
        };
        Self {
            name: column("Nom", 0, true),
            place: column("Emplacement", 240, false),
            size: column("Taille", 120, true),
            kind: column("Type", 170, true),
            modified: column("Modifié", 170, true),
            narrow: Cell::default(),
            mixed: Cell::default(),
        }
    }

    /// Montre les colonnes utiles à l'emplacement.
    pub fn adapt(&self, location: &Location, searching: bool) {
        self.mixed.set(searching || !matches!(location, Location::Folder(_)));
        self.update_visible();
        let trash = *location == Location::Trash && !searching;
        self.place.set_title(Some(if trash { "Emplacement d'origine" } else { "Emplacement" }));
        self.modified.set_title(Some(if trash { "Supprimé" } else { "Modifié" }));
    }

    pub fn set_narrow(&self, narrow: bool) {
        self.narrow.set(narrow);
        self.update_visible();
    }

    fn update_visible(&self) {
        let (wide, mixed) = (!self.narrow.get(), self.mixed.get());
        self.place.set_visible(wide && mixed);
        self.kind.set_visible(wide && !mixed);
        self.modified.set_visible(wide);
    }

    pub fn setup_factories(&self, page: &Rc<Page>) {
        self.size.set_factory(Some(&page.text_factory(
            &["dim-label", "numeric"],
            0.0,
            |page, item| {
                let (is_dir, special) = item.with(|e| (e.is_dir(), e.kind != Kind::File));
                if is_dir {
                    if item.children().is_none() {
                        page.count_children(item);
                    }
                    item.children()
                        .map(|n| format::count(n, "élément", "éléments"))
                        .unwrap_or_default()
                } else if special {
                    "—".into()
                } else {
                    format::size(item.with(|e| e.size))
                }
            },
        )));
        self.kind.set_factory(Some(
            &page.text_factory(&["dim-label"], 0.0, |_, item| item.with(kind_name)),
        ));
        self.modified.set_factory(Some(&page.text_factory(
            &["dim-label", "numeric"],
            0.0,
            |_, item| format::date(item.with(super::time)),
        )));
        self.place.set_factory(Some(
            &page.text_factory(&["dim-label"], 0.0, |page, item| place(page, item)),
        ));

        let weak = Rc::downgrade(page);
        let columns = [
            (self.name.clone(), SortBy::Name),
            (self.size.clone(), SortBy::Size),
            (self.kind.clone(), SortBy::Type),
            (self.modified.clone(), SortBy::Modified),
        ];
        let sorter = page.list.sorter().and_downcast::<gtk::ColumnViewSorter>();
        let Some(sorter) = sorter else { return };
        sorter.connect_changed(move |sorter, _| {
            let Some(page) = weak.upgrade() else { return };
            if page.syncing_sort.get() {
                return;
            }
            let Some(column) = sorter.primary_sort_column() else { return };
            let Some((_, by)) = columns.iter().find(|(c, _)| *c == column) else { return };
            let descending = sorter.primary_sort_order() == gtk::SortType::Descending;
            app::state().update_config(|config| {
                config.sort_by = *by;
                config.sort_descending = descending;
            });
        });
    }

    /// Reflète le tri courant sur la flèche des en-têtes.
    pub fn show_sort(&self, view: &gtk::ColumnView, by: SortBy, descending: bool) {
        let column = match by {
            SortBy::Name => &self.name,
            SortBy::Size => &self.size,
            SortBy::Type => &self.kind,
            SortBy::Modified => &self.modified,
        };
        let order = if descending { gtk::SortType::Descending } else { gtk::SortType::Ascending };
        let current = view.sorter().and_downcast::<gtk::ColumnViewSorter>();
        let same = current.is_some_and(|s| {
            s.primary_sort_column().as_ref() == Some(column) && s.primary_sort_order() == order
        });
        if !same {
            view.sort_by_column(Some(column), order);
        }
    }
}

pub fn kind_name(entry: &hdg_files_core::Entry) -> String {
    match entry.kind {
        Kind::Directory => "Dossier".into(),
        Kind::BrokenLink => "Lien cassé".into(),
        Kind::Special => "Fichier spécial".into(),
        Kind::Mountable => "Emplacement réseau".into(),
        Kind::File => gtk::gio::content_type_get_description(&entry.content_type).into(),
    }
}

/// Dossier contenant l'élément, relatif à la recherche en cours quand c'est possible.
fn place(page: &Page, item: &FileItem) -> String {
    let (file, trash) = item.with(|e| (e.file.clone(), e.trash.clone()));
    if let Some(trash) = trash {
        let parent = trash.original.parent().map(|p| p.to_string_lossy().into_owned());
        return shorten(parent.unwrap_or_default());
    }
    let Some(parent) = file.parent() else { return String::new() };
    if let Some(folder) = page.location().folder() {
        if folder.equal(&parent) {
            return "Ici".into();
        }
        if let Some(relative) = folder.relative_path(&parent) {
            return relative.to_string_lossy().into_owned();
        }
    }
    shorten(clipboard::paths_text(&[parent]))
}

fn shorten(path: String) -> String {
    let home = gtk::glib::home_dir();
    match path.strip_prefix(&*home.to_string_lossy()) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path,
    }
}
