//! Cellules des vues : création, remplissage et rafraîchissement.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib, pango};
use hdg_files_core::config::View;
use hdg_files_core::ops::native_path;
use hdg_files_core::{Entry, Kind, listing};

use super::Page;
use crate::item::FileItem;
use crate::{app, icons, theme};

/// Cellule affichant un élément en ce moment.
pub struct Bound {
    pub item: FileItem,
    /// Widget créé par la fabrique.
    pub widget: gtk::Widget,
    refresh: Rc<dyn Fn()>,
}

/// Icône ou vignette, avec l'emblème des liens.
#[derive(Clone)]
struct Icon {
    overlay: gtk::Overlay,
    image: gtk::Image,
    emblem: gtk::Image,
}

impl Icon {
    fn new() -> Self {
        let image = gtk::Image::new();
        let emblem = gtk::Image::builder()
            .css_classes(["emblem"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .visible(false)
            .build();
        let overlay = gtk::Overlay::builder()
            .child(&image)
            .halign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        overlay.add_overlay(&emblem);
        Self { overlay, image, emblem }
    }

    fn show(&self, item: &FileItem, size: i32) {
        self.image.set_pixel_size(size);
        match item.thumbnail() {
            Some(texture) => self.image.set_paintable(Some(&icons::Thumb::new(&texture))),
            None => {
                let accent = theme::folder_accent(&app::state().config.borrow());
                item.with(|entry| icons::show(&self.image, entry, accent));
            }
        }
        let emblem = item.with(emblem);
        self.emblem.set_visible(emblem.is_some() && size >= 32);
        self.emblem.set_icon_name(emblem);
    }
}

fn emblem(entry: &Entry) -> Option<&'static str> {
    if entry.is_symlink {
        Some("emblem-symbolic-link")
    } else if app::state().is_starred(&entry.file.uri()) {
        Some("starred-symbolic")
    } else if !entry.can_write && entry.trash.is_none() {
        Some("changes-prevent-symbolic")
    } else {
        None
    }
}

/// Ce qu'une fabrique garde pour chaque cellule recyclée.
struct Slot {
    signal: Option<glib::SignalHandlerId>,
    thumbnail_signal: Option<glib::SignalHandlerId>,
}

impl Page {
    pub(super) fn setup_factories(self: &Rc<Self>) {
        self.grid.set_factory(Some(&self.main_factory(View::Grid)));
        self.columns.name.set_factory(Some(&self.main_factory(View::List)));
        self.columns.setup_factories(self);
    }

    /// Fabrique de la cellule principale : icône et nom.
    fn main_factory(self: &Rc<Self>, view: View) -> gtk::SignalListItemFactory {
        let factory = gtk::SignalListItemFactory::new();
        let weak = Rc::downgrade(self);
        factory.connect_setup(glib::clone!(
            #[strong]
            weak,
            move |_, object| {
                let (Some(page), Some(cell)) =
                    (weak.upgrade(), object.downcast_ref::<gtk::ListItem>())
                else {
                    return;
                };
                page.setup_main(cell, view);
            }
        ));
        factory
    }

    fn setup_main(self: &Rc<Self>, cell: &gtk::ListItem, view: View) {
        let icon = Icon::new();
        let label = gtk::Label::builder().ellipsize(pango::EllipsizeMode::Middle).build();
        let content = match view {
            View::Grid => {
                label.set_wrap(true);
                label.set_wrap_mode(pango::WrapMode::WordChar);
                label.set_lines(3);
                label.set_justify(gtk::Justification::Center);
                label.set_valign(gtk::Align::Start);
                label.set_vexpand(true);
                gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(7)
                    .css_classes(["grid-cell"])
                    .build()
            }
            View::List => {
                label.set_xalign(0.0);
                label.set_hexpand(true);
                gtk::Box::builder().spacing(10).build()
            }
        };
        content.append(&icon.overlay);
        content.append(&label);
        // L'info-bulle ne répète le nom que s'il est coupé.
        content.set_has_tooltip(true);
        content.connect_query_tooltip(glib::clone!(
            #[weak]
            label,
            #[upgrade_or]
            false,
            move |_, _, _, _, tooltip| {
                tooltip.set_text(Some(&label.label()));
                label.layout().is_ellipsized()
            }
        ));
        self.add_drag(&content, cell);
        cell.set_child(Some(&content));

        let slot = Rc::new(RefCell::new(Slot { signal: None, thumbnail_signal: None }));
        let weak = Rc::downgrade(self);
        // L'élément change quand la cellule est recyclée : un seul abonnement suffit.
        let current: Rc<RefCell<Option<FileItem>>> = Rc::default();
        let refresh: Rc<dyn Fn()> = Rc::new(glib::clone!(
            #[strong]
            weak,
            #[strong]
            current,
            #[weak]
            content,
            #[weak]
            label,
            move || {
                let (Some(page), Some(item)) = (weak.upgrade(), current.borrow().clone()) else {
                    return;
                };
                let size = page.icon_size();
                icon.show(&item, size);
                if view == View::Grid {
                    content.set_width_request((size + 28).max(104));
                    label.set_max_width_chars((size / 8).max(12));
                }
                item.with(|entry| {
                    label.set_label(&entry.name);
                    let cut = {
                        let state = app::state();
                        let cut = state.cut.borrow();
                        !cut.is_empty() && cut.contains(entry.file.uri().as_str())
                    };
                    set_class(&content, "cut", cut);
                    set_class(&content, "hidden-file", entry.hidden);
                });
                let state = app::state();
                let pixels = size * content.scale_factor();
                state.thumbs.request(&item, pixels, &state.config.borrow());
            }
        ));
        cell.connect_item_notify(move |cell| {
            let Some(page) = weak.upgrade() else { return };
            if let Some(old) = current.take() {
                let mut slot = slot.borrow_mut();
                for id in [slot.signal.take(), slot.thumbnail_signal.take()].into_iter().flatten() {
                    old.disconnect(id);
                }
                old.remove_bound();
                app::state().thumbs.cancel(&old);
                page.cells.borrow_mut().retain(|b| b.widget != content);
            }
            let Some(item) = cell.item().and_downcast::<FileItem>() else { return };
            current.replace(Some(item.clone()));
            item.add_bound();
            cell.set_accessible_label(&item.with(|e| e.name.clone()));
            let on_change = {
                let refresh = Rc::clone(&refresh);
                move |_: &FileItem| refresh()
            };
            let mut slot = slot.borrow_mut();
            slot.signal = Some(item.connect_revision_notify(on_change.clone()));
            slot.thumbnail_signal = Some(item.connect_thumbnail_notify(on_change));
            page.cells.borrow_mut().push(Bound {
                item,
                widget: content.clone().upcast(),
                refresh: Rc::clone(&refresh),
            });
            refresh();
        });
    }

    /// Colonne de texte. `text` est relu quand l'élément change.
    pub(super) fn text_factory(
        self: &Rc<Self>,
        css: &'static [&'static str],
        xalign: f32,
        text: impl Fn(&Rc<Page>, &FileItem) -> String + 'static,
    ) -> gtk::SignalListItemFactory {
        let factory = gtk::SignalListItemFactory::new();
        let weak = Rc::downgrade(self);
        let text = Rc::new(text);
        factory.connect_setup(move |_, object| {
            let Some(cell) = object.downcast_ref::<gtk::ListItem>() else { return };
            let label = gtk::Label::builder()
                .xalign(xalign)
                .ellipsize(pango::EllipsizeMode::Middle)
                .build();
            css.iter().for_each(|class| label.add_css_class(class));
            cell.set_child(Some(&label));
            let bound: RefCell<Option<(FileItem, glib::SignalHandlerId)>> = RefCell::default();
            let (weak, text) = (weak.clone(), Rc::clone(&text));
            cell.connect_item_notify(move |cell| {
                if let Some((old, id)) = bound.take() {
                    old.disconnect(id);
                }
                let Some(item) = cell.item().and_downcast::<FileItem>() else { return };
                let refresh = glib::clone!(
                    #[strong]
                    weak,
                    #[strong]
                    text,
                    #[weak]
                    label,
                    move |item: &FileItem| {
                        if let Some(page) = weak.upgrade() {
                            label.set_label(&text(&page, item));
                        }
                    }
                );
                refresh(&item);
                let id = item.connect_revision_notify(refresh);
                bound.replace(Some((item, id)));
            });
        });
        factory
    }

    /// Redessine les cellules visibles, sans reconstruire la vue.
    pub(super) fn refresh_cells(&self) {
        let refresh: Vec<_> = self.cells.borrow().iter().map(|b| Rc::clone(&b.refresh)).collect();
        for refresh in refresh {
            refresh();
        }
    }

    /// Cellule affichant `item`, pour y ancrer une bulle.
    pub fn widget_of(&self, item: &FileItem) -> Option<gtk::Widget> {
        self.cells.borrow().iter().find(|b| b.item == *item).map(|b| b.widget.clone())
    }

    /// Élément affiché sous un point de la vue.
    pub(super) fn item_under(
        &self,
        view: &gtk::Widget,
        x: f64,
        y: f64,
    ) -> Option<(FileItem, gtk::Widget)> {
        let mut widget = view.pick(x, y, gtk::PickFlags::DEFAULT)?;
        // Remonte jusqu'à la ligne ou la case, enfant direct de la liste.
        let holder = loop {
            if matches!(widget.css_name().as_str(), "row" | "child") {
                break widget;
            }
            if widget == *view {
                return None;
            }
            widget = widget.parent()?;
        };
        let cells = self.cells.borrow();
        let bound = cells.iter().find(|b| b.widget.is_ancestor(&holder))?;
        Some((bound.item.clone(), holder))
    }

    /// Compte les éléments d'un dossier la première fois qu'il est visible.
    pub(super) fn count_children(self: &Rc<Self>, item: &FileItem) {
        let Some(path) =
            item.with(|e| (e.kind == Kind::Directory).then(|| native_path(&e.file)).flatten())
        else {
            return;
        };
        let hidden = app::state().config.borrow().show_hidden;
        let item = item.downgrade();
        glib::spawn_future_local(async move {
            let count = gio::spawn_blocking(move || listing::count_children(&path, hidden)).await;
            if let (Some(item), Ok(Some(count))) = (item.upgrade(), count)
                && item.children() != Some(count)
            {
                item.set_children(count);
            }
        });
    }
}

pub(super) fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}
