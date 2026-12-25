//! Fenêtre : barre latérale, barre d'outils, recherche et onglets.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::config::View;
use hdg_files_core::search::{Category, Query};

use crate::app::{self, Event};
use crate::host::Host;
use crate::location::Location;
use crate::page::Page;
use crate::pathbar::PathBar;
use crate::sidebar::Sidebar;
use crate::{actions, menus};

const SEARCH_DELAY: Duration = Duration::from_millis(180);
/// Onglets fermés que l'on peut rouvrir.
const MAX_CLOSED: usize = 20;

pub struct Window {
    pub widget: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    last_toast: RefCell<Option<adw::Toast>>,
    split: adw::OverlaySplitView,
    tabs: adw::TabView,
    pages: RefCell<Vec<(adw::TabPage, Rc<Page>)>>,
    closed: RefCell<Vec<Location>>,
    path_bar: Rc<PathBar>,
    sidebar: Rc<Sidebar>,
    title: gtk::Stack,
    menu_button: gtk::MenuButton,
    view_button: adw::SplitButton,
    trash_bar: gtk::Revealer,

    search_toggle: gtk::ToggleButton,
    search_entry: gtk::SearchEntry,
    search_content: gtk::Switch,
    search_category: gtk::DropDown,
    search_date: gtk::DropDown,
    search_timer: RefCell<Option<glib::SourceId>>,
    /// Vrai pendant que l'état de la recherche est recopié depuis l'onglet affiché.
    syncing: Cell<bool>,
    pub actions: gio::SimpleActionGroup,
}

const DATES: [(&str, i64); 5] = [
    ("Toutes les dates", 0),
    ("Dernières 24 heures", 1),
    ("7 derniers jours", 7),
    ("30 derniers jours", 30),
    ("12 derniers mois", 365),
];

fn icon_button(icon: &str, tooltip: &str, action: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .action_name(action)
        .focus_on_click(false)
        .build()
}

impl Window {
    pub fn open(location: Location, select: &[gio::File]) -> Rc<Self> {
        let window = Self::empty();
        let page = window.add_tab(location.clone(), true);
        if !select.is_empty() {
            page.go_and_select(location, select.to_vec());
        }
        window.widget.present();
        window
    }

    /// Fenêtre sans onglet, pour en recevoir un d'une autre fenêtre.
    fn empty() -> Rc<Self> {
        let state = app::state();
        let config = state.config.borrow().clone();

        let path_bar = PathBar::new();
        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text("Rechercher dans ce dossier")
            .hexpand(true)
            .search_delay(0)
            .build();
        search_entry.set_width_chars(6);
        let labels: Vec<&str> = Category::ALL.iter().map(|(_, l)| *l).collect();
        let search_category = gtk::DropDown::from_strings(&labels);
        let labels: Vec<&str> = DATES.iter().map(|(l, _)| *l).collect();
        let search_date = gtk::DropDown::from_strings(&labels);
        let search_content = gtk::Switch::builder().valign(gtk::Align::Center).build();
        let filter = filter_button(&search_category, &search_date, &search_content);
        let search_box = gtk::Box::builder().css_classes(["linked"]).hexpand(true).build();
        search_box.append(&search_entry);
        search_box.append(&filter);

        let title = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(120)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        title.add_named(&path_bar.widget, Some("path"));
        title.add_named(&search_box, Some("search"));

        let menu_button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text("Menu principal")
            .primary(true)
            .build();
        let sidebar = Sidebar::new();
        let sidebar_header =
            adw::HeaderBar::builder().title_widget(&adw::WindowTitle::new("Fichiers", "")).build();
        sidebar_header.pack_end(&menu_button);
        let sidebar_view = adw::ToolbarView::builder().content(&sidebar.widget).build();
        sidebar_view.add_top_bar(&sidebar_header);
        sidebar_view.add_bottom_bar(&sidebar.jobs);

        let search_toggle = gtk::ToggleButton::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text("Rechercher (Ctrl+F)")
            .focus_on_click(false)
            .build();
        let view_button = adw::SplitButton::builder()
            .menu_model(&menus::view())
            .action_name("win.toggle-view")
            .dropdown_tooltip("Tri et affichage")
            .build();
        let show_sidebar = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Barre latérale (F9)")
            .focus_on_click(false)
            .build();
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        header.set_centering_policy(adw::CenteringPolicy::Loose);
        header.pack_start(&show_sidebar);
        header.pack_start(&icon_button(
            "go-previous-symbolic",
            "Précédent (Alt+Gauche)",
            "win.go-back",
        ));
        let forward = icon_button("go-next-symbolic", "Suivant (Alt+Droite)", "win.go-forward");
        header.pack_start(&forward);
        header.pack_end(&view_button);
        header.pack_end(&search_toggle);

        let tabs = adw::TabView::new();
        let tab_bar = adw::TabBar::builder().view(&tabs).build();
        let trash_bar = trash_bar();
        let content = adw::ToolbarView::builder().content(&tabs).build();
        content.add_top_bar(&header);
        content.add_top_bar(&tab_bar);
        content.add_top_bar(&trash_bar);

        let split = adw::OverlaySplitView::builder()
            .sidebar(&sidebar_view)
            .content(&content)
            .min_sidebar_width(190.0)
            .max_sidebar_width(270.0)
            .sidebar_width_fraction(0.21)
            .show_sidebar(config.show_sidebar)
            .build();
        split
            .bind_property("show-sidebar", &show_sidebar, "active")
            .sync_create()
            .bidirectional()
            .build();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&split));

        let widget = adw::ApplicationWindow::builder()
            .title("Fichiers")
            .content(&toasts)
            .default_width(config.window_width)
            .default_height(config.window_height)
            .maximized(config.maximized)
            .width_request(360)
            .height_request(294)
            .build();
        widget.set_application(state.app.as_ref());
        // Tuile étroite dans Hyprland : la barre latérale passe par-dessus le contenu.
        // Une seule règle s'applique à la fois : la plus étroite reprend donc les autres.
        for (width, tiny) in [(682.0, false), (480.0, true)] {
            let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                width,
                adw::LengthUnit::Sp,
            ));
            narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
            narrow.add_setter(&forward, "visible", Some(&false.to_value()));
            if tiny {
                narrow.add_setter(&view_button, "visible", Some(&false.to_value()));
                narrow.add_setter(&header, "decoration-layout", Some(&":close".to_value()));
            }
            widget.add_breakpoint(narrow);
        }

        let window = Rc::new(Self {
            widget,
            toasts,
            last_toast: RefCell::default(),
            split,
            tabs,
            pages: RefCell::default(),
            closed: RefCell::default(),
            path_bar,
            sidebar,
            title,
            menu_button,
            view_button,
            trash_bar,
            search_toggle,
            search_entry,
            search_content,
            search_category,
            search_date,
            search_timer: RefCell::default(),
            syncing: Cell::new(false),
            actions: gio::SimpleActionGroup::new(),
        });
        let host: Rc<dyn Host> = Rc::clone(&window) as _;
        window.path_bar.set_host(&host);
        window.sidebar.set_host(&host);
        actions::add_to_window(&window);
        window.connect();
        window.on_event(&Event::Config);
        window.on_event(&Event::Undo);
        window.on_event(&Event::Jobs);
        state.windows.borrow_mut().push(Rc::clone(&window));
        window
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.widget.connect_close_request(glib::clone!(
            #[strong]
            weak,
            move |widget| {
                if let Some(window) = weak.upgrade() {
                    window.remember_geometry(widget);
                    for (_, page) in window.pages.take() {
                        page.close();
                    }
                    app::state().windows.borrow_mut().retain(|w| !Rc::ptr_eq(w, &window));
                }
                glib::Propagation::Proceed
            }
        ));

        self.tabs.connect_selected_page_notify(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(window) = weak.upgrade()
                    && let Some(page) = window.page()
                {
                    window.page_changed(&page);
                }
            }
        ));
        self.tabs.connect_close_page(glib::clone!(
            #[strong]
            weak,
            move |tabs, tab| {
                if let Some(window) = weak.upgrade() {
                    window.forget_tab(tab);
                }
                tabs.close_page_finish(tab, true);
                glib::Propagation::Stop
            }
        ));
        // Onglet détaché vers une nouvelle fenêtre, ou déposé dans celle-ci.
        self.tabs.connect_create_window(|_| Some(Window::empty_presented().tabs.clone()));
        self.tabs.connect_page_attached(glib::clone!(
            #[strong]
            weak,
            move |_, tab, _| {
                let Some(window) = weak.upgrade() else { return };
                let child = tab.child();
                let page = app::state()
                    .pages
                    .borrow()
                    .iter()
                    .find(|p| *p.root.upcast_ref::<gtk::Widget>() == child)
                    .cloned();
                if let Some(page) = page {
                    page.set_host(&(Rc::clone(&window) as _));
                    window.pages.borrow_mut().push((tab.clone(), page));
                }
            }
        ));
        self.tabs.connect_page_detached(glib::clone!(
            #[strong]
            weak,
            move |tabs, tab, _| {
                let Some(window) = weak.upgrade() else { return };
                window.pages.borrow_mut().retain(|(t, _)| t != tab);
                if tabs.n_pages() == 0 {
                    // Au tour suivant : l'onglet est peut-être en train de rejoindre une fenêtre.
                    let widget = window.widget.clone();
                    glib::idle_add_local_once(move || widget.close());
                }
            }
        ));

        self.split.connect_collapsed_notify(glib::clone!(
            #[strong]
            weak,
            move |split| {
                if let Some(window) = weak.upgrade() {
                    for (_, page) in window.pages.borrow().iter() {
                        page.set_narrow(split.is_collapsed());
                    }
                    if split.is_collapsed() {
                        let weak = weak.clone();
                        window.sidebar.on_collapsed(move || {
                            if let Some(page) = weak.upgrade().and_then(|w| w.page()) {
                                page.focus();
                            }
                        });
                    }
                }
            }
        ));
        self.split.connect_show_sidebar_notify(|split| {
            // En mode étroit la barre s'ouvre et se ferme à chaque usage : ce n'est pas un choix.
            if !split.is_collapsed() {
                let shown = split.shows_sidebar();
                app::state().update_config(|c| c.show_sidebar = shown);
            }
        });
        self.connect_search();
    }

    fn empty_presented() -> Rc<Self> {
        let window = Self::empty();
        window.widget.present();
        window
    }

    fn remember_geometry(&self, widget: &adw::ApplicationWindow) {
        let (width, height) = widget.default_size();
        let maximized = widget.is_maximized();
        app::state().update_config(|config| {
            config.maximized = maximized;
            if !maximized {
                config.window_width = width;
                config.window_height = height;
            }
        });
    }

    // ── Onglets ───────────────────────────────────────────────────────────────────────────────

    pub fn page(&self) -> Option<Rc<Page>> {
        let selected = self.tabs.selected_page()?;
        self.pages.borrow().iter().find(|(t, _)| *t == selected).map(|(_, p)| Rc::clone(p))
    }

    pub fn add_tab(self: &Rc<Self>, location: Location, focus: bool) -> Rc<Page> {
        let page = Page::new(&(Rc::clone(self) as _), location);
        let tab = self.tabs.add_page(&page.root, self.tabs.selected_page().as_ref());
        tab.set_title(&page.title());
        if focus {
            self.tabs.set_selected_page(&tab);
            page.focus();
        }
        self.page_changed(&page);
        page
    }

    pub fn close_tab(&self) {
        if let Some(tab) = self.tabs.selected_page() {
            self.tabs.close_page(&tab);
        }
    }

    fn forget_tab(&self, tab: &adw::TabPage) {
        let page = self.pages.borrow().iter().find(|(t, _)| t == tab).map(|(_, p)| Rc::clone(p));
        if let Some(page) = page {
            let mut closed = self.closed.borrow_mut();
            closed.push(page.location());
            if closed.len() > MAX_CLOSED {
                closed.remove(0);
            }
            page.close();
        }
    }

    pub fn reopen_tab(self: &Rc<Self>) {
        let last = self.closed.borrow_mut().pop();
        if let Some(location) = last {
            self.add_tab(location, true);
        }
    }

    pub fn next_tab(&self, forward: bool) {
        let moved =
            if forward { self.tabs.select_next_page() } else { self.tabs.select_previous_page() };
        let count = self.tabs.n_pages();
        if !moved && count > 1 {
            self.tabs.set_selected_page(&self.tabs.nth_page(if forward { 0 } else { count - 1 }));
        }
    }

    pub fn select_tab(&self, index: i32) {
        if index < self.tabs.n_pages() {
            self.tabs.set_selected_page(&self.tabs.nth_page(index));
        }
    }

    // ── Navigation ────────────────────────────────────────────────────────────────────────────

    pub fn go(self: &Rc<Self>, location: Location) {
        if let Some(page) = self.page() {
            page.go(location);
            page.focus();
        }
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
    }

    pub fn toggle_sidebar(&self) {
        self.split.set_show_sidebar(!self.split.shows_sidebar());
    }

    /// Met à jour titre, chemin et boutons quand un onglet change d'emplacement.
    pub fn page_changed(self: &Rc<Self>, page: &Rc<Page>) {
        page.set_narrow(self.split.is_collapsed());
        for (tab, other) in &*self.pages.borrow() {
            if Rc::ptr_eq(other, page) {
                tab.set_title(&page.title());
                tab.set_icon(Some(&gio::ThemedIcon::new(page.location().icon())));
                tab.set_tooltip(&glib::markup_escape_text(&page.location().text()));
            }
        }
        if !self.page().is_some_and(|p| Rc::ptr_eq(&p, page)) {
            return;
        }
        let location = page.location();
        self.widget.set_title(Some(&page.title()));
        self.path_bar.show(&location);
        self.sidebar.select(&location);
        self.trash_bar.set_reveal_child(location == Location::Trash && !page.is_searching());
        if !page.is_searching() && self.search_toggle.is_active() {
            self.syncing.set(true);
            self.search_toggle.set_active(false);
            self.search_entry.set_text("");
            self.title.set_visible_child_name("path");
            self.syncing.set(false);
        }
        self.search_entry.set_key_capture_widget(Some(&page.root));
        self.update_actions();
    }

    fn update_actions(self: &Rc<Self>) {
        if let Some(page) = self.page() {
            actions::update(self, &page);
        }
    }

    pub fn on_event(self: &Rc<Self>, event: &Event) {
        match event {
            Event::Config => {
                let (icon, tooltip) = match app::state().config.borrow().view {
                    View::Grid => ("view-list-symbolic", "Afficher en liste (Ctrl+1)"),
                    View::List => ("view-grid-symbolic", "Afficher en grille (Ctrl+2)"),
                };
                self.view_button.set_icon_name(icon);
                self.view_button.set_tooltip_text(Some(tooltip));
            }
            Event::Places => {
                self.sidebar.rebuild();
                self.update_actions();
            }
            Event::Undo => {
                self.menu_button.set_menu_model(Some(&menus::main()));
                self.update_actions();
            }
            Event::Jobs => self.sidebar.update_jobs(),
            Event::Clipboard | Event::Files { .. } => {}
        }
    }

    pub fn toast(&self, text: &str) {
        self.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
    }

    /// Message de fin d'opération, avec un bouton d'annulation.
    pub fn toast_undo(&self, text: &str, undo: bool) {
        let toast = adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(5).build();
        if undo {
            toast.set_button_label(Some("Annuler"));
            toast.set_action_name(Some("win.undo"));
        }
        self.add_toast(toast);
    }

    /// Un message chasse le précédent : une file d'attente afficherait des nouvelles périmées.
    fn add_toast(&self, toast: adw::Toast) {
        if let Some(old) = self.last_toast.replace(Some(toast.clone())) {
            old.dismiss();
        }
        self.toasts.add_toast(toast);
    }

    // ── Recherche ─────────────────────────────────────────────────────────────────────────────

    fn connect_search(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.search_toggle.connect_toggled(glib::clone!(
            #[strong]
            weak,
            move |toggle| {
                let Some(window) = weak.upgrade() else { return };
                if window.syncing.get() {
                    return;
                }
                if toggle.is_active() {
                    window.open_search();
                } else {
                    window.close_search();
                }
            }
        ));
        self.search_entry.connect_search_changed(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(window) = weak.upgrade() {
                    window.search_later();
                }
            }
        ));
        self.search_entry.connect_search_started(glib::clone!(
            #[strong]
            weak,
            move |_| {
                // Frappe directe dans la vue.
                if let Some(window) = weak.upgrade() {
                    window.search_toggle.set_active(true);
                }
            }
        ));
        self.search_entry.connect_stop_search(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(window) = weak.upgrade() {
                    window.search_toggle.set_active(false);
                }
            }
        ));
        self.search_entry.connect_activate(glib::clone!(
            #[strong]
            weak,
            move |_| {
                // Entrée passe aux résultats ; une seconde ouvre le premier.
                if let Some(page) = weak.upgrade().and_then(|w| w.page()) {
                    if page.selection.selection().is_empty() {
                        page.selection.select_item(0, true);
                    }
                    page.focus();
                }
            }
        ));
        let changed = move || {
            if let Some(window) = weak.upgrade() {
                window.search_later();
            }
        };
        self.search_category.connect_selected_notify(glib::clone!(
            #[strong]
            changed,
            move |_| changed()
        ));
        self.search_date.connect_selected_notify(glib::clone!(
            #[strong]
            changed,
            move |_| changed()
        ));
        self.search_content.connect_active_notify(move |_| changed());
    }

    fn open_search(&self) {
        self.title.set_visible_child_name("search");
        let place = self.page().map(|p| p.location().title()).unwrap_or_default();
        self.search_entry.set_placeholder_text(Some(&format!("Rechercher dans « {place} »")));
        self.search_entry.grab_focus();
    }

    fn close_search(&self) {
        if let Some(timer) = self.search_timer.take() {
            timer.remove();
        }
        self.syncing.set(true);
        self.search_entry.set_text("");
        self.search_category.set_selected(0);
        self.search_date.set_selected(0);
        self.search_content.set_active(false);
        self.syncing.set(false);
        self.title.set_visible_child_name("path");
        if let Some(page) = self.page() {
            page.search(None);
            page.focus();
        }
    }

    pub fn toggle_search(&self) {
        if self.search_toggle.is_active() && !self.search_entry.has_focus() {
            self.search_entry.grab_focus();
        } else {
            self.search_toggle.set_active(!self.search_toggle.is_active());
        }
    }

    /// Attend une pause dans la frappe avant de parcourir le disque.
    fn search_later(self: &Rc<Self>) {
        if self.syncing.get() || !self.search_toggle.is_active() {
            return;
        }
        if let Some(timer) = self.search_timer.take() {
            timer.remove();
        }
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(SEARCH_DELAY, move || {
            if let Some(window) = weak.upgrade() {
                window.search_timer.take();
                window.run_search();
            }
        });
        self.search_timer.replace(Some(timer));
    }

    fn run_search(&self) {
        let Some(page) = self.page() else { return };
        let category = Category::ALL
            .get(self.search_category.selected() as usize)
            .map_or(Category::Any, |(c, _)| *c);
        let days = DATES.get(self.search_date.selected() as usize).map_or(0, |(_, d)| *d);
        let text = self.search_entry.text().trim().to_owned();
        let query = Query {
            in_content: self.search_content.is_active(),
            hidden: app::state().config.borrow().show_hidden,
            category,
            since: (days > 0).then(|| glib::real_time() / 1_000_000 - days * 86_400),
            text,
        };
        let empty =
            query.text.is_empty() && query.category == Category::Any && query.since.is_none();
        if empty {
            page.search(None);
            // La zone de saisie reste ouverte : l'utilisateur vient d'effacer son texte.
            self.syncing.set(true);
            self.search_toggle.set_active(true);
            self.title.set_visible_child_name("search");
            self.syncing.set(false);
        } else {
            page.search(Some(query));
        }
    }
}

impl Host for Window {
    fn toplevel(&self) -> gtk::Window {
        self.widget.clone().upcast()
    }

    fn page(&self) -> Option<Rc<Page>> {
        Self::page(self)
    }

    fn path_bar(&self) -> Rc<PathBar> {
        Rc::clone(&self.path_bar)
    }

    fn navigate(self: Rc<Self>, location: Location) {
        self.go(location);
    }

    fn page_changed(self: Rc<Self>, page: &Rc<Page>) {
        Self::page_changed(&self, page);
    }

    fn selection_changed(self: Rc<Self>) {
        self.update_actions();
    }

    fn toast(&self, text: &str) {
        Self::toast(self, text);
    }

    fn manager(self: Rc<Self>) -> Option<Rc<Window>> {
        Some(self)
    }
}

fn filter_button(
    category: &gtk::DropDown,
    date: &gtk::DropDown,
    content: &gtk::Switch,
) -> gtk::MenuButton {
    let grid = gtk::Grid::builder()
        .row_spacing(10)
        .column_spacing(16)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .build();
    content.set_halign(gtk::Align::End);
    let rows: [(&str, &gtk::Widget); 3] = [
        ("Type", category.upcast_ref()),
        ("Modifié", date.upcast_ref()),
        ("Chercher aussi dans le contenu", content.upcast_ref()),
    ];
    for (row, (text, widget)) in (0..).zip(rows) {
        let label = gtk::Label::builder().label(text).xalign(0.0).mnemonic_widget(widget).build();
        grid.attach(&label, 0, row, 1, 1);
        grid.attach(widget, 1, row, 1, 1);
    }
    gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text("Filtres de recherche")
        .popover(&gtk::Popover::builder().child(&grid).build())
        .build()
}

fn trash_bar() -> gtk::Revealer {
    let label = gtk::Label::builder()
        .label("Les éléments restent dans la corbeille jusqu'à ce que vous la vidiez.")
        .css_classes(["dim-label"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let restore = gtk::Button::builder().label("Restaurer").action_name("win.restore").build();
    let empty = gtk::Button::builder()
        .label("Vider…")
        .action_name("win.empty-trash")
        .css_classes(["destructive-action"])
        .build();
    let content = gtk::Box::builder()
        .spacing(8)
        .margin_start(12)
        .margin_end(8)
        .margin_top(2)
        .margin_bottom(6)
        .build();
    content.append(&label);
    content.append(&restore);
    content.append(&empty);
    gtk::Revealer::builder().child(&content).build()
}
