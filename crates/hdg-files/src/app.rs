//! Application : état partagé entre les fenêtres, ligne de commande et cycle de vie.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use gio::prelude::*;
use hdg_files_core::bookmarks::{self, Bookmark};
use hdg_files_core::config::{Config, Theme, View};
use hdg_files_core::ops::Step;
use hdg_files_core::probe::{Links, Probe, UI_WAIT, probe};
use hdg_files_core::search::Category;
use serde_json::json;

use crate::bridge::{Bridge, Shell};
use crate::clipboard::Clipboard;
use crate::dialogs::Dialog;
use crate::drops::Dragged;
use crate::jobs::Job;
use crate::location::Location;
use crate::page::{GRID_SIZES, LIST_SIZES};
use crate::preview::Preview;
use crate::protocol::Request;
use crate::sidebar::Sidebar;
use crate::window::Window;
use crate::{Args, actions, clipboard, dbus, drops, menus, preview, theme, thumbs};

pub const APP_ID: &str = "io.github.hdg_zero.Files";
/// Au-delà, les annulations les plus anciennes sont oubliées.
const MAX_UNDO: usize = 100;

/// Changement qui intéresse toutes les fenêtres.
#[derive(Debug, Clone)]
pub enum Event {
    /// Préférences modifiées.
    Config,
    /// Signets, favoris, volumes ou corbeille modifiés.
    Places,
    /// La corbeille s'est vidée ou remplie : seule son icône change.
    TrashIcon,
    /// Contenu du presse-papiers modifié.
    Clipboard,
    /// Pile d'annulation modifiée.
    Undo,
    /// Opérations en cours modifiées.
    Jobs,
    /// Fichiers modifiés par une opération, avec ceux à sélectionner.
    Files { changed: Vec<gio::File>, select: Vec<gio::File> },
}

/// Opération que l'on peut annuler ou rétablir.
#[derive(Clone)]
pub struct Undoable {
    /// Complète « Annuler : … ».
    pub label: String,
    pub steps: Vec<Step>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Idle,
    Running,
    /// Un changement est survenu pendant la lecture en cours : il faudra relire.
    Again,
}

pub struct State {
    /// Absente du sélecteur, qui ne tourne pas comme une application D-Bus.
    pub app: Option<gio::Application>,
    shell: Shell,
    pub config: RefCell<Config>,
    pub bookmarks: RefCell<Vec<Bookmark>>,
    pub starred: RefCell<Vec<String>>,
    /// Adresses coupées, affichées en transparence jusqu'au collage.
    pub cut: RefCell<HashSet<String>>,
    pub clipboard: Clipboard,
    pub undo: RefCell<Vec<Undoable>>,
    pub redo: RefCell<Vec<Undoable>>,
    pub jobs: RefCell<Vec<Rc<Job>>>,
    pub windows: RefCell<Vec<Rc<Window>>>,
    /// Dernière fenêtre utilisée.
    active: Cell<u64>,
    pub dialogs: RefCell<Vec<Rc<Dialog>>>,
    pub menu: RefCell<Option<menus::Open>>,
    pub dragged: RefCell<Option<Dragged>>,
    pub preview: RefCell<Option<Rc<Preview>>>,
    pub sidebar: Sidebar,
    pub thumbs: thumbs::Loader,
    pub volumes: gio::VolumeMonitor,
    /// Dernier état connu, voir [`State::check_trash`].
    pub trash_full: Cell<bool>,
    trash_check: Cell<Check>,
    save_pending: Cell<bool>,
    /// Écrit les préférences : chaque processus a son fichier.
    persist: fn(&Config) -> std::io::Result<()>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    pub bridge: RefCell<Option<Rc<Bridge>>>,
    /// Garde le programme en vie tant qu'une fenêtre est ouverte.
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    next_id: Cell<u64>,
    failed: Cell<bool>,
}

thread_local! {
    static STATE: RefCell<Option<Rc<State>>> = const { RefCell::new(None) };
}

/// État de l'application. N'existe qu'après le démarrage, dans le thread principal.
pub fn state() -> Rc<State> {
    STATE.with_borrow(|s| s.clone()).expect("état demandé avant le démarrage")
}

/// Envoie un message à l'interface, si elle est là.
pub fn send(message: &impl serde::Serialize) {
    let bridge = state().bridge.borrow().clone();
    if let Some(bridge) = bridge {
        bridge.send(message);
    }
}

/// Numéro jamais réutilisé : une demande en retard ne vise pas un autre objet.
pub fn new_id() -> u64 {
    let state = state();
    state.next_id.set(state.next_id.get() + 1);
    state.next_id.get()
}

/// Transmet un changement à toutes les fenêtres.
pub fn emit(event: &Event) {
    let state = state();
    match event {
        Event::Config => send_config(),
        Event::Places | Event::TrashIcon => state.sidebar.rebuild(),
        Event::Jobs => crate::jobs::publish(),
        _ => {}
    }
    for window in state.windows() {
        for page in window.pages() {
            page.on_event(event);
        }
        window.touch();
    }
}

/// Apparence et préférences dont l'affichage dépend.
fn send_config() {
    let state = state();
    let config = state.config.borrow();
    if config.theme == Theme::System {
        theme::follow_system(state.app.is_some());
    }
    let folder = state.bridge.borrow().as_ref().map(|b| {
        let _ = theme::write_icons(b.folder(), &config);
        crate::bridge::image_url(&b.folder().join(theme::folder_icon(&config)))
    });
    let grid = config.view == View::Grid;
    send(&json!({
        "type": "config",
        "system": config.theme == Theme::System,
        "light": theme::light(),
        "accent": config.accent,
        "folder": folder,
        "ink": theme::folder_ink(&config),
        "grid": grid,
        "size": if grid {
            GRID_SIZES[usize::from(config.grid_zoom)]
        } else {
            LIST_SIZES[usize::from(config.list_zoom)]
        },
        "sort": actions::sort_name(config.sort_by),
        "descending": config.sort_descending,
        "singleClick": config.single_click,
        "sidebar": config.show_sidebar,
        "keys": actions::keys(),
        "categories": Category::ALL.map(|(_, label)| label),
        "dates": crate::window::DATES.map(|(label, _)| label),
    }));
}

/// Traite une demande de l'interface.
pub fn handle(request: Request) {
    let state = state();
    let page = |id: u64| state.windows().iter().find_map(|w| w.page_by_id(id));
    let window = |id: u64| {
        let window = state.window(id);
        if window.is_some() {
            state.active.set(id);
        }
        window
    };
    match request {
        Request::Hello => publish_all(),
        Request::Action { window: id, name } => {
            if let Some(window) = window(id) {
                actions::run(&window, &name);
            }
        }
        Request::CloseWindow { window: id } => with(window(id), |w| w.closed_by_user()),
        // Sans passer par `window` : un redimensionnement n'en fait pas la fenêtre active.
        Request::Resize { window: id, width, height, maximized } => {
            with(state.window(id), |w| w.resized(width, height, maximized));
        }
        Request::ShowSidebar { on } => state.update_config(|c| c.show_sidebar = on),
        Request::SelectTab { window: id, tab } => with(window(id), |w| w.select(tab)),
        Request::CloseTab { window: id, tab } => with(window(id), |w| w.close_tab(tab)),
        Request::MoveTab { tab, window: id, index } => {
            with(window(id), |w| Window::move_tab(tab, w, index));
        }
        Request::DetachTab { tab } => Window::detach_tab(tab),
        Request::OpenPlace { window: id, place, new_tab } => {
            with(window(id), |w| state.sidebar.open(w, place, new_tab));
        }
        Request::EjectPlace { window: id, place } => {
            with(window(id), |w| state.sidebar.eject(w, place));
        }
        Request::RenamePlace { window: id, place } => {
            with(window(id), |w| state.sidebar.rename(w, place));
        }
        Request::MovePlace { place, anchor, after } => state.sidebar.reorder(place, anchor, after),
        Request::OpenSegment { window: id, index } => with(window(id), |w| w.open_segment(index)),
        Request::SubmitPath { window: id, text } => with(window(id), |w| w.submit_path(&text)),
        Request::CompletePath { window: id, text } => with(window(id), |w| w.complete_path(text)),
        Request::OpenSearch { window: id } => with(window(id), |w| w.open_search()),
        Request::Search { window: id, text, category, date, content } => {
            with(window(id), |w| w.search(&text, category, date, content));
        }
        Request::CloseSearch { window: id } => with(window(id), |w| w.close_search()),
        Request::Range { page: id, first, count } => with(page(id), |p| p.set_range(first, count)),
        Request::Press { page: id, index, ctrl, shift } => {
            with(page(id), |p| p.press(index, ctrl, shift));
        }
        Request::Move { page: id, by, columns, rows, extend, keep } => {
            with(page(id), |p| p.step(by, columns, rows, extend, keep));
        }
        Request::Band { page: id, start, add, rows, columns, width } => {
            with(page(id), |p| p.band(start, add, rows, columns, width));
        }
        Request::ClearSelection { page: id } => with(page(id), |p| p.select_none()),
        Request::Open { page: id, index, new_tab } => with(page(id), |p| p.open(index, new_tab)),
        Request::Sort { by } => actions::sort_by_column(&by),
        Request::Menu { window: id, place } => with(window(id), |w| menus::open(w, place)),
        Request::Pick { menu, item } => menus::pick(menu, item),
        Request::SetField { dialog, key, value } => crate::dialogs::set_field(dialog, &key, value),
        Request::Answer { dialog, button } => crate::dialogs::answer(dialog, &button),
        Request::CancelJob { job } => {
            if let Some(job) = state.jobs.borrow().iter().find(|j| j.id == job) {
                job.cancel.cancel();
            }
        }
        Request::Drag { page: id } => with(page(id), drops::start),
        Request::DragEnter { uris, transfer, can_move } => {
            state.dragged.replace(Some(Dragged::new(&uris, transfer, can_move)));
        }
        Request::DragOver { window: id, place, ctrl } => {
            with(window(id), |w| drops::over(w, place, ctrl));
        }
        Request::Drop { window: id, place, ctrl } => {
            with(window(id), |w| drops::receive(w, place, ctrl));
        }
        Request::PreviewStep { by } => preview::step(by),
        Request::PreviewPage { turn, page, width } => preview::page(turn, page, width),
        Request::PreviewClose => preview::close(),
        Request::PreviewOpen => preview::open_shown(),
        Request::PickerName { window: id, text } => {
            with(window(id), |w| with(w.picker(), |p| p.set_typed_name(w, text)));
        }
        Request::PickerFilter { window: id, index } => {
            with(window(id), |w| with(w.picker(), |p| p.set_filter(w, index)));
        }
        Request::PickerChoice { window: id, id: choice, value } => {
            with(window(id), |w| with(w.picker(), |p| p.set_choice(&choice, value)));
        }
    }
}

/// La fenêtre ou l'onglet visé a pu disparaître entre-temps.
fn with<T>(target: Option<T>, run: impl FnOnce(&T)) {
    if let Some(target) = target {
        run(&target);
    }
}

/// Envoie tout l'état à une interface qui vient de démarrer.
fn publish_all() {
    let state = state();
    send_config();
    state.sidebar.publish();
    state.publish_windows();
    for window in state.windows() {
        window.publish();
        for page in window.pages() {
            page.publish_all();
        }
    }
    crate::jobs::publish();
    for dialog in state.dialogs.borrow().iter() {
        dialog.publish();
    }
    preview::publish();
}

/// L'interface s'est arrêtée sans qu'on le lui demande.
pub fn interface_lost(restart: bool) {
    let state = state();
    state.bridge.take();
    if restart && !state.windows.borrow().is_empty() {
        tracing::error!("l'interface s'est arrêtée : elle est relancée");
        if state.start_interface() {
            return;
        }
    } else {
        eprintln!("hdg-files : l'interface ne démarre pas. Détail : HDG_FILES_LOG=info hdg-files");
    }
    state.failed.set(true);
    for window in state.windows() {
        window.close();
    }
}

impl State {
    pub fn windows(&self) -> Vec<Rc<Window>> {
        self.windows.borrow().clone()
    }

    pub fn window(&self, id: u64) -> Option<Rc<Window>> {
        self.windows.borrow().iter().find(|w| w.id == id).cloned()
    }

    /// Le sélecteur lancé par le portail ne modifie aucun fichier.
    pub fn is_manager(&self) -> bool {
        self.shell == Shell::Manager
    }

    pub fn active_window(&self) -> Option<Rc<Window>> {
        self.window(self.active.get()).or_else(|| self.windows.borrow().last().cloned())
    }

    pub fn active_manager(&self) -> Option<Rc<Window>> {
        self.active_window()
            .filter(|w| w.is_manager())
            .or_else(|| self.windows.borrow().iter().rev().find(|w| w.is_manager()).cloned())
    }

    /// Ajoute une fenêtre, et lance l'interface pour la première.
    pub fn add_window(&self, window: Rc<Window>) {
        self.active.set(window.id);
        self.windows.borrow_mut().push(window);
        if self.bridge.borrow().is_none() {
            if !self.start_interface() {
                self.failed.set(true);
            }
        } else {
            self.publish_windows();
        }
    }

    fn start_interface(&self) -> bool {
        if self.hold.borrow().is_none() {
            self.hold.replace(self.app.as_ref().map(|app| app.hold()));
        }
        match Bridge::start(self.shell) {
            Ok(bridge) => {
                self.bridge.replace(Some(bridge));
                true
            }
            Err(error) => {
                eprintln!("hdg-files : {error}");
                self.hold.take();
                false
            }
        }
    }

    /// Retire une fenêtre. Après la dernière, plus rien ne tourne.
    pub fn remove_window(&self, id: u64) {
        self.windows.borrow_mut().retain(|w| w.id != id);
        if self.windows.borrow().is_empty() {
            self.bridge.take();
            self.preview.take();
            self.hold.take();
        } else {
            self.publish_windows();
        }
    }

    pub fn publish_windows(&self) {
        let list: Vec<_> = self.windows.borrow().iter().map(|w| w.frame()).collect();
        send(&json!({ "type": "windows", "list": list }));
    }

    fn failed(&self) -> bool {
        self.failed.get()
    }

    /// Modifie les préférences ; l'écriture sur disque est regroupée.
    pub fn update_config(self: &Rc<Self>, change: impl FnOnce(&mut Config)) {
        let before = self.config.borrow().clone();
        change(&mut self.config.borrow_mut());
        if *self.config.borrow() == before {
            return;
        }
        let after = self.config.borrow().clone();
        if !self.save_pending.replace(true) {
            let state = Rc::clone(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                state.save_config();
            });
        }
        // La taille de la fenêtre ne concerne pas l'affichage des autres.
        let geometry = |c: &Config| Config {
            window_width: 0,
            window_height: 0,
            maximized: false,
            ..c.clone()
        };
        if geometry(&after) != geometry(&before) {
            emit(&Event::Config);
        }
    }

    /// Prend en compte des préférences modifiées par un autre processus, sans les réécrire.
    pub fn replace_config(&self, new: Config) {
        // Un choix fait ici, pas encore enregistré, est plus récent que le fichier.
        if self.save_pending.get() || *self.config.borrow() == new {
            return;
        }
        self.config.replace(new);
        emit(&Event::Config);
    }

    pub fn save_config(&self) {
        if self.save_pending.replace(false)
            && let Err(error) = (self.persist)(&self.config.borrow())
        {
            tracing::warn!(%error, "préférences non enregistrées");
        }
    }

    pub fn push_undo(&self, entry: Undoable) {
        if entry.steps.is_empty() {
            return;
        }
        let mut undo = self.undo.borrow_mut();
        undo.push(entry);
        if undo.len() > MAX_UNDO {
            undo.remove(0);
        }
    }

    pub fn set_bookmarks(&self, list: Vec<Bookmark>) {
        if let Err(error) = bookmarks::save(&list) {
            tracing::warn!(%error, "signets non enregistrés");
        }
        self.bookmarks.replace(list);
        emit(&Event::Places);
    }

    pub fn add_bookmark(&self, file: &gio::File) {
        let uri = file.uri().to_string();
        let mut list = self.bookmarks.borrow().clone();
        if !list.iter().any(|b| b.uri == uri) {
            list.push(Bookmark { uri, label: None });
            self.set_bookmarks(list);
        }
    }

    pub fn is_starred(&self, uri: &str) -> bool {
        self.starred.borrow().iter().any(|s| s == uri)
    }

    pub fn set_starred(&self, uris: &[String], starred: bool) {
        let mut list = self.starred.borrow().clone();
        list.retain(|u| !uris.contains(u));
        if starred {
            list.extend_from_slice(uris);
        }
        self.replace_starred(list);
    }

    fn replace_starred(&self, list: Vec<String>) {
        if let Err(error) = bookmarks::save_starred(&list) {
            tracing::warn!(%error, "favoris non enregistrés");
        }
        self.starred.replace(list);
        emit(&Event::Places);
    }

    /// Signets et favoris suivent les éléments déplacés ou renommés.
    pub fn follow_moves(&self, steps: &[Step]) {
        let mut marks = self.bookmarks.borrow().clone();
        let mut starred = self.starred.borrow().clone();
        for step in steps {
            let Step::Move { from, to } = step else { continue };
            for uri in marks.iter_mut().map(|m| &mut m.uri).chain(starred.iter_mut()) {
                if let Some(moved) = bookmarks::follow_move(uri, from, to) {
                    *uri = moved;
                }
            }
        }
        if marks != *self.bookmarks.borrow() {
            self.set_bookmarks(marks);
        }
        if starred != *self.starred.borrow() {
            self.replace_starred(starred);
        }
    }

    /// Relit en arrière-plan si la corbeille est vide : celle d'un volume lent ou injoignable ne
    /// doit pas retarder l'interface.
    pub fn check_trash(self: &Rc<Self>) {
        if self.trash_check.get() != Check::Idle {
            self.trash_check.set(Check::Again);
            return;
        }
        let state = Rc::clone(self);
        glib::spawn_future_local(async move {
            loop {
                state.trash_check.set(Check::Running);
                let empty = gio::spawn_blocking(hdg_files_core::trash::is_empty).await;
                if state.trash_check.get() == Check::Running {
                    state.trash_check.set(Check::Idle);
                    if let Ok(empty) = empty
                        && state.trash_full.replace(!empty) == empty
                    {
                        emit(&Event::TrashIcon);
                    }
                    break;
                }
            }
        });
    }

    /// Recharge ce qu'une autre application a pu modifier.
    fn watch_files(self: &Rc<Self>) {
        let trash = hdg_files_core::trash::TrashDir::home().files_dir();
        let mut monitors = Vec::new();
        for (path, is_bookmarks) in [(bookmarks::path(), true), (trash, false)] {
            let file = gio::File::for_path(path);
            let Ok(monitor) = file.monitor(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            else {
                continue;
            };
            let state = Rc::downgrade(self);
            let pending = Rc::new(Cell::new(false));
            monitor.connect_changed(move |_, _, _, _| {
                if pending.replace(true) {
                    return;
                }
                let (state, pending) = (state.clone(), Rc::clone(&pending));
                glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                    pending.set(false);
                    let Some(state) = state.upgrade() else { return };
                    if is_bookmarks {
                        let list = bookmarks::load();
                        if list == *state.bookmarks.borrow() {
                            return;
                        }
                        state.bookmarks.replace(list);
                    }
                    emit(&Event::Places);
                });
            });
            monitors.push(monitor);
        }
        self.monitors.replace(monitors);
    }
}

pub fn run() -> glib::ExitCode {
    let app = gio::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE | gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_startup(startup);
    app.connect_activate(|_| {
        open_locations(&[], false);
    });
    app.connect_open(|_, files, _| {
        let locations: Vec<_> = files.iter().cloned().map(Location::for_file).collect();
        open_locations(&locations, true);
    });
    app.connect_command_line(|app, line| {
        let args: Vec<String> =
            line.arguments().iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let Ok(args) = <Args as clap::Parser>::try_parse_from(args) else {
            return glib::ExitCode::from(2);
        };
        run_command(app, &args, &line.cwd().unwrap_or_else(|| PathBuf::from("/")));
        glib::ExitCode::SUCCESS
    });
    app.connect_shutdown(|_| {
        if let Some(state) = STATE.with_borrow(|s| s.clone()) {
            state.save_config();
            state.bridge.take();
        }
    });
    let code = app.run();
    let failed = STATE.with_borrow(|s| s.as_ref().is_some_and(|s| s.failed()));
    if failed { glib::ExitCode::FAILURE } else { code }
}

fn startup(app: &gio::Application) {
    glib::set_application_name("Fichiers");
    let (config, problem) = Config::load();
    if let Some(problem) = problem {
        tracing::warn!("préférences illisibles, valeurs par défaut utilisées : {problem}");
    }
    install_state(Some(app), Shell::Manager, config, Config::save);
    dbus::export(app);
}

/// Crée l'état partagé et suit les volumes et les signets.
pub fn install_state(
    app: Option<&gio::Application>,
    shell: Shell,
    config: Config,
    persist: fn(&Config) -> std::io::Result<()>,
) {
    let state = Rc::new(State {
        app: app.cloned(),
        shell,
        config: RefCell::new(config),
        bookmarks: RefCell::new(bookmarks::load()),
        starred: RefCell::new(bookmarks::load_starred()),
        cut: RefCell::default(),
        clipboard: Clipboard::default(),
        undo: RefCell::default(),
        redo: RefCell::default(),
        jobs: RefCell::default(),
        windows: RefCell::default(),
        active: Cell::new(0),
        dialogs: RefCell::default(),
        menu: RefCell::default(),
        dragged: RefCell::default(),
        preview: RefCell::default(),
        sidebar: Sidebar::default(),
        thumbs: thumbs::Loader::new(),
        volumes: gio::VolumeMonitor::get(),
        trash_full: Cell::new(false),
        trash_check: Cell::new(Check::Idle),
        save_pending: Cell::new(false),
        persist,
        monitors: RefCell::default(),
        bridge: RefCell::default(),
        hold: RefCell::default(),
        next_id: Cell::new(0),
        failed: Cell::new(false),
    });
    STATE.with_borrow_mut(|s| *s = Some(Rc::clone(&state)));
    state.sidebar.build();
    state.watch_files();
    if shell == Shell::Manager {
        clipboard::watch();
    }
    watch_volumes(&state.volumes);
}

fn watch_volumes(monitor: &gio::VolumeMonitor) {
    monitor.connect_mount_added(|_, _| emit(&Event::Places));
    monitor.connect_mount_removed(|_, mount| {
        // Un onglet ouvert sur un volume retiré n'a plus rien à montrer.
        leave(&mount.root());
        emit(&Event::Places);
    });
    monitor.connect_mount_changed(|_, _| emit(&Event::Places));
    monitor.connect_volume_added(|_, _| emit(&Event::Places));
    monitor.connect_volume_removed(|_, _| emit(&Event::Places));
    monitor.connect_volume_changed(|_, _| emit(&Event::Places));
}

/// Ramène au dossier personnel les onglets ouverts sous `root`.
pub fn leave(root: &gio::File) {
    for window in state().windows() {
        for page in window.pages() {
            page.leave(root);
        }
    }
}

fn run_command(app: &gio::Application, args: &Args, cwd: &std::path::Path) {
    if args.quit {
        app.quit();
        return;
    }
    let locations: Vec<_> = args.locations.iter().map(|l| Location::parse(l, cwd)).collect();
    if args.select {
        let files: Vec<_> = locations.iter().filter_map(|l| l.folder().cloned()).collect();
        show_items(&files);
    } else {
        open_locations(&locations, args.new_window);
    }
}

/// Ouvre une fenêtre par emplacement. Sans emplacement ni `new_window`, réutilise l'existante.
pub fn open_locations(locations: &[Location], new_window: bool) {
    let state = state();
    if locations.is_empty() {
        match state.active_manager() {
            Some(window) if !new_window => window.present(),
            _ => {
                Window::open(Location::home(), &[]);
            }
        }
        return;
    }
    for location in locations {
        // Un fichier ordinaire en argument : on montre où il se trouve.
        match location.path() {
            Some(path) if is_other_than_folder(&path) => {
                show_items(&[gio::File::for_path(path)]);
            }
            _ => {
                Window::open(location.clone(), &[]);
            }
        }
    }
}

/// Un volume qui ne répond pas est ouvert comme un dossier : la page attendra sans tout figer.
fn is_other_than_folder(path: &std::path::Path) -> bool {
    match probe(path, Links::Follow, UI_WAIT) {
        Probe::Found(metadata) => !metadata.is_dir(),
        // Un lien cassé existe : on montre où il se trouve.
        Probe::Missing => matches!(probe(path, Links::Keep, UI_WAIT), Probe::Found(_)),
        Probe::Waiting => false,
    }
}

/// Ouvre les dossiers parents et y sélectionne `files`.
pub fn show_items(files: &[gio::File]) {
    let mut groups: Vec<(gio::File, Vec<gio::File>)> = Vec::new();
    for file in files {
        let Some(parent) = file.parent() else {
            Window::open(Location::Folder(file.clone()), &[]);
            continue;
        };
        match groups.iter_mut().find(|(p, _)| p.equal(&parent)) {
            Some((_, list)) => list.push(file.clone()),
            None => groups.push((parent, vec![file.clone()])),
        }
    }
    for (parent, files) in groups {
        Window::open(Location::Folder(parent), &files);
    }
}
