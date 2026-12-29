//! Fenêtre : onglets, navigation et recherche. Son affichage est décrit en entier à chaque
//! changement ; l'interface n'en garde rien.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use hdg_files_core::search::{Category, Query};
use serde_json::json;

use crate::location::Location;
use crate::page::Page;
use crate::portal::Picker;
use crate::{actions, app, pathbar};

const SEARCH_DELAY: Duration = Duration::from_millis(180);
/// Onglets fermés que l'on peut rouvrir.
const MAX_CLOSED: usize = 20;

pub const DATES: [(&str, i64); 5] = [
    ("Toutes les dates", 0),
    ("Dernières 24 heures", 1),
    ("7 derniers jours", 7),
    ("30 derniers jours", 30),
    ("12 derniers mois", 365),
];

pub struct Window {
    pub id: u64,
    this: Weak<Self>,
    pages: RefCell<Vec<Rc<Page>>>,
    current: Cell<u64>,
    closed: RefCell<Vec<Location>>,
    /// La zone de recherche est ouverte.
    searching: Cell<bool>,
    search_timer: RefCell<Option<glib::SourceId>>,
    dirty: Cell<bool>,
    /// Dernière description envoyée : la répéter ferait redessiner pour rien.
    shown: RefCell<String>,
    size: Cell<(i32, i32, bool)>,
    /// Présent si la fenêtre choisit des fichiers. Elle n'en modifie alors aucun.
    picker: Option<Rc<Picker>>,
}

impl Window {
    pub fn open(location: Location, select: &[gio::File]) -> Rc<Self> {
        let window = Self::empty();
        let page = window.add_tab(location.clone(), true);
        if !select.is_empty() {
            page.go_and_select(location, select.to_vec());
        }
        app::state().add_window(Rc::clone(&window));
        window
    }

    fn empty() -> Rc<Self> {
        let state = app::state();
        let config = state.config.borrow();
        Self::build(None, (config.window_width, config.window_height, config.maximized))
    }

    pub fn for_picker(picker: Rc<Picker>, size: (i32, i32)) -> Rc<Self> {
        Self::build(Some(picker), (size.0, size.1, false))
    }

    fn build(picker: Option<Rc<Picker>>, size: (i32, i32, bool)) -> Rc<Self> {
        let id = app::new_id();
        Rc::new_cyclic(|this| Self {
            id,
            this: this.clone(),
            pages: RefCell::default(),
            current: Cell::new(0),
            closed: RefCell::default(),
            searching: Cell::new(false),
            search_timer: RefCell::default(),
            dirty: Cell::new(false),
            shown: RefCell::default(),
            size: Cell::new(size),
            picker,
        })
    }

    pub fn picker(&self) -> Option<Rc<Picker>> {
        self.picker.clone()
    }

    /// Seule une fenêtre du gestionnaire modifie des fichiers.
    pub fn is_manager(&self) -> bool {
        self.picker.is_none()
    }

    // ── Cycle de vie ──────────────────────────────────────────────────────────────────────────

    /// Ce qu'il faut pour créer la fenêtre, avant tout contenu.
    pub fn frame(&self) -> serde_json::Value {
        let (width, height, maximized) = self.size.get();
        json!({
            "id": self.id,
            "manager": self.is_manager(),
            "width": width,
            "height": height,
            "maximized": maximized,
            "foreign": self.picker.as_ref().map(|p| p.foreign_parent.clone()).unwrap_or_default(),
            "owner": self.picker.as_ref().and_then(|p| p.owner),
        })
    }

    pub fn present(&self) {
        app::send(&json!({ "type": "present", "window": self.id }));
    }

    /// Met le clavier sur un élément : `view`, `path`, `search` ou `name`.
    pub fn focus(&self, target: &str, text: Option<&str>) {
        app::send(&json!({
            "type": "focus", "window": self.id, "target": target, "text": text,
        }));
    }

    /// Demande à l'interface de fermer la fenêtre : elle seule en connaît les dimensions.
    pub fn ask_close(&self) {
        app::send(&json!({ "type": "close", "window": self.id }));
    }

    pub fn resized(&self, width: i32, height: i32, maximized: bool) {
        // Agrandie, la fenêtre garde en mémoire sa taille ordinaire.
        let (old_width, old_height, _) = self.size.get();
        let (width, height) = if maximized || width <= 0 || height <= 0 {
            (old_width, old_height)
        } else {
            (width, height)
        };
        self.size.set((width, height, maximized));
        if self.is_manager() {
            app::state().update_config(|config| {
                (config.window_width, config.window_height) = (width, height);
                config.maximized = maximized;
            });
        }
    }

    pub fn closed_by_user(&self) {
        match &self.picker {
            Some(picker) => picker.cancel(),
            None => self.close(),
        }
    }

    pub fn size(&self) -> (i32, i32) {
        (self.size.get().0, self.size.get().1)
    }

    pub fn close(&self) {
        if let Some(timer) = self.search_timer.take() {
            timer.remove();
        }
        for page in self.pages.take() {
            page.close();
        }
        crate::dialogs::window_closed(self.id);
        crate::preview::window_closed(self.id);
        app::state().remove_window(self.id);
    }

    // ── Onglets ───────────────────────────────────────────────────────────────────────────────

    pub fn pages(&self) -> Vec<Rc<Page>> {
        self.pages.borrow().clone()
    }

    pub fn page_by_id(&self, id: u64) -> Option<Rc<Page>> {
        self.pages.borrow().iter().find(|p| p.id == id).cloned()
    }

    pub fn page(&self) -> Option<Rc<Page>> {
        self.page_by_id(self.current.get())
    }

    pub fn is_current(&self, page: u64) -> bool {
        self.current.get() == page
    }

    pub fn add_page(&self, page: Rc<Page>, focus: bool) {
        page.set_window(&self.this);
        let mut pages = self.pages.borrow_mut();
        let after = pages.iter().position(|p| p.id == self.current.get()).map_or(0, |i| i + 1);
        let id = page.id;
        pages.insert(after, Rc::clone(&page));
        let shown = focus || pages.len() == 1;
        if shown {
            self.current.set(id);
        }
        drop(pages);
        self.touch();
        if shown {
            page.publish_all();
        }
    }

    pub fn add_tab(&self, location: Location, focus: bool) -> Rc<Page> {
        let page = Page::new(location, None);
        self.add_page(Rc::clone(&page), focus);
        if focus {
            self.leave_search();
            self.focus("view", None);
        }
        page
    }

    pub fn close_tab(&self, id: u64) {
        let Some(page) = self.take_page(id) else { return };
        let mut closed = self.closed.borrow_mut();
        closed.push(page.location());
        if closed.len() > MAX_CLOSED {
            closed.remove(0);
        }
        drop(closed);
        page.close();
        self.after_removal();
    }

    pub fn close_current_tab(&self) {
        self.close_tab(self.current.get());
    }

    /// Retire un onglet sans le fermer. Son voisin prend sa place.
    fn take_page(&self, id: u64) -> Option<Rc<Page>> {
        let mut pages = self.pages.borrow_mut();
        let index = pages.iter().position(|p| p.id == id)?;
        let page = pages.remove(index);
        if self.current.get() == id
            && let Some(next) = pages.get(index).or_else(|| pages.last())
        {
            self.current.set(next.id);
        }
        Some(page)
    }

    fn after_removal(&self) {
        if self.pages.borrow().is_empty() {
            self.ask_close();
        } else {
            self.leave_search();
            self.page_changed();
            if let Some(page) = self.page() {
                page.publish_all();
            }
        }
    }

    pub fn move_tab(id: u64, to: &Rc<Self>, index: usize) {
        if !to.is_manager() {
            return;
        }
        let from = app::state().windows().into_iter().find(|w| w.page_by_id(id).is_some());
        let Some(from) = from else { return };
        let Some(page) = from.take_page(id) else { return };
        page.set_window(&to.this);
        let mut pages = to.pages.borrow_mut();
        let index = index.min(pages.len());
        pages.insert(index, Rc::clone(&page));
        drop(pages);
        to.current.set(id);
        to.leave_search();
        to.page_changed();
        page.publish_all();
        if from.id != to.id {
            from.after_removal();
        }
    }

    /// Un onglet lâché hors des fenêtres en ouvre une nouvelle.
    pub fn detach_tab(id: u64) {
        let from = app::state().windows().into_iter().find(|w| w.page_by_id(id).is_some());
        if !from.is_some_and(|w| w.is_manager() && w.pages.borrow().len() > 1) {
            return;
        }
        let window = Self::empty();
        app::state().add_window(Rc::clone(&window));
        Self::move_tab(id, &window, 0);
    }

    pub fn reopen_tab(&self) {
        let last = self.closed.borrow_mut().pop();
        if let Some(location) = last {
            self.add_tab(location, true);
        }
    }

    pub fn next_tab(&self, offset: isize) {
        let next = {
            let pages = self.pages.borrow();
            let count = pages.len() as isize;
            let Some(index) = pages.iter().position(|p| p.id == self.current.get()) else { return };
            pages[(index as isize + offset).rem_euclid(count) as usize].id
        };
        self.select(next);
    }

    pub fn select_nth(&self, index: usize) {
        let id = self.pages.borrow().get(index).map(|p| p.id);
        if let Some(id) = id {
            self.select(id);
        }
    }

    pub fn select(&self, id: u64) {
        let Some(page) = self.page_by_id(id) else { return };
        if self.current.replace(id) != id {
            self.leave_search();
            self.page_changed();
            page.publish_all();
        }
        self.focus("view", None);
    }

    // ── Navigation ────────────────────────────────────────────────────────────────────────────

    pub fn go(&self, location: Location) {
        if self.picker.is_some() && location == Location::Trash {
            self.toast("La corbeille n'est pas accessible depuis le sélecteur");
            return;
        }
        if let Some(page) = self.page() {
            page.go(location);
            self.focus("view", None);
        }
        // Dans une tuile étroite, la barre latérale couvre les fichiers.
        app::send(&json!({ "type": "fold", "window": self.id }));
    }

    pub fn open_segment(&self, index: usize) {
        let target = self.page().and_then(|p| {
            pathbar::segments(&p.location()).into_iter().nth(index).map(|s| s.location)
        });
        if let Some(location) = target {
            self.go(location);
        }
    }

    fn cwd(&self) -> std::path::PathBuf {
        self.page().and_then(|p| p.location().path()).unwrap_or_else(glib::home_dir)
    }

    pub fn submit_path(&self, text: &str) {
        if !text.trim().is_empty() {
            self.go(Location::parse(text, &self.cwd()));
        }
    }

    /// Complète le dernier nom avec les dossiers existants, comme un shell.
    pub fn complete_path(&self, text: String) {
        let (cwd, id) = (self.cwd(), self.id);
        glib::spawn_future_local(async move {
            let typed = text.clone();
            // Lecture à part : le dossier peut être sur un disque endormi.
            let completed =
                gio::spawn_blocking(move || pathbar::complete(&typed, &cwd)).await.ok().flatten();
            app::send(&json!({
                "type": "completed", "window": id, "typed": text, "text": completed,
            }));
        });
    }

    /// Un onglet a changé d'emplacement : la recherche en cours n'a plus d'objet.
    pub fn location_changed(&self, page: u64) {
        if page == self.current.get() {
            self.leave_search();
            self.page_changed();
        } else {
            self.touch();
        }
    }

    /// L'onglet affiché a changé.
    pub fn page_changed(&self) {
        if let Some(picker) = &self.picker {
            picker.page_changed();
        }
        self.touch();
    }

    pub fn selection_changed(&self) {
        if let (Some(picker), Some(page)) = (&self.picker, self.page()) {
            picker.fill_name(&page);
        }
        self.touch();
    }

    // ── Affichage ─────────────────────────────────────────────────────────────────────────────

    /// Demande une nouvelle description, envoyée au prochain tour.
    pub fn touch(&self) {
        if self.dirty.replace(true) {
            return;
        }
        let this = self.this.clone();
        glib::idle_add_local_full(glib::Priority::DEFAULT, move || {
            if let Some(window) = this.upgrade()
                && window.dirty.get()
            {
                window.dirty.set(false);
                let text = window.describe().to_string();
                if *window.shown.borrow() != text {
                    window.publish();
                }
            }
            glib::ControlFlow::Break
        });
    }

    pub fn publish(&self) {
        let view = self.describe();
        self.shown.replace(view.to_string());
        app::send(&view);
    }

    fn describe(&self) -> serde_json::Value {
        let Some(page) = self.page() else { return serde_json::Value::Null };
        let location = page.location();
        let tabs: Vec<_> = self
            .pages
            .borrow()
            .iter()
            .map(|p| {
                json!({
                    "id": p.id,
                    "title": p.title(),
                    "icon": p.location().icon(),
                    "tip": p.location().text(),
                })
            })
            .collect();
        let segments: Vec<_> = pathbar::segments(&location)
            .iter()
            .map(|s| json!({ "title": s.title, "icon": s.icon, "tip": s.location.text() }))
            .collect();
        json!({
            "type": "window",
            "id": self.id,
            "title": self.picker.as_ref().map_or_else(|| page.title(), |p| p.title()),
            "page": page.id,
            "tabs": tabs,
            "segments": segments,
            "address": location.text(),
            "place": location.title(),
            "selected": app::state().sidebar.selected(&location),
            "trash": location == Location::Trash && !page.is_searching(),
            "searching": self.searching.get(),
            "disabled": actions::disabled(self, &page),
            "picker": self.picker.as_ref().map(|p| p.describe(self, &page)),
        })
    }

    /// Un message chasse le précédent : une file d'attente afficherait des nouvelles périmées.
    pub fn toast(&self, text: &str) {
        self.toast_undo(text, false);
    }

    /// Message de fin d'opération, avec un bouton d'annulation.
    pub fn toast_undo(&self, text: &str, undo: bool) {
        app::send(&json!({ "type": "toast", "window": self.id, "text": text, "undo": undo }));
    }

    // ── Recherche ─────────────────────────────────────────────────────────────────────────────

    pub fn open_search(&self) {
        self.searching.set(true);
        self.touch();
    }

    /// L'interface seule sait si la barre latérale tient à côté des fichiers ou les couvre.
    pub fn toggle_sidebar(&self) {
        app::send(&json!({ "type": "toggle-sidebar", "window": self.id }));
    }

    pub fn toggle_search(&self) {
        if self.searching.get() {
            // Le champ perd le clavier quand on parcourt les résultats : on y revient d'abord.
            self.focus("search", None);
        } else {
            self.open_search();
        }
    }

    fn leave_search(&self) {
        if let Some(timer) = self.search_timer.take() {
            timer.remove();
        }
        self.searching.set(false);
        self.touch();
    }

    pub fn close_search(&self) {
        self.leave_search();
        if let Some(page) = self.page() {
            page.search(None);
        }
        self.focus("view", None);
    }

    /// Attend une pause dans la frappe avant de parcourir le disque.
    pub fn search(&self, text: &str, category: usize, date: usize, content: bool) {
        if !self.searching.get() {
            return;
        }
        let days = DATES.get(date).map_or(0, |(_, d)| *d);
        let folders = self.picker.as_ref().is_some_and(|p| p.request.directory);
        let category = match category {
            _ if folders => Category::Folders,
            i => Category::ALL.get(i).map_or(Category::Any, |(c, _)| *c),
        };
        let query = Query {
            in_content: content,
            hidden: app::state().config.borrow().show_hidden,
            category,
            since: (days > 0).then(|| glib::real_time() / 1_000_000 - days * 86_400),
            text: text.trim().to_owned(),
        };
        let empty = query.text.is_empty()
            && query.since.is_none()
            && (folders || query.category == Category::Any);
        let this = self.this.clone();
        let timer = glib::timeout_add_local_once(SEARCH_DELAY, move || {
            let Some(window) = this.upgrade() else { return };
            window.search_timer.take();
            if let Some(page) = window.page() {
                page.search((!empty).then_some(query));
            }
        });
        if let Some(old) = self.search_timer.replace(Some(timer)) {
            old.remove();
        }
    }
}
