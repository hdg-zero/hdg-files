//! Fenêtre du sélecteur : une demande, une fenêtre.
//!
//! Elle rend des adresses et ne modifie aucun fichier. Sa seule écriture est « Nouveau dossier ».

use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use hdg_files_core::chooser::{self, Method, Reply, Request, Target};
use hdg_files_core::config::View;
use hdg_files_core::search::{Category, Query};
use hdg_files_core::{Entry, Kind, format, names, ops};

use super::Response;
use super::widgets::{Choices, accept_button, app_name, drop_down};
use crate::app::{self, Event};
use crate::host::Host;
use crate::location::Location;
use crate::page::{Page, Picking};
use crate::pathbar::PathBar;
use crate::sidebar::Sidebar;
use crate::{dialogs, menus, page};

const SEARCH_DELAY: Duration = Duration::from_millis(180);
/// Noms cités dans l'info-bulle d'un enregistrement multiple.
const MAX_LISTED: usize = 20;
/// Un identifiant xdg-foreign fait une quarantaine d'octets.
const MAX_PARENT: usize = 256;

type Done = Box<dyn FnOnce(Response, &glib::Variant)>;
type Handler = fn(&Rc<Picker>, &Rc<Page>);

const SHORTCUTS: [(&str, &str); 16] = [
    ("app.show-hidden", "<Control>h"),
    ("win.accept", "<Control>Return|<Control>KP_Enter"),
    ("win.go-back", "<Alt>Left"),
    ("win.go-forward", "<Alt>Right"),
    ("win.go-up", "<Alt>Up"),
    ("win.open", "<Alt>Down"),
    ("win.go-home", "<Alt>Home"),
    ("win.edit-location", "<Control>l|F6"),
    ("win.search", "<Control>f|F3"),
    ("win.reload", "F5|<Control>r"),
    ("win.view-list", "<Control>1|<Control>ampersand"),
    ("win.view-grid", "<Control>2|<Control>eacute"),
    ("win.zoom-in", "<Control>plus|<Control>equal|<Control>KP_Add"),
    ("win.zoom-out", "<Control>minus|<Control>KP_Subtract"),
    ("win.toggle-sidebar", "F9"),
    ("win.new-folder", "<Control><Shift>n"),
];

/// Aucune de ces actions ne supprime, ne déplace ni ne renomme.
const HANDLERS: [(&str, Handler); 18] = [
    ("accept", |p, _| p.accept()),
    ("cancel", |p, _| p.finish(Response::Cancelled, &chooser::empty_results())),
    ("open", |p, page| p.activate(page)),
    ("select-all", |p, page| {
        if p.request.multiple {
            page.select_all();
        }
    }),
    ("invert-selection", |p, page| {
        if p.request.multiple {
            page.invert_selection();
        }
    }),
    ("go-back", |_, page| page.go_back()),
    ("go-forward", |_, page| page.go_forward()),
    ("go-up", |_, page| page.go_up()),
    ("go-home", |p, _| p.go(Location::home())),
    ("edit-location", |p, _| p.path_bar.edit()),
    ("search", |p, _| p.toggle_search()),
    ("reload", |_, page| page.reload()),
    ("view-list", |_, _| app::state().update_config(|c| c.view = View::List)),
    ("view-grid", |_, _| app::state().update_config(|c| c.view = View::Grid)),
    ("toggle-view", |_, _| {
        app::state().update_config(|c| {
            c.view = if c.view == View::Grid { View::List } else { View::Grid };
        })
    }),
    ("zoom-in", |_, _| page::zoom(1)),
    ("zoom-out", |_, _| page::zoom(-1)),
    ("toggle-sidebar", |p, _| p.split.set_show_sidebar(!p.split.shows_sidebar())),
];

pub struct Picker {
    pub widget: adw::ApplicationWindow,
    request: Rc<Request>,
    page: OnceCell<Rc<Page>>,
    /// Rang du filtre appliqué.
    filter: Rc<Cell<Option<usize>>>,
    split: adw::OverlaySplitView,
    toasts: adw::ToastOverlay,
    path_bar: Rc<PathBar>,
    sidebar: Rc<Sidebar>,
    title: gtk::Stack,
    view_button: adw::SplitButton,
    search_toggle: gtk::ToggleButton,
    search_entry: gtk::SearchEntry,
    search_timer: RefCell<Option<glib::SourceId>>,
    name: gtk::Entry,
    hint: gtk::Label,
    choices: Choices,
    /// Tout ce qui est sous la vue ; masqué quand il n'y a rien à montrer.
    bottom: gtk::Box,
    /// Nom d'origine quand le champ n'en montre qu'une approximation, faute d'UTF-8.
    exact_name: RefCell<Option<(String, OsString)>>,
    /// Fichier dont le nom a été recopié : un rechargement ne doit pas effacer une saisie.
    filled: RefCell<Option<gio::File>>,
    /// Vrai pendant l'examen du disque ou une confirmation.
    busy: Cell<bool>,
    actions: gio::SimpleActionGroup,
    done: RefCell<Option<Done>>,
}

impl Picker {
    pub fn open(
        request: Request,
        folder: PathBuf,
        parent: &str,
        done: impl FnOnce(Response, &glib::Variant) + 'static,
    ) -> Rc<Self> {
        let picker = Self::build(Rc::new(request), Box::new(done));
        let host: Rc<dyn Host> = Rc::clone(&picker) as _;
        picker.path_bar.set_host(&host);
        picker.sidebar.set_host(&host);
        picker.add_actions();
        app::state().pickers.borrow_mut().push(Rc::clone(&picker));

        let (request, filter) = (Rc::clone(&picker.request), Rc::clone(&picker.filter));
        let picking = Picking {
            multiple: picker.request.multiple,
            shows: Box::new(move |entry| request.shows(entry, filter.get())),
        };
        let location = Location::Folder(gio::File::for_path(folder));
        let page = Page::for_picker(&host, location, picking);
        if let Some(content) = picker.split.content().and_downcast::<adw::ToolbarView>() {
            content.set_content(Some(&page.root));
        }
        picker.search_entry.set_key_capture_widget(Some(&page.root));
        let _ = picker.page.set(Rc::clone(&page));
        picker.connect();
        picker.on_event(&Event::Config);
        Host::page_changed(host, &page);

        WidgetExt::realize(&picker.widget);
        picker.attach(parent);
        picker.widget.present();
        if picker.request.method == Method::SaveFile {
            picker.focus_name();
        } else {
            page.focus();
        }
        picker
    }

    fn build(request: Rc<Request>, done: Done) -> Rc<Self> {
        let subtitle = request
            .app_id
            .as_deref()
            .map(|id| format!("Demandé par {}", app_name(id)))
            .unwrap_or_default();
        let header = adw::HeaderBar::builder()
            .title_widget(&adw::WindowTitle::new(&request.title, &subtitle))
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();
        header
            .pack_start(&gtk::Button::builder().label("Annuler").action_name("win.cancel").build());
        header.pack_end(&accept_button(&request));

        // Navigation, au-dessus du contenu.
        let path_bar = PathBar::new();
        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text("Rechercher dans ce dossier")
            .hexpand(true)
            .search_delay(0)
            .build();
        search_entry.set_width_chars(6);
        let title = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(120)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        title.add_named(&path_bar.widget, Some("path"));
        title.add_named(&search_entry, Some("search"));
        let button = |icon: &str, tooltip: &str, action: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tooltip)
                .action_name(action)
                .focus_on_click(false)
                .build()
        };
        let toggle = |icon: &str, tooltip: &str| {
            gtk::ToggleButton::builder()
                .icon_name(icon)
                .tooltip_text(tooltip)
                .focus_on_click(false)
                .build()
        };
        let show_sidebar = toggle("sidebar-show-symbolic", "Barre latérale (F9)");
        let search_toggle = toggle("system-search-symbolic", "Rechercher (Ctrl+F)");
        let up = button("go-up-symbolic", "Dossier parent (Alt+Haut)", "win.go-up");
        let new_folder =
            button("folder-new-symbolic", "Nouveau dossier (Ctrl+Maj+N)", "win.new-folder");
        new_folder.set_visible(creates_folders(&request));
        let view_button = adw::SplitButton::builder()
            .menu_model(&menus::view())
            .action_name("win.toggle-view")
            .dropdown_tooltip("Tri et affichage")
            .build();
        let bar = gtk::Box::builder().spacing(6).css_classes(["toolbar"]).build();
        bar.append(&show_sidebar);
        bar.append(&button("go-previous-symbolic", "Précédent (Alt+Gauche)", "win.go-back"));
        bar.append(&up);
        bar.append(&title);
        bar.append(&new_folder);
        bar.append(&search_toggle);
        bar.append(&view_button);
        let content = adw::ToolbarView::new();
        content.add_top_bar(&bar);

        let sidebar = Sidebar::new();
        let split = adw::OverlaySplitView::builder()
            .sidebar(&sidebar.widget)
            .content(&content)
            .min_sidebar_width(180.0)
            .max_sidebar_width(240.0)
            .sidebar_width_fraction(0.22)
            .build();
        split
            .bind_property("show-sidebar", &show_sidebar, "active")
            .sync_create()
            .bidirectional()
            .build();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&split));

        // Nom, filtre et choix, en bas.
        let name = gtk::Entry::builder().hexpand(true).build();
        name.update_property(&[gtk::accessible::Property::Label("Nom du fichier")]);
        let name_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        name_row.append(&gtk::Label::builder().label("Nom").mnemonic_widget(&name).build());
        name_row.append(&name);
        name_row.set_hexpand(true);
        name_row.set_visible(request.method == Method::SaveFile);
        let filter = Rc::new(Cell::new(request.current_filter));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.append(&name_row);
        let texts: Vec<&str> = request.filters.iter().map(|f| f.name.as_str()).collect();
        let filters = drop_down(&texts, filter.get().unwrap_or(0), "Types de fichiers");
        filters.set_visible(!texts.is_empty());
        filters.set_sensitive(texts.len() > 1);
        filters.set_halign(gtk::Align::End);
        filters.set_hexpand(!name_row.is_visible());
        row.append(&filters);
        let hint = gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["caption"])
            .ellipsize(pango::EllipsizeMode::Middle)
            .build();
        let choices = Choices::new(&request.choices);
        let bottom = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .css_classes(["picker-bar"])
            .build();
        for child in
            [hint.upcast_ref::<gtk::Widget>(), row.upcast_ref(), choices.widget.upcast_ref()]
        {
            bottom.append(child);
        }
        row.set_visible(name_row.is_visible() || filters.is_visible());

        let view = adw::ToolbarView::builder()
            .content(&toasts)
            .bottom_bar_style(adw::ToolbarStyle::RaisedBorder)
            .build();
        view.add_top_bar(&header);
        view.add_bottom_bar(&bottom);
        let state = chooser::State::load();
        let widget = adw::ApplicationWindow::builder()
            .title(&request.title)
            .content(&view)
            .default_width(state.window_width)
            .default_height(state.window_height)
            .width_request(360)
            .height_request(294)
            .modal(request.modal)
            .build();
        // Une fenêtre modale bloque son groupe : chaque demande a le sien, sinon la dernière
        // ouverte rendrait les autres inertes.
        gtk::WindowGroup::new().add_window(&widget);

        for (width, tiny) in [(682.0, false), (480.0, true)] {
            let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                width,
                adw::LengthUnit::Sp,
            ));
            narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
            if tiny {
                narrow.add_setter(&up, "visible", Some(&false.to_value()));
                narrow.add_setter(&view_button, "visible", Some(&false.to_value()));
                narrow.add_setter(
                    &row,
                    "orientation",
                    Some(&gtk::Orientation::Vertical.to_value()),
                );
            }
            widget.add_breakpoint(narrow);
        }

        let picker = Rc::new(Self {
            widget,
            request,
            page: OnceCell::new(),
            filter,
            split,
            toasts,
            path_bar,
            sidebar,
            title,
            view_button,
            search_toggle,
            search_entry,
            search_timer: RefCell::default(),
            name,
            hint,
            choices,
            bottom,
            exact_name: RefCell::default(),
            filled: RefCell::default(),
            busy: Cell::new(false),
            actions: gio::SimpleActionGroup::new(),
            done: RefCell::new(Some(done)),
        });
        let weak = Rc::downgrade(&picker);
        filters.connect_selected_notify(move |list| {
            let Some(picker) = weak.upgrade() else { return };
            picker.filter.set(Some(list.selected() as usize));
            if let Some(page) = picker.page.get() {
                page.refilter();
            }
        });
        if let Some(name) = picker.request.current_name.clone() {
            picker.set_name(&name);
        }
        picker
    }

    /// Rattache la fenêtre à celle de l'application, qui peut appartenir à un autre processus.
    /// Un identifiant vide, inconnu ou X11 laisse la fenêtre indépendante.
    fn attach(&self, parent: &str) {
        let Some(handle) = parent.strip_prefix("wayland:") else { return };
        let valid = !handle.is_empty()
            && handle.len() <= MAX_PARENT
            && handle.bytes().all(|b| b.is_ascii_graphic());
        let surface = self.widget.surface().and_downcast::<gdk_wayland::WaylandToplevel>();
        if let Some(surface) = surface.filter(|_| valid)
            && !surface.set_transient_for_exported(handle)
        {
            tracing::info!("fenêtre de l'application introuvable, sélecteur ouvert sans parent");
        }
    }

    fn add_actions(self: &Rc<Self>) {
        let add = |name: &str, handler: Handler| {
            let action = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(picker) = weak.upgrade()
                    && let Some(page) = picker.page.get()
                {
                    handler(&picker, page);
                }
            });
            self.actions.add_action(&action);
        };
        for (name, handler) in HANDLERS {
            add(name, handler);
        }
        if creates_folders(&self.request) {
            add("new-folder", |p, page| p.new_folder(page));
        }
        self.widget.insert_action_group("win", Some(&self.actions));
        let common = app::state().actions.clone().dynamic_cast::<gio::ActionGroup>();
        self.widget.insert_action_group("app", common.ok().as_ref());

        // Avant les vues et les champs, comme les raccourcis d'une application GTK.
        let shortcuts = gtk::ShortcutController::new();
        shortcuts.set_propagation_phase(gtk::PropagationPhase::Capture);
        for (action, keys) in SHORTCUTS {
            shortcuts.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(keys),
                Some(gtk::NamedAction::new(action)),
            ));
        }
        self.widget.add_controller(shortcuts);
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let on = |run: fn(&Rc<Self>)| {
            let weak = weak.clone();
            move || {
                if let Some(picker) = weak.upgrade() {
                    run(&picker);
                }
            }
        };
        // Fermer la fenêtre vaut une annulation. Après une réponse, elle se ferme pour de bon.
        let cancel = on(|p| p.finish(Response::Cancelled, &chooser::empty_results()));
        self.widget.connect_close_request(move |_| {
            cancel();
            glib::Propagation::Proceed
        });
        // En dernier : un champ, un menu ou un dialogue garde Échap pour lui.
        let keys = gtk::EventControllerKey::new();
        let cancel = on(|p| p.finish(Response::Cancelled, &chooser::empty_results()));
        keys.connect_key_pressed(move |_, key, _, _| {
            if key != gdk::Key::Escape {
                return glib::Propagation::Proceed;
            }
            cancel();
            glib::Propagation::Stop
        });
        self.widget.add_controller(keys);

        let accept = on(Self::accept);
        self.name.connect_activate(move |_| accept());
        let update = on(Self::update);
        self.name.connect_changed(move |_| update());
        self.split.connect_collapsed_notify(glib::clone!(
            #[strong]
            weak,
            move |split| {
                let Some(picker) = weak.upgrade() else { return };
                let Some(page) = picker.page.get().cloned() else { return };
                page.set_narrow(split.is_collapsed());
                if split.is_collapsed() {
                    let name =
                        (picker.request.method == Method::SaveFile).then(|| picker.name.clone());
                    picker.sidebar.on_collapsed(move || match name {
                        Some(name) => _ = name.grab_focus_without_selecting(),
                        None => page.focus(),
                    });
                }
            }
        ));

        self.search_toggle.connect_toggled(glib::clone!(
            #[strong]
            weak,
            move |toggle| {
                if let Some(picker) = weak.upgrade() {
                    picker.show_search(toggle.is_active());
                }
            }
        ));
        let search = on(Self::search_later);
        self.search_entry.connect_search_changed(move |_| search());
        let start = on(|p| p.search_toggle.set_active(true));
        self.search_entry.connect_search_started(move |_| start());
        let stop = on(|p| p.search_toggle.set_active(false));
        self.search_entry.connect_stop_search(move |_| stop());
        let results = on(|p| {
            let Some(page) = p.page.get() else { return };
            if page.selection.selection().is_empty() {
                page.selection.select_item(0, true);
            }
            page.focus();
        });
        self.search_entry.connect_activate(move |_| results());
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
            Event::Places => self.sidebar.rebuild(),
            _ => {}
        }
    }

    // ── Navigation et recherche ───────────────────────────────────────────────────────────────

    fn go(self: &Rc<Self>, location: Location) {
        if location == Location::Trash {
            self.toast("La corbeille n'est pas accessible depuis le sélecteur");
            return;
        }
        if let Some(page) = self.page.get() {
            page.go(location);
            page.focus();
        }
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
    }

    fn toggle_search(&self) {
        if self.search_toggle.is_active() && !self.search_entry.has_focus() {
            self.search_entry.grab_focus();
        } else {
            self.search_toggle.set_active(!self.search_toggle.is_active());
        }
    }

    fn show_search(&self, on: bool) {
        self.title.set_visible_child_name(if on { "search" } else { "path" });
        if on {
            self.search_entry.grab_focus();
            return;
        }
        if let Some(timer) = self.search_timer.take() {
            timer.remove();
        }
        self.search_entry.set_text("");
        if let Some(page) = self.page.get() {
            page.search(None);
            page.focus();
        }
    }

    fn search_later(self: &Rc<Self>) {
        if !self.search_toggle.is_active() {
            return;
        }
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(SEARCH_DELAY, move || {
            let Some(picker) = weak.upgrade() else { return };
            picker.search_timer.take();
            let Some(page) = picker.page.get() else { return };
            let text = picker.search_entry.text().trim().to_owned();
            let query = Query {
                hidden: app::state().config.borrow().show_hidden,
                category: if picker.request.directory { Category::Folders } else { Category::Any },
                text,
                ..Query::default()
            };
            page.search(Some(query).filter(|q| !q.text.is_empty()));
        });
        if let Some(old) = self.search_timer.replace(Some(timer)) {
            old.remove();
        }
    }

    fn new_folder(self: &Rc<Self>, page: &Rc<Page>) {
        let Some(parent) = page.location().folder().cloned().filter(|_| !page.is_searching())
        else {
            self.toast("Ouvrez d'abord le dossier où le créer");
            return;
        };
        let (picker, page) = (Rc::clone(self), Rc::clone(page));
        glib::spawn_future_local(async move {
            let Some(name) = dialogs::ask_folder_name(&picker.widget, page.names()).await else {
                return;
            };
            let folder = parent.child(&name);
            let created = gio::spawn_blocking(move || ops::create_dir(&parent, &name)).await;
            match created {
                Ok(Ok(_)) => picker.go(Location::Folder(folder)),
                Ok(Err(error)) => picker.toast(&format!("Dossier non créé : {error}")),
                Err(_) => picker.toast("Dossier non créé"),
            }
        });
    }

    // ── Nom et sélection ──────────────────────────────────────────────────────────────────────

    fn set_name(&self, name: &OsStr) {
        let shown = name.to_string_lossy().into_owned();
        self.exact_name.replace(Some((shown.clone(), name.to_owned())));
        self.name.set_text(&shown);
    }

    /// Nom à enregistrer. Une saisie est prise telle quelle, sauf les espaces autour.
    fn typed_name(&self) -> OsString {
        let text = self.name.text();
        match &*self.exact_name.borrow() {
            Some((shown, exact)) if *shown == text => exact.clone(),
            _ => text.trim().into(),
        }
    }

    /// Le nom sans son extension : c'est ce que l'on veut changer.
    fn focus_name(&self) {
        self.name.grab_focus();
        let stem = names::split_extension(&self.name.text()).0.chars().count();
        self.name.select_region(0, stem as i32);
    }

    fn folder(&self) -> Option<gio::File> {
        self.page.get()?.location().folder().cloned()
    }

    fn fill_name(&self, page: &Page) {
        if self.request.method != Method::SaveFile || page.is_searching() {
            return;
        }
        let items = page.selected_items();
        let [item] = &items[..] else { return };
        let file = item.file();
        let here = file.parent().zip(self.folder()).is_some_and(|(a, b)| a.equal(&b));
        let known = self.filled.borrow().as_ref().is_some_and(|f| f.equal(&file));
        if item.is_dir() || !here || known {
            return;
        }
        if let Some(name) = file.basename() {
            self.set_name(name.as_os_str());
        }
        self.filled.replace(Some(file));
    }

    /// Accorde le bouton de validation et l'explication avec ce qui est choisi.
    fn update(self: &Rc<Self>) {
        let Some(page) = self.page.get() else { return };
        let enable = |name: &str, on: bool| {
            if let Some(action) =
                self.actions.lookup_action(name).and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(on);
            }
        };
        enable("go-back", page.can_go_back());
        enable("go-forward", page.can_go_forward());
        enable("go-up", page.location().parent().is_some());
        enable("new-folder", page.location().folder().is_some() && !page.is_searching());

        let selected = page.selected();
        let here = page.location();
        let (ready, text, error) = match self.request.method {
            Method::OpenFile if !self.request.directory => {
                match (&selected[..], split(&selected)) {
                    ([], _) => (false, String::new(), false),
                    ([_], _) | (_, (0, _)) => (true, String::new(), false),
                    _ => (
                        false,
                        "Un dossier ne peut pas être ouvert avec des fichiers.".into(),
                        true,
                    ),
                }
            }
            Method::SaveFile => {
                let typed = self.typed_name();
                let problem = (!chooser::is_safe_name(&typed))
                    .then(|| names::problem(&typed.to_string_lossy()).unwrap_or("Nom refusé."));
                match (problem, &here) {
                    (Some(_), _) if typed.is_empty() => (false, String::new(), false),
                    (Some(problem), _) => (false, problem.into(), true),
                    (None, Location::Folder(_)) => {
                        (true, format!("Dans « {} »", here.title()), false)
                    }
                    _ => (false, "Choisissez un dossier.".into(), false),
                }
            }
            // Un dossier : celui qui est sélectionné, sinon celui que l'on regarde.
            _ => {
                let place = match &selected[..] {
                    [] => here.folder().map(|_| here.title()),
                    [one] => Some(one.name.clone()),
                    many => Some(format::count(many.len() as u64, "dossier", "dossiers")),
                };
                let ready = place.is_some();
                let place = place.unwrap_or_default();
                let text = match self.request.method {
                    _ if !ready => "Choisissez un dossier.".into(),
                    Method::SaveFiles => format!(
                        "{} dans « {place} ». Un nom déjà pris recevra un numéro.",
                        format::count(self.request.files.len() as u64, "fichier", "fichiers")
                    ),
                    _ if selected.len() > 1 => format!("{place} choisis"),
                    _ => format!("Dossier choisi : « {place} »"),
                };
                (ready, text, false)
            }
        };
        enable("accept", ready && !self.busy.get());
        self.hint.set_visible(!text.is_empty());
        self.hint.set_label(&text);
        let mut rows = std::iter::successors(self.bottom.first_child(), |w| w.next_sibling());
        self.bottom.set_visible(rows.any(|row| row.get_visible()));
        self.hint.set_css_classes(if error {
            &["caption", "error"]
        } else {
            &["caption", "dim-label"]
        });
        if self.request.method == Method::SaveFiles {
            self.hint.set_tooltip_text(Some(&listed(&self.request.files)));
        }
    }

    // ── Réponse ───────────────────────────────────────────────────────────────────────────────

    /// Entrée ou double clic dans la vue.
    fn activate(self: &Rc<Self>, page: &Rc<Page>) {
        let selected = page.selected();
        match &selected[..] {
            [] => {}
            [one] if is_folder(one) => self.enter(one),
            // Trouvé par une recherche : on montre où il est avant d'écrire à cet endroit.
            [one] if self.request.method == Method::SaveFile && page.is_searching() => {
                if let Some(parent) = one.file.parent() {
                    page.go_and_select(Location::Folder(parent), vec![one.file.clone()]);
                }
            }
            _ => self.accept(),
        }
    }

    fn enter(self: &Rc<Self>, folder: &Entry) {
        let file = match &folder.target_uri {
            Some(uri) => gio::File::for_uri(uri),
            None => folder.file.clone(),
        };
        self.go(Location::for_file(file));
    }

    fn accept(self: &Rc<Self>) {
        let Some(page) = self.page.get() else { return };
        if self.busy.get() || !self.widget.is_visible() {
            return;
        }
        let selected = page.selected();
        let files: Vec<gio::File> = match self.request.method {
            Method::OpenFile if !self.request.directory => match &selected[..] {
                [] => return,
                [one] if is_folder(one) => return self.enter(one),
                _ if split(&selected).0 > 0 => return,
                _ => selected.into_iter().map(|e| e.file).collect(),
            },
            Method::SaveFile => {
                let name = self.typed_name();
                match self.folder() {
                    Some(folder) if chooser::is_safe_name(&name) => vec![folder.child(name)],
                    _ => return,
                }
            }
            _ if selected.is_empty() => self.folder().into_iter().collect(),
            _ => selected.into_iter().map(|e| e.file).collect(),
        };
        // Un partage monté par GVfs a un chemin quand son montage FUSE est présent. Sans lui,
        // l'application recevrait une adresse que le portail refuse de transmettre.
        let paths: Vec<PathBuf> = files.iter().filter_map(FileExt::path).collect();
        if files.is_empty() || paths.len() < files.len() {
            self.toast(
                "Cet emplacement distant n'a pas de chemin local : copiez-le d'abord sur ce poste",
            );
            return;
        }
        self.busy.set(true);
        self.update();
        let picker = Rc::clone(self);
        glib::spawn_future_local(async move {
            let accepted = picker.check(paths).await;
            picker.busy.set(false);
            match accepted {
                // Close a pu mettre fin à la demande pendant l'examen.
                _ if picker.done.borrow().is_none() => {}
                Some((paths, writable)) => picker.reply(&paths, writable),
                None => picker.update(),
            }
        });
    }

    /// Examine le disque et demande confirmation. `None` si l'utilisateur doit revoir son choix.
    async fn check(self: &Rc<Self>, paths: Vec<PathBuf>) -> Option<(Vec<PathBuf>, Option<bool>)> {
        match self.request.method {
            Method::OpenFile => gio::spawn_blocking(move || {
                let writable = chooser::all_writable(&paths);
                (paths, Some(writable))
            })
            .await
            .ok(),
            Method::SaveFile => {
                let path = paths.first()?.clone();
                let target = gio::spawn_blocking(move || chooser::target(&path)).await.ok()?;
                match target {
                    Target::Free => {}
                    Target::File => {
                        let name = paths[0].file_name().unwrap_or_default().to_string_lossy();
                        if !dialogs::confirm_overwrite(&self.widget, &name).await {
                            return None;
                        }
                    }
                    Target::Folder => {
                        self.toast("Un dossier porte déjà ce nom");
                        return None;
                    }
                    Target::Forbidden => {
                        self.toast("Vous n'avez pas le droit d'écrire à cet endroit");
                        return None;
                    }
                }
                Some((paths, None))
            }
            Method::SaveFiles => {
                let request = Rc::clone(&self.request);
                let (folder, files) = (paths.into_iter().next()?, request.files.clone());
                let placed = gio::spawn_blocking(move || {
                    chooser::all_writable(std::slice::from_ref(&folder))
                        .then(|| chooser::place_files(&folder, &files))
                })
                .await
                .ok()?;
                if placed.is_none() {
                    self.toast("Vous n'avez pas le droit d'écrire dans ce dossier");
                }
                placed.map(|paths| (paths, None))
            }
        }
    }

    fn reply(self: &Rc<Self>, paths: &[PathBuf], writable: Option<bool>) {
        self.remember(paths);
        let results = Reply {
            paths,
            choices: &self.choices.values(),
            filter: self.filter.get().and_then(|i| self.request.filters.get(i)),
            writable,
        }
        .to_results();
        self.finish(Response::Accepted, &results);
    }

    /// Retient le dossier pour cette application, et les fichiers ouverts dans « Récents ».
    fn remember(&self, paths: &[PathBuf]) {
        let here = self.folder().and_then(|f| f.path());
        let used = if self.request.directory { here } else { None }
            .or_else(|| paths.first()?.parent().map(Into::into));
        if let (Some(app), Some(folder)) = (&self.request.app_id, used) {
            let mut state = chooser::State::load();
            state.remember_folder(app, &folder);
            if let Err(error) = state.save() {
                tracing::warn!(%error, "dernier dossier non retenu");
            }
        }
        if self.request.method == Method::OpenFile && !self.request.directory {
            let recent = gtk::RecentManager::default();
            for path in paths {
                recent.add_item(&gio::File::for_path(path).uri());
            }
        }
    }

    /// Transmet la réponse, une seule fois. Le service ferme ensuite la fenêtre.
    fn finish(&self, response: Response, results: &glib::Variant) {
        let done = self.done.take();
        if let Some(done) = done {
            done(response, results);
        }
    }

    /// Ferme la fenêtre sans répondre : la demande est déjà close.
    pub fn close(&self) {
        self.done.take();
        if let Some(timer) = self.search_timer.take() {
            timer.remove();
        }
        let (width, height) = self.widget.default_size();
        let mut state = chooser::State::load();
        if !self.widget.is_maximized()
            && (state.window_width, state.window_height) != (width, height)
        {
            (state.window_width, state.window_height) = (width, height);
            if let Err(error) = state.save() {
                tracing::warn!(%error, "taille de la fenêtre non retenue");
            }
        }
        if let Some(page) = self.page.get() {
            page.close();
        }
        app::state().pickers.borrow_mut().retain(|p| !std::ptr::eq(&**p, self));
        self.widget.destroy();
    }
}

impl Host for Picker {
    fn toplevel(&self) -> gtk::Window {
        self.widget.clone().upcast()
    }

    fn page(&self) -> Option<Rc<Page>> {
        self.page.get().cloned()
    }

    fn path_bar(&self) -> Rc<PathBar> {
        Rc::clone(&self.path_bar)
    }

    fn navigate(self: Rc<Self>, location: Location) {
        self.go(location);
    }

    fn page_changed(self: Rc<Self>, page: &Rc<Page>) {
        let location = page.location();
        page.set_narrow(self.split.is_collapsed());
        self.path_bar.show(&location);
        self.sidebar.select(&location);
        // Changer de dossier quitte la recherche ; effacer son texte ne la ferme pas.
        if !page.is_searching() && self.search_toggle.is_active() && !self.search_entry.has_focus()
        {
            self.search_toggle.set_active(false);
        }
        self.filled.replace(None);
        self.update();
    }

    fn selection_changed(self: Rc<Self>) {
        if let Some(page) = self.page.get() {
            self.fill_name(page);
        }
        self.update();
    }

    fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
    }
}

/// Ouvrir un fichier n'a pas besoin d'un nouveau dossier.
fn creates_folders(request: &Request) -> bool {
    request.directory || request.method != Method::OpenFile
}

fn is_folder(entry: &Entry) -> bool {
    matches!(entry.kind, Kind::Directory | Kind::Mountable) || entry.target_uri.is_some()
}

/// Nombre de dossiers, puis de fichiers.
fn split(entries: &[Entry]) -> (usize, usize) {
    let folders = entries.iter().filter(|e| is_folder(e)).count();
    (folders, entries.len() - folders)
}

fn listed(files: &[OsString]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .take(MAX_LISTED)
        .map(|name| chooser::clean_text(&name.to_string_lossy(), 80))
        .collect();
    if files.len() > MAX_LISTED {
        lines.push(format!("… et {} de plus", files.len() - MAX_LISTED));
    }
    lines.join("\n")
}
