//! Objet GObject placé dans les modèles de liste.

use std::cell::{Cell, RefCell};

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use hdg_files_core::Entry;
use hdg_files_core::thumbnail::Size;

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::FileItem)]
    pub struct FileItem {
        pub entry: RefCell<Option<Entry>>,
        #[property(get, set, nullable)]
        pub thumbnail: RefCell<Option<gtk::gdk::Texture>>,
        /// Change quand `entry` est remplacé, pour rafraîchir les cellules visibles.
        #[property(get, set)]
        pub revision: Cell<u32>,
        /// Nombre d'éléments d'un dossier, compté quand il devient visible.
        pub children: Cell<Option<u64>>,
        /// Taille demandée pour `thumbnail` : une petite image reste plus petite que sa case.
        pub thumbnail_size: Cell<Option<Size>>,
        pub thumbnail_failed: Cell<bool>,
        /// Nombre de cellules qui affichent cet objet.
        pub bound: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FileItem {
        const NAME: &'static str = "HdgFileItem";
        type Type = super::FileItem;
    }

    #[glib::derived_properties]
    impl ObjectImpl for FileItem {}
}

glib::wrapper! {
    pub struct FileItem(ObjectSubclass<imp::FileItem>);
}

impl FileItem {
    pub fn new(entry: Entry) -> Self {
        let item: Self = glib::Object::new();
        item.imp().entry.replace(Some(entry));
        item
    }

    /// Lit l'élément sans le copier.
    pub fn with<T>(&self, read: impl FnOnce(&Entry) -> T) -> T {
        read(self.imp().entry.borrow().as_ref().expect("toujours défini par new"))
    }

    pub fn entry(&self) -> Entry {
        self.with(Clone::clone)
    }

    pub fn file(&self) -> gtk::gio::File {
        self.with(|e| e.file.clone())
    }

    pub fn is_dir(&self) -> bool {
        self.with(Entry::is_dir)
    }

    pub fn update(&self, entry: Entry) {
        let content_changed =
            self.with(|old| old.modified != entry.modified || old.size != entry.size);
        self.imp().entry.replace(Some(entry));
        self.imp().children.set(None);
        if content_changed {
            self.imp().thumbnail_failed.set(false);
            self.show_thumbnail(None, None);
        }
        self.set_revision(self.revision().wrapping_add(1));
    }

    pub fn children(&self) -> Option<u64> {
        self.imp().children.get()
    }

    pub fn set_children(&self, count: u64) {
        self.imp().children.set(Some(count));
        self.set_revision(self.revision().wrapping_add(1));
    }

    /// Affiche une vignette, ou l'oublie.
    pub fn show_thumbnail(&self, texture: Option<gtk::gdk::Texture>, size: Option<Size>) {
        // Avant la propriété : son changement fait aussitôt vérifier la taille.
        self.imp().thumbnail_size.set(size);
        self.set_thumbnail(texture);
    }

    pub fn thumbnail_size(&self) -> Option<Size> {
        self.imp().thumbnail_size.get()
    }

    pub fn thumbnail_failed(&self) -> bool {
        self.imp().thumbnail_failed.get()
    }

    pub fn mark_thumbnail_failed(&self) {
        self.imp().thumbnail_failed.set(true);
    }

    pub fn is_bound(&self) -> bool {
        self.imp().bound.get() > 0
    }

    pub fn add_bound(&self) {
        self.imp().bound.set(self.imp().bound.get() + 1);
    }

    pub fn remove_bound(&self) {
        self.imp().bound.set(self.imp().bound.get().saturating_sub(1));
    }
}
