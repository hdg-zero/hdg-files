//! Un onglet : emplacement, historique, contenu trié et sélection.
//!
//! L'interface n'en connaît que les lignes à l'écran. Un dossier de 100 000 éléments ne lui coûte
//! pas plus qu'un petit.

mod loading;
mod rows;
mod select;

pub use rows::describe_icon;

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gio::prelude::*;
use hdg_files_core::config::{MAX_ZOOM, SortBy, View};
use hdg_files_core::search::Query;
use hdg_files_core::{Entry, Kind};
use serde_json::json;

use crate::app::{self, Event};
use crate::location::Location;
use crate::thumbs::Thumb;
use crate::window::Window;

pub const GRID_SIZES: [i32; 5] = [48, 64, 96, 144, 224];
pub const LIST_SIZES: [i32; 5] = [16, 24, 32, 48, 64];

/// Position dans l'historique, avec ce qui était sélectionné.
#[derive(Clone)]
struct Visit {
    location: Location,
    selected: Vec<gio::File>,
}

/// Ce que le sélecteur de fichiers change à une page.
pub struct Picking {
    pub multiple: bool,
    /// Éléments proposés ; les autres sont masqués.
    pub shows: Box<dyn Fn(&Entry) -> bool>,
}

/// Ordre d'affichage : critère, sens, dossiers d'abord.
type Order = (SortBy, bool, bool);

struct Item {
    entry: Entry,
    uri: String,
    /// Nombre d'éléments d'un dossier, demandé quand il devient visible.
    children: Option<u64>,
    counted: bool,
    thumb: Thumb,
    selected: bool,
    /// Retiré du dossier. Sa place reste, pour ne pas décaler les autres.
    gone: bool,
}

/// Éléments du dossier et leur ordre d'affichage.
#[derive(Default)]
struct Model {
    items: Vec<Item>,
    by_uri: HashMap<String, usize>,
    /// Rangs dans `items`, dans l'ordre affiché.
    shown: Vec<usize>,
    /// Élément qui a le clavier, et point de départ d'une sélection étendue.
    cursor: Option<usize>,
    anchor: Option<usize>,
    /// Sélection au début d'un tracé au rectangle.
    band: HashSet<usize>,
    selected: usize,
}

/// Ce qu'affiche la page à la place des fichiers.
#[derive(Debug, Clone, PartialEq)]
enum Status {
    List,
    Loading,
    Error(String),
}

pub struct Page {
    pub id: u64,
    this: Weak<Self>,
    window: RefCell<Weak<Window>>,
    picking: Option<Picking>,
    location: RefCell<Location>,
    back: RefCell<Vec<Visit>>,
    forward: RefCell<Vec<Visit>>,
    query: RefCell<Option<Query>>,

    model: RefCell<Model>,
    status: RefCell<Status>,
    /// Lignes demandées par l'interface.
    range: Cell<(usize, usize)>,
    /// Change quand la vue doit repartir d'en haut.
    visit: Cell<u64>,
    /// L'élément courant doit être amené à l'écran.
    reveal: Cell<bool>,
    /// Demande envoyée, tant que l'interface n'a pas dit ce qu'elle affiche.
    revealed: Cell<bool>,
    rows_pending: Cell<bool>,
    refresh_pending: Cell<bool>,
    /// Durée du dernier tri : les suivants s'espacent d'autant dans un très grand dossier.
    refresh_time: Cell<Duration>,

    load: RefCell<gio::Cancellable>,
    loading: Cell<bool>,
    /// Éléments à sélectionner dès qu'ils apparaissent.
    pending_select: RefCell<Vec<String>>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    /// Le dossier ne répondait pas encore quand il fallait le surveiller.
    watch_pending: Cell<bool>,
    changed: RefCell<HashSet<String>>,
    flush_scheduled: Cell<bool>,
    /// Préférences déjà appliquées au tri et au filtre : les refaire sur 100 000 éléments à chaque
    /// cran de zoom serait du temps perdu.
    order: Cell<Order>,
    show_hidden: Cell<bool>,
}

impl Page {
    pub fn new(location: Location, picking: Option<Picking>) -> Rc<Self> {
        let state = app::state();
        let config = state.config.borrow().clone();
        let id = app::new_id();
        let page = Rc::new_cyclic(|this| Self {
            id,
            this: this.clone(),
            window: RefCell::default(),
            picking,
            location: RefCell::new(location.clone()),
            back: RefCell::default(),
            forward: RefCell::default(),
            query: RefCell::default(),
            model: RefCell::default(),
            status: RefCell::new(Status::List),
            range: Cell::new((0, 120)),
            visit: Cell::new(0),
            reveal: Cell::new(false),
            revealed: Cell::new(false),
            rows_pending: Cell::new(false),
            refresh_pending: Cell::new(false),
            refresh_time: Cell::default(),
            load: RefCell::new(gio::Cancellable::new()),
            loading: Cell::new(false),
            pending_select: RefCell::default(),
            monitors: RefCell::default(),
            watch_pending: Cell::new(false),
            changed: RefCell::default(),
            flush_scheduled: Cell::new(false),
            order: Cell::new((config.sort_by, config.sort_descending, config.folders_first)),
            show_hidden: Cell::new(config.show_hidden),
        });
        page.show(location, Vec::new());
        page
    }

    pub fn close(&self) {
        self.load.borrow().cancel();
        self.monitors.borrow_mut().clear();
        app::state().thumbs.keep(self.id, &HashSet::new());
    }

    pub fn window(&self) -> Option<Rc<Window>> {
        self.window.borrow().upgrade()
    }

    pub fn set_window(&self, window: &Weak<Window>) {
        self.window.replace(window.clone());
    }

    fn is_picker(&self) -> bool {
        self.picking.is_some()
    }

    fn is_multiple(&self) -> bool {
        self.picking.as_ref().is_none_or(|p| p.multiple)
    }

    /// L'interface n'affiche que l'onglet courant : décrire les autres serait du travail perdu.
    fn is_shown(&self) -> bool {
        self.window().is_some_and(|w| w.is_current(self.id))
    }

    /// Le sélecteur propose d'autres types de fichiers.
    pub fn refilter(&self) {
        self.arrange();
        self.publish_all();
    }

    // ── Emplacement et historique ─────────────────────────────────────────────────────────────

    pub fn location(&self) -> Location {
        self.location.borrow().clone()
    }

    pub fn title(&self) -> String {
        match &*self.query.borrow() {
            Some(query) if !query.text.is_empty() => format!("Recherche : {}", query.text),
            _ => self.location.borrow().title(),
        }
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.borrow().is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.borrow().is_empty()
    }

    fn here(&self) -> Visit {
        Visit { location: self.location(), selected: self.selected_files() }
    }

    pub fn go(&self, location: Location) {
        self.go_and_select(location, Vec::new());
    }

    pub fn go_and_select(&self, location: Location, select: Vec<gio::File>) {
        if self.location() != location {
            self.back.borrow_mut().push(self.here());
            self.forward.borrow_mut().clear();
        }
        self.show(location, select);
    }

    pub fn go_back(&self) {
        let previous = self.back.borrow_mut().pop();
        if let Some(previous) = previous {
            let left = self.location();
            self.forward.borrow_mut().push(self.here());
            // Revenir au parent sélectionne le dossier que l'on quitte.
            let select = match (previous.selected.is_empty(), left.folder()) {
                (true, Some(folder)) => vec![folder.clone()],
                _ => previous.selected,
            };
            self.show(previous.location, select);
        }
    }

    pub fn go_forward(&self) {
        let next = self.forward.borrow_mut().pop();
        if let Some(next) = next {
            self.back.borrow_mut().push(self.here());
            self.show(next.location, next.selected);
        }
    }

    pub fn go_up(&self) {
        let location = self.location();
        if let Some(parent) = location.parent() {
            let from = location.folder().cloned().into_iter().collect();
            self.go_and_select(Location::Folder(parent), from);
        }
    }

    /// Quitte `root` s'il contient le dossier affiché : le volume vient d'être retiré.
    pub fn leave(&self, root: &gio::File) {
        let inside =
            self.location.borrow().folder().is_some_and(|f| f.equal(root) || f.has_prefix(root));
        if inside {
            self.show(Location::home(), Vec::new());
        }
    }

    // ── Contenu ───────────────────────────────────────────────────────────────────────────────

    /// Nombre d'éléments affichés.
    pub fn count(&self) -> usize {
        self.model.borrow().shown.len()
    }

    /// Noms présents dans le dossier, pour prévenir les doublons.
    pub fn names(&self) -> HashSet<String> {
        let model = self.model.borrow();
        model.items.iter().filter(|i| !i.gone).map(|i| i.entry.name.clone()).collect()
    }

    pub fn entry_at(&self, index: usize) -> Option<Entry> {
        let model = self.model.borrow();
        model.shown.get(index).map(|i| model.items[*i].entry.clone())
    }

    /// Refait la liste affichée : filtre, puis tri.
    fn arrange(&self) {
        let mut model = self.model.borrow_mut();
        let model = &mut *model;
        let rank = model.cursor.and_then(|c| model.shown.iter().position(|i| *i == c));
        // La recherche a déjà écarté les fichiers cachés si besoin.
        let all = self.show_hidden.get() || self.is_searching();
        let visible = |item: &Item| {
            !item.gone
                && (all || !item.entry.hidden)
                && self.picking.as_ref().is_none_or(|p| (p.shows)(&item.entry))
        };
        model.shown.clear();
        for (index, item) in model.items.iter_mut().enumerate() {
            if visible(&*item) {
                model.shown.push(index);
            } else if item.selected {
                item.selected = false;
                model.selected -= 1;
            }
        }
        let (items, order) = (&model.items, self.order.get());
        model.shown.sort_unstable_by(|a, b| {
            compare(&items[*a].entry, &items[*b].entry, order).then(a.cmp(b))
        });
        let seen = |i: &usize| !items[*i].gone && visible(&items[*i]);
        model.cursor = model.cursor.filter(seen);
        model.anchor = model.anchor.filter(seen);
        // L'élément courant a disparu : le clavier reste à sa hauteur dans la liste.
        if let (None, Some(rank)) = (model.cursor, rank) {
            model.cursor = model.shown.get(rank).or_else(|| model.shown.last()).copied();
        }
    }

    pub fn on_event(&self, event: &Event) {
        match event {
            Event::Config => self.apply_config(),
            Event::Clipboard => self.publish_rows_soon(),
            Event::Places => {
                self.publish_rows_soon();
                if matches!(*self.location.borrow(), Location::Trash | Location::Starred) {
                    self.reload();
                }
            }
            Event::Files { changed, select } => self.files_changed(changed, select),
            Event::Undo | Event::Jobs | Event::TrashIcon => {}
        }
    }

    fn apply_config(&self) {
        let state = app::state();
        let config = state.config.borrow().clone();
        let order = (config.sort_by, config.sort_descending, config.folders_first);
        let hidden = self.show_hidden.replace(config.show_hidden) != config.show_hidden;
        let sorted = self.order.replace(order) != order;
        if hidden || sorted {
            self.arrange();
            self.reveal.set(self.model.borrow().selected > 0);
        }
        self.publish_all();
    }

    fn set_status(&self, status: Status) {
        self.status.replace(status);
        self.publish();
    }

    /// Ce qui remplace une liste vide : pictogramme, titre et explication.
    fn empty_text(&self) -> (&'static str, &'static str, &'static str) {
        if self.is_searching() {
            return ("search", "Aucun résultat", "Essayez un autre nom ou élargissez les filtres.");
        }
        let holds = self.model.borrow().items.iter().any(|i| !i.gone);
        match &*self.location.borrow() {
            Location::Trash => ("trash", "La corbeille est vide", ""),
            Location::Recent => ("recent", "Aucun fichier récent", ""),
            Location::Starred => (
                "star",
                "Aucun favori",
                "Ajoutez un élément aux favoris depuis son menu contextuel.",
            ),
            _ if self.is_picker() && holds => (
                "folder",
                "Rien à proposer ici",
                "Les éléments d'un autre type et les fichiers cachés ne sont pas affichés.",
            ),
            Location::Folder(_) if holds => (
                "folder",
                "Aucun élément visible",
                "Ce dossier ne contient que des fichiers cachés (Ctrl+H pour les afficher).",
            ),
            Location::Folder(_) => ("folder", "Ce dossier est vide", ""),
        }
    }

    /// Décrit la page, sans ses lignes.
    fn publish(&self) {
        if !self.is_shown() {
            return;
        }
        let count = self.count();
        let status = self.status.borrow().clone();
        let trash = *self.location.borrow() == Location::Trash && !self.is_searching();
        let mixed = self.is_searching() || !matches!(*self.location.borrow(), Location::Folder(_));
        let (view, (icon, title, text)) = match &status {
            Status::Loading if count == 0 => ("loading", ("", "", "")),
            Status::Error(error) => {
                ("error", ("error", "Impossible d'afficher ce dossier", error.as_str()))
            }
            _ if count > 0 => ("list", ("", "", "")),
            // Rien n'est encore lu : pas de « dossier vide » qui clignote.
            _ if self.loading.get() => ("blank", ("", "", "")),
            _ => ("empty", self.empty_text()),
        };
        app::send(&json!({
            "type": "page",
            "id": self.id,
            "visit": self.visit.get(),
            "count": count,
            "view": view,
            "icon": icon,
            "title": title,
            "text": text,
            "mixed": mixed,
            "place": if trash { "Emplacement d'origine" } else { "Emplacement" },
            "modified": if trash { "Supprimé" } else { "Modifié" },
            "multiple": self.is_multiple(),
        }));
    }

    pub fn publish_all(&self) {
        self.publish();
        self.publish_rows();
        self.publish_marks();
    }
}

pub fn zoom(step: i32) {
    app::state().update_config(|config| {
        let zoom = match config.view {
            View::Grid => &mut config.grid_zoom,
            View::List => &mut config.list_zoom,
        };
        *zoom = match step {
            0 => 2,
            step => zoom.saturating_add_signed(step.signum() as i8).min(MAX_ZOOM),
        };
    });
}

pub fn kind_name(entry: &Entry) -> String {
    match entry.kind {
        Kind::Directory => "Dossier".into(),
        Kind::BrokenLink => "Lien cassé".into(),
        Kind::Special => "Fichier spécial".into(),
        Kind::Mountable => "Emplacement réseau".into(),
        Kind::File => gio::content_type_get_description(&entry.content_type).into(),
    }
}

fn compare(a: &Entry, b: &Entry, (by, descending, folders_first): Order) -> Ordering {
    if folders_first && a.is_dir() != b.is_dir() {
        return b.is_dir().cmp(&a.is_dir());
    }
    let order = match by {
        SortBy::Name => Ordering::Equal,
        SortBy::Modified => time(a).cmp(&time(b)),
        SortBy::Size => a.size.cmp(&b.size),
        SortBy::Type => a.content_type.cmp(&b.content_type),
    }
    // À égalité, l'ordre des noms rend le tri stable d'un affichage à l'autre.
    .then_with(|| a.sort_key.cmp(&b.sort_key));
    if descending { order.reverse() } else { order }
}

/// Dans la corbeille, la date utile est celle de la suppression.
fn time(entry: &Entry) -> i64 {
    entry.trash.as_ref().map_or(entry.modified, |t| t.deleted_at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hdg_files_core::Kind;

    fn entry(name: &str, kind: Kind, size: u64) -> Entry {
        Entry {
            file: gio::File::for_path(format!("/{name}")),
            name: name.into(),
            sort_key: hdg_files_core::listing::sort_key(name),
            kind,
            content_type: String::new(),
            size,
            modified: 0,
            hidden: false,
            symlink_target: None,
            is_symlink: false,
            can_write: true,
            target_uri: None,
            trash: None,
            details: None,
        }
    }

    #[test]
    fn folders_stay_first_in_both_directions() {
        let dir = entry("z", Kind::Directory, 0);
        let small = entry("a", Kind::File, 1);
        let big = entry("b", Kind::File, 9);
        for descending in [false, true] {
            assert_eq!(compare(&dir, &small, (SortBy::Size, descending, true)), Ordering::Less);
        }
        assert_eq!(compare(&small, &big, (SortBy::Size, true, true)), Ordering::Greater);
        assert_eq!(compare(&dir, &small, (SortBy::Name, false, false)), Ordering::Greater);
    }
}
