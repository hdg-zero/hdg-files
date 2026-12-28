//! Un onglet : emplacement, historique, modèle de données et deux vues du même contenu.

mod cells;
mod columns;
mod drops;
mod input;
mod loading;

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::config::{MAX_ZOOM, SortBy, View};
use hdg_files_core::search::Query;
use hdg_files_core::{Entry, format};

use crate::app::{self, Event};
use crate::host::{Host, HostRef};
use crate::item::FileItem;
use crate::location::Location;

pub use cells::set_class;
pub use columns::kind_name;
pub use drops::{Choice, accept_drops, accept_trash, follow_drag, watch_drag};
pub use input::{VIEW_KEYS, popup};

const GRID_SIZES: [i32; 5] = [48, 64, 96, 144, 224];
const LIST_SIZES: [i32; 5] = [16, 24, 32, 48, 64];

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

pub struct Page {
    pub root: gtk::Overlay,
    stack: gtk::Stack,
    status: adw::StatusPage,
    pill: gtk::Label,
    grid: gtk::GridView,
    list: gtk::ColumnView,
    columns: columns::Columns,

    store: gio::ListStore,
    filter: gtk::CustomFilter,
    sorter: gtk::CustomSorter,
    sorted: gtk::SortListModel,
    /// Multiple, ou simple si le sélecteur n'attend qu'un élément.
    pub selection: gtk::SelectionModel,
    /// Accès direct par adresse, pour appliquer les changements surveillés.
    by_uri: RefCell<HashMap<String, FileItem>>,

    host: HostRef,
    picking: Option<Picking>,
    location: RefCell<Location>,
    back: RefCell<Vec<Visit>>,
    forward: RefCell<Vec<Visit>>,
    query: RefCell<Option<Query>>,

    load: RefCell<gio::Cancellable>,
    loading: Cell<bool>,
    /// Le clavier a été demandé avant que la vue ne soit affichée.
    focus_waiting: Cell<bool>,
    /// Dossier tout juste ouvert, que l'utilisateur n'a pas encore fait défiler.
    keep_top: Cell<bool>,
    /// Éléments à sélectionner dès qu'ils apparaissent.
    pending_select: RefCell<Vec<String>>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    /// Le dossier ne répondait pas encore quand il fallait le surveiller.
    watch_pending: Cell<bool>,
    changed: RefCell<HashSet<String>>,
    flush_scheduled: Cell<bool>,
    cells: RefCell<Vec<cells::Bound>>,
    /// Préférences déjà appliquées au tri et au filtre : les refaire sur 100 000 éléments à
    /// chaque cran de zoom figerait la vue.
    order: Cell<Order>,
    show_hidden: Cell<bool>,
    /// Vrai pendant que la sélection est modifiée par programme.
    selecting: Cell<bool>,
    /// Vrai pendant que le tri est appliqué par programme aux en-têtes de colonnes.
    syncing_sort: Cell<bool>,
}

impl Page {
    pub fn new(host: &Rc<dyn Host>, location: Location) -> Rc<Self> {
        Self::build(host, location, None)
    }

    pub fn for_picker(host: &Rc<dyn Host>, location: Location, picking: Picking) -> Rc<Self> {
        Self::build(host, location, Some(picking))
    }

    fn build(host: &Rc<dyn Host>, location: Location, picking: Option<Picking>) -> Rc<Self> {
        let store = gio::ListStore::new::<FileItem>();
        let filter = gtk::CustomFilter::new(|_| true);
        let sorter = gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal);
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let sorted = gtk::SortListModel::new(Some(filtered), Some(sorter.clone()));
        let multiple = picking.as_ref().is_none_or(|p| p.multiple);
        let selection: gtk::SelectionModel = if multiple {
            gtk::MultiSelection::new(Some(sorted.clone())).upcast()
        } else {
            gtk::SingleSelection::builder()
                .model(&sorted)
                .autoselect(false)
                .can_unselect(true)
                .build()
                .upcast()
        };

        let grid = gtk::GridView::builder()
            .css_classes(["files-grid", "view"])
            .enable_rubberband(multiple)
            .max_columns(40)
            .vexpand(true)
            .build();
        let list = gtk::ColumnView::builder()
            .css_classes(["files-list", "data-table", "view"])
            .enable_rubberband(multiple)
            .show_row_separators(false)
            .vexpand(true)
            .build();
        grid.update_property(&[gtk::accessible::Property::Label("Contenu du dossier")]);
        list.update_property(&[gtk::accessible::Property::Label("Contenu du dossier")]);

        let status = adw::StatusPage::new();
        let spinner = gtk::Spinner::builder()
            .spinning(true)
            .width_request(32)
            .height_request(32)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        let stack = gtk::Stack::new();
        for (name, child) in
            [("grid", grid.upcast_ref::<gtk::Widget>()), ("list", list.upcast_ref())]
        {
            let scroll = gtk::ScrolledWindow::builder().child(child).build();
            stack.add_named(&scroll, Some(name));
        }
        stack.add_named(&status, Some("status"));
        stack.add_named(&spinner, Some("loading"));

        let pill = gtk::Label::builder()
            .css_classes(["status-pill", "numeric"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .can_target(false)
            .visible(false)
            .build();
        let config = app::state().config.borrow().clone();
        let root = gtk::Overlay::builder().child(&stack).build();
        root.add_overlay(&pill);

        let page = Rc::new(Self {
            root,
            stack,
            status,
            pill,
            columns: columns::Columns::new(&list),
            grid,
            list,
            store,
            filter,
            sorter,
            sorted,
            selection,
            by_uri: RefCell::default(),
            host: HostRef::new(host),
            picking,
            location: RefCell::new(location.clone()),
            back: RefCell::default(),
            forward: RefCell::default(),
            query: RefCell::default(),
            load: RefCell::new(gio::Cancellable::new()),
            loading: Cell::new(false),
            focus_waiting: Cell::new(false),
            keep_top: Cell::new(false),
            pending_select: RefCell::default(),
            monitors: RefCell::default(),
            watch_pending: Cell::new(false),
            changed: RefCell::default(),
            flush_scheduled: Cell::new(false),
            cells: RefCell::default(),
            order: Cell::new((config.sort_by, config.sort_descending, config.folders_first)),
            show_hidden: Cell::new(config.show_hidden),
            selecting: Cell::new(false),
            syncing_sort: Cell::new(false),
        });
        page.connect();
        page.apply_config();
        app::state().pages.borrow_mut().push(Rc::clone(&page));
        page.show(location, Vec::new());
        page
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.filter.set_filter_func(glib::clone!(
            #[strong]
            weak,
            move |object| {
                let (Some(item), Some(page)) = (object.downcast_ref::<FileItem>(), weak.upgrade())
                else {
                    return false;
                };
                // La recherche a déjà écarté les fichiers cachés si besoin.
                let visible =
                    page.show_hidden.get() || !item.with(|e| e.hidden) || page.is_searching();
                visible && page.picking.as_ref().is_none_or(|p| item.with(&p.shows))
            }
        ));
        let page = weak.clone();
        self.sorter.set_sort_func(move |a, b| {
            let (Some(a), Some(b)) = (a.downcast_ref::<FileItem>(), b.downcast_ref::<FileItem>())
            else {
                return gtk::Ordering::Equal;
            };
            let Some(page) = page.upgrade() else { return gtk::Ordering::Equal };
            a.with(|a| b.with(|b| compare(a, b, page.order.get()))).into()
        });
        self.selection.connect_selection_changed(glib::clone!(
            #[strong]
            weak,
            move |_, _, _| {
                if let Some(page) = weak.upgrade() {
                    page.selection_changed();
                }
            }
        ));
        let weak = Rc::downgrade(self);
        self.sorted.connect_pending_notify(move |sorted| {
            if sorted.pending() == 0
                && let Some(page) = weak.upgrade()
                && !page.loading.get()
            {
                page.settle();
            }
        });
        let weak = Rc::downgrade(self);
        self.sorted.connect_items_changed(move |_, _, _, _| {
            if let Some(page) = weak.upgrade() {
                page.update_visible_child();
                page.update_pill();
            }
        });
        self.setup_factories();
        self.setup_input();
    }

    pub fn close(&self) {
        self.load.borrow().cancel();
        self.monitors.borrow_mut().clear();
        app::state().pages.borrow_mut().retain(|p| !std::ptr::eq(&**p, self));
    }

    pub fn host(&self) -> Option<Rc<dyn Host>> {
        self.host.get()
    }

    pub fn set_host(&self, host: &Rc<dyn Host>) {
        self.host.set(host);
    }

    fn is_picker(&self) -> bool {
        self.picking.is_some()
    }

    /// Le sélecteur propose d'autres types de fichiers.
    pub fn refilter(&self) {
        self.filter.changed(gtk::FilterChange::Different);
        self.update_visible_child();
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

    fn visit(&self) -> Visit {
        Visit {
            location: self.location(),
            selected: self.selected().iter().map(|e| e.file.clone()).collect(),
        }
    }

    pub fn go(self: &Rc<Self>, location: Location) {
        self.go_and_select(location, Vec::new());
    }

    pub fn go_and_select(self: &Rc<Self>, location: Location, select: Vec<gio::File>) {
        if self.location() != location {
            self.back.borrow_mut().push(self.visit());
            self.forward.borrow_mut().clear();
        }
        self.show(location, select);
    }

    pub fn go_back(self: &Rc<Self>) {
        let previous = self.back.borrow_mut().pop();
        if let Some(previous) = previous {
            let left = self.location();
            self.forward.borrow_mut().push(self.visit());
            // Revenir au parent sélectionne le dossier que l'on quitte.
            let select = match (previous.selected.is_empty(), left.folder()) {
                (true, Some(folder)) => vec![folder.clone()],
                _ => previous.selected,
            };
            self.show(previous.location, select);
        }
    }

    pub fn go_forward(self: &Rc<Self>) {
        let next = self.forward.borrow_mut().pop();
        if let Some(next) = next {
            self.back.borrow_mut().push(self.visit());
            self.show(next.location, next.selected);
        }
    }

    pub fn go_up(self: &Rc<Self>) {
        let location = self.location();
        if let Some(parent) = location.parent() {
            let from = location.folder().cloned().into_iter().collect();
            self.go_and_select(Location::Folder(parent), from);
        }
    }

    /// Quitte `root` s'il contient le dossier affiché : le volume vient d'être retiré.
    pub fn leave(self: &Rc<Self>, root: &gio::File) {
        let inside =
            self.location.borrow().folder().is_some_and(|f| f.equal(root) || f.has_prefix(root));
        if inside {
            self.show(Location::home(), Vec::new());
        }
    }

    // ── Sélection ─────────────────────────────────────────────────────────────────────────────

    fn item_at(&self, position: u32) -> Option<FileItem> {
        self.selection.item(position)?.downcast().ok()
    }

    pub fn selected_items(&self) -> Vec<FileItem> {
        let bits = self.selection.selection();
        // Un dossier de 100 000 éléments sans sélection ne doit rien coûter.
        (0..bits.size()).filter_map(|i| self.item_at(bits.nth(i as u32))).collect()
    }

    pub fn selected(&self) -> Vec<Entry> {
        self.selected_items().iter().map(FileItem::entry).collect()
    }

    pub fn selected_files(&self) -> Vec<gio::File> {
        self.selected_items().iter().map(FileItem::file).collect()
    }

    /// Noms présents dans le dossier, pour prévenir les doublons.
    pub fn names(&self) -> HashSet<String> {
        self.by_uri.borrow().values().map(|i| i.with(|e| e.name.clone())).collect()
    }

    fn position_of(&self, item: &FileItem) -> Option<u32> {
        (0..self.selection.n_items()).find(|i| self.item_at(*i).as_ref() == Some(item))
    }

    fn select_only(&self, position: u32) {
        self.selection.select_item(position, true);
    }

    /// Sélectionne les éléments attendus déjà présents, et amène le premier à l'écran.
    fn apply_pending_select(&self) {
        let wanted = self.pending_select.borrow().clone();
        if wanted.is_empty() {
            return;
        }
        let items: Vec<FileItem> = {
            let by_uri = self.by_uri.borrow();
            wanted.iter().filter_map(|uri| by_uri.get(uri).cloned()).collect()
        };
        if items.is_empty() {
            return;
        }
        let set: HashSet<&FileItem> = items.iter().collect();
        let positions: Vec<u32> = (0..self.selection.n_items())
            .filter(|i| self.item_at(*i).is_some_and(|item| set.contains(&item)))
            .collect();
        let Some(&first) = positions.first() else { return };
        let chosen = gtk::Bitset::new_empty();
        for position in &positions {
            chosen.add(*position);
        }
        self.selecting.set(true);
        if self.selection.is::<gtk::SingleSelection>() {
            self.select_only(first);
        } else {
            let all = gtk::Bitset::new_range(0, self.selection.n_items());
            self.selection.set_selection(&chosen, &all);
        }
        self.scroll_to(first);
        self.selecting.set(false);
        if positions.len() == wanted.len() {
            self.pending_select.borrow_mut().clear();
        }
    }

    /// Place la vue une fois le contenu lu et trié : sur la sélection attendue, sinon en haut.
    /// Les lots insérés avant l'élément ancré auraient sinon fait descendre la vue.
    fn settle(&self) {
        if self.sorted.pending() > 0 {
            return;
        }
        let top = self.keep_top.take() && self.pending_select.borrow().is_empty();
        if top && self.sorted.n_items() > 0 {
            match app::state().config.borrow().view {
                View::Grid => self.grid.scroll_to(0, gtk::ListScrollFlags::NONE, None),
                View::List => self.list.scroll_to(0, None, gtk::ListScrollFlags::NONE, None),
            }
        }
        self.apply_pending_select();
    }

    fn scroll_to(&self, position: u32) {
        let flags = gtk::ListScrollFlags::FOCUS;
        match app::state().config.borrow().view {
            View::Grid => self.grid.scroll_to(position, flags, None),
            View::List => self.list.scroll_to(position, None, flags, None),
        }
    }

    pub fn set_narrow(&self, narrow: bool) {
        self.columns.set_narrow(narrow);
    }

    pub fn select_all(&self) {
        self.selection.select_all();
    }

    pub fn invert_selection(&self) {
        let count = self.selection.n_items();
        let mask = gtk::Bitset::new_range(0, count);
        let selected = gtk::Bitset::new_range(0, count);
        selected.subtract(&self.selection.selection());
        self.selection.set_selection(&selected, &mask);
    }

    /// Déplace la sélection d'un élément, pour l'aperçu.
    pub fn select_neighbour(&self, offset: i32) -> Option<Entry> {
        let current = self.selection.selection();
        let position = if current.is_empty() { 0 } else { current.minimum() };
        let next = position.checked_add_signed(offset)?;
        let item = self.item_at(next)?;
        self.select_only(next);
        self.scroll_to(next);
        Some(item.entry())
    }

    fn selection_changed(&self) {
        // L'utilisateur a choisi autre chose : un élément attendu qui arriverait plus tard ne
        // doit pas lui reprendre la sélection.
        if !self.selecting.get() && !self.loading.get() {
            self.pending_select.borrow_mut().clear();
        }
        self.update_pill();
        if let Some(host) = self.host() {
            host.selection_changed();
        }
    }

    fn update_pill(&self) {
        let items = self.selected_items();
        let text = match &items[..] {
            [] if self.is_searching() && self.sorted.n_items() > 0 => {
                format::count(u64::from(self.sorted.n_items()), "résultat", "résultats")
            }
            [] => String::new(),
            [one] => one.with(|e| {
                if e.is_dir() {
                    match one.children() {
                        Some(n) => {
                            format!("« {} », {}", e.name, format::count(n, "élément", "éléments"))
                        }
                        None => format!("« {} » sélectionné", e.name),
                    }
                } else {
                    format!("« {} », {}", e.name, format::size(e.size))
                }
            }),
            many => {
                let bytes = many.iter().map(|i| i.with(|e| e.size)).sum();
                format!(
                    "{} sélectionnés, {}",
                    format::count(many.len() as u64, "élément", "éléments"),
                    format::size(bytes)
                )
            }
        };
        self.pill.set_visible(!text.is_empty());
        self.pill.set_label(&text);
    }

    // ── Affichage ─────────────────────────────────────────────────────────────────────────────

    pub fn focus(&self) {
        let view: &gtk::Widget = match app::state().config.borrow().view {
            View::Grid => self.grid.upcast_ref(),
            View::List => self.list.upcast_ref(),
        };
        view.grab_focus();
        self.focus_waiting.set(!view.is_mapped());
    }

    pub fn on_event(self: &Rc<Self>, event: &Event) {
        match event {
            Event::Config => self.apply_config(),
            Event::Clipboard => self.refresh_cells(),
            Event::Places => {
                self.refresh_cells();
                if matches!(*self.location.borrow(), Location::Trash | Location::Starred) {
                    self.reload();
                }
            }
            Event::Files { changed, select } => self.files_changed(changed, select),
            Event::Undo | Event::Jobs | Event::TrashIcon => {}
        }
    }

    fn apply_config(self: &Rc<Self>) {
        let state = app::state();
        let config = state.config.borrow().clone();
        // Une seule vue est reliée au modèle : l'autre ne crée aucune cellule.
        let none = None::<&gtk::SelectionModel>;
        let model = Some(&self.selection);
        match config.view {
            View::Grid => {
                self.list.set_model(none);
                if self.grid.model().is_none() {
                    self.grid.set_model(model);
                }
            }
            View::List => {
                self.grid.set_model(none);
                if self.list.model().is_none() {
                    self.list.set_model(model);
                }
            }
        }
        self.grid.set_single_click_activate(config.single_click);
        self.list.set_single_click_activate(config.single_click);
        if self.show_hidden.replace(config.show_hidden) != config.show_hidden {
            self.filter.changed(if config.show_hidden {
                gtk::FilterChange::LessStrict
            } else {
                gtk::FilterChange::MoreStrict
            });
        }
        let order = (config.sort_by, config.sort_descending, config.folders_first);
        if self.order.replace(order) != order {
            self.sorter.changed(gtk::SorterChange::Different);
        }
        self.syncing_sort.set(true);
        self.columns.show_sort(&self.list, config.sort_by, config.sort_descending);
        self.syncing_sort.set(false);
        self.refresh_cells();
        self.update_visible_child();
    }

    fn icon_size(&self) -> i32 {
        let state = app::state();
        let config = state.config.borrow();
        match config.view {
            View::Grid => GRID_SIZES[config.grid_zoom as usize],
            View::List => LIST_SIZES[config.list_zoom as usize],
        }
    }

    fn update_visible_child(&self) {
        let view = match app::state().config.borrow().view {
            View::Grid => "grid",
            View::List => "list",
        };
        if self.sorted.n_items() > 0 {
            self.stack.set_visible_child_name(view);
        } else if self.loading.get() {
            // « loading » n'est montré qu'après un délai, voir loading.rs.
        } else {
            self.show_empty();
        }
    }

    fn show_empty(&self) {
        let (icon, title, text) = if self.is_searching() {
            (
                "system-search-symbolic",
                "Aucun résultat",
                "Essayez un autre nom ou élargissez les filtres.",
            )
        } else {
            match &*self.location.borrow() {
                Location::Trash => ("user-trash-symbolic", "La corbeille est vide", ""),
                Location::Recent => ("document-open-recent-symbolic", "Aucun fichier récent", ""),
                Location::Starred => (
                    "starred-symbolic",
                    "Aucun favori",
                    "Ajoutez un élément aux favoris depuis son menu contextuel.",
                ),
                _ if self.is_picker() && self.store.n_items() > 0 => (
                    "folder-symbolic",
                    "Rien à proposer ici",
                    "Les éléments d'un autre type et les fichiers cachés ne sont pas affichés.",
                ),
                Location::Folder(_) if self.store.n_items() > 0 => (
                    "folder-symbolic",
                    "Aucun élément visible",
                    "Ce dossier ne contient que des fichiers cachés (Ctrl+H pour les afficher).",
                ),
                Location::Folder(_) => ("folder-symbolic", "Ce dossier est vide", ""),
            }
        };
        self.show_status(icon, title, text, None);
    }

    fn show_status(&self, icon: &str, title: &str, text: &str, action: Option<&gtk::Button>) {
        self.status.set_icon_name(Some(icon));
        self.status.set_title(title);
        self.status.set_description(Some(&glib::markup_escape_text(text)));
        self.status.set_child(action);
        self.stack.set_visible_child_name("status");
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
