//! Fenêtre qui contient une page : le gestionnaire de fichiers, ou le sélecteur du portail.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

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
