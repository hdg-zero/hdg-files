//! Fenêtre qui contient une page : le gestionnaire de fichiers, ou le sélecteur du portail.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;

use crate::location::Location;
use crate::page::Page;
use crate::pathbar::PathBar;
use crate::window::Window;

/// Ce que la page, la barre latérale et la barre de chemin attendent de leur fenêtre.
pub trait Host {
    /// Parent des dialogues, et porteur des actions `win.*`.
    fn toplevel(&self) -> gtk::Window;
    fn page(&self) -> Option<Rc<Page>>;
    fn path_bar(&self) -> Rc<PathBar>;
    fn navigate(self: Rc<Self>, location: Location);
    /// L'emplacement ou la recherche de `page` a changé.
    fn page_changed(self: Rc<Self>, page: &Rc<Page>);
    fn selection_changed(self: Rc<Self>);
    fn toast(&self, text: &str);
    /// La fenêtre du gestionnaire, seule à modifier des fichiers. Le sélecteur n'en a pas : tout
    /// ce qui déplace, copie ou supprime passe par ici et lui est donc fermé.
    fn manager(self: Rc<Self>) -> Option<Rc<Window>> {
        None
    }
}

/// Lien faible vers la fenêtre, qui change quand un onglet est détaché.
#[derive(Default, Clone)]
pub struct HostRef(RefCell<Option<Weak<dyn Host>>>);

impl HostRef {
    pub fn new(host: &Rc<dyn Host>) -> Self {
        Self(RefCell::new(Some(Rc::downgrade(host))))
    }

    pub fn set(&self, host: &Rc<dyn Host>) {
        self.0.replace(Some(Rc::downgrade(host)));
    }

    pub fn get(&self) -> Option<Rc<dyn Host>> {
        self.0.borrow().as_ref()?.upgrade()
    }

    pub fn manager(&self) -> Option<Rc<Window>> {
        self.get()?.manager()
    }
}

/// Images dessinées avant de rendre le clavier.
const FRAMES: u32 = 2;

/// Rend le clavier au contenu quand la fenêtre n'a plus d'élément actif : barre latérale repliée
/// ou dépliée, élément supprimé. Sans cela, la touche suivante irait au premier bouton venu.
/// `fallback` désigne l'élément à activer quand le dernier ne peut plus l'être.
pub fn keep_focus(window: &impl IsA<gtk::Window>, fallback: impl Fn() + 'static) {
    let last = Rc::new(glib::WeakRef::<gtk::Widget>::new());
    let (pending, fallback) = (Rc::new(Cell::new(false)), Rc::new(fallback));
    window.upcast_ref::<gtk::Window>().connect_focus_widget_notify(move |window| {
        if let Some(widget) = gtk::prelude::GtkWindowExt::focus(window) {
            // Sans élément actif, GTK prend le premier bouton venu : ce n'est pas un choix.
            if !pending.get() || chosen(&widget) {
                last.set(Some(&widget));
            }
            return;
        }
        if pending.replace(true) {
            return;
        }
        let (last, frames) = (Rc::clone(&last), Cell::new(0));
        let (pending, fallback) = (Rc::clone(&pending), Rc::clone(&fallback));
        // Une fois la fenêtre redessinée : avant, GTK retirerait encore le clavier à un élément
        // pas encore replacé. Un dialogue, un menu, un champ ou une vue qui l'a pris le garde.
        window.add_tick_callback(move |window, _| {
            if frames.replace(frames.get() + 1) < FRAMES {
                return glib::ControlFlow::Continue;
            }
            pending.set(false);
            if !gtk::prelude::GtkWindowExt::focus(window).is_some_and(|widget| chosen(&widget))
                && !last.upgrade().is_some_and(|widget| restore(&widget))
            {
                fallback();
            }
            glib::ControlFlow::Break
        });
    });
}

fn chosen(widget: &gtk::Widget) -> bool {
    if !widget.is_mapped() {
        return false;
    }
    widget.is::<gtk::Text>()
        || [gtk::ListBase::static_type(), adw::Dialog::static_type(), gtk::Popover::static_type()]
            .into_iter()
            .any(|kind| widget.type_().is_a(kind) || widget.ancestor(kind).is_some())
}

fn restore(widget: &gtk::Widget) -> bool {
    if !widget.is_mapped() {
        return false;
    }
    // Un champ garde sa sélection, et une vue retrouve son élément courant : le widget qui
    // l'affichait peut en montrer un autre.
    if let Some(text) = widget.downcast_ref::<gtk::Text>() {
        text.grab_focus_without_selecting()
    } else if let Some(view) = widget.ancestor(gtk::ListBase::static_type()) {
        view.grab_focus()
    } else {
        widget.grab_focus()
    }
}
