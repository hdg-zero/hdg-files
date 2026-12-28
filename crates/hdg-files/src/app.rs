//! Application : état partagé entre les fenêtres, ligne de commande et cycle de vie.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::bookmarks::{self, Bookmark};
use hdg_files_core::config::Config;
use hdg_files_core::ops::Step;
use hdg_files_core::probe::{Links, Probe, UI_WAIT, probe};

use crate::jobs::Job;
use crate::location::Location;
use crate::page::Page;
use crate::portal::Picker;
use crate::window::Window;
use crate::{Args, actions, dbus, theme, thumbs};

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
    /// Éléments coupés dans le presse-papiers.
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
    /// Absente du sélecteur, qui n'est pas une application au sens de GTK.
    pub app: Option<adw::Application>,
    /// Actions « app. », communes à toutes les fenêtres.
    pub actions: gio::ActionMap,
    pub config: RefCell<Config>,
    pub bookmarks: RefCell<Vec<Bookmark>>,
    pub starred: RefCell<Vec<String>>,
    /// Adresses coupées, affichées en transparence jusqu'au collage.
    pub cut: RefCell<HashSet<String>>,
    pub undo: RefCell<Vec<Undoable>>,
    pub redo: RefCell<Vec<Undoable>>,
    pub jobs: RefCell<Vec<Rc<Job>>>,
    pub windows: RefCell<Vec<Rc<Window>>>,
    /// Tous les onglets, y compris pendant leur passage d'une fenêtre à l'autre.
    pub pages: RefCell<Vec<Rc<Page>>>,
    /// Fenêtres du sélecteur de fichiers. Toujours vide dans le gestionnaire.
    pub pickers: RefCell<Vec<Rc<Picker>>>,
    pub thumbs: thumbs::Loader,
    pub volumes: gio::VolumeMonitor,
    /// Dernier état connu, voir [`State::check_trash`].
    pub trash_full: Cell<bool>,
    trash_check: Cell<Check>,
    save_pending: Cell<bool>,
    /// Écrit les préférences : chaque processus a son fichier.
    persist: fn(&Config) -> std::io::Result<()>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
}

thread_local! {
    static STATE: RefCell<Option<Rc<State>>> = const { RefCell::new(None) };
}

/// État de l'application. N'existe qu'après le démarrage, dans le thread principal.
pub fn state() -> Rc<State> {
    STATE.with_borrow(|s| s.clone()).expect("état demandé avant le démarrage")
}

/// Transmet un changement à toutes les fenêtres.
pub fn emit(event: &Event) {
    let state = state();
    let pages = state.pages.borrow().clone();
    for page in pages {
        page.on_event(event);
    }
    let windows = state.windows.borrow().clone();
    for window in windows {
        window.on_event(event);
    }
    let pickers = state.pickers.borrow().clone();
    for picker in pickers {
        picker.on_event(event);
    }
}

impl State {
    /// Modifie les préférences ; l'écriture sur disque est regroupée.
    pub fn update_config(self: &Rc<Self>, change: impl FnOnce(&mut Config)) {
        let before = self.config.borrow().clone();
        change(&mut self.config.borrow_mut());
        if *self.config.borrow() == before {
            return;
        }
        let after = self.config.borrow().clone();
        if (after.theme, &after.accent) != (before.theme, &before.accent) {
            theme::apply(&after);
        }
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
            actions::sync_states();
            emit(&Event::Config);
        }
    }

    /// Prend en compte des préférences modifiées par un autre processus, sans les réécrire.
    pub fn replace_config(&self, new: Config) {
        // Un choix fait ici, pas encore enregistré, est plus récent que le fichier.
        if self.save_pending.get() || *self.config.borrow() == new {
            return;
        }
        theme::apply(&new);
        self.config.replace(new);
        actions::sync_states();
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

    pub fn active_window(&self) -> Option<Rc<Window>> {
        let active = self.app.as_ref()?.active_window()?;
        self.windows
            .borrow()
            .iter()
            .find(|w| w.widget.upcast_ref::<gtk::Window>() == &active)
            .cloned()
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
    let app = adw::Application::builder()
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
        handle(app, &args, &line.cwd().unwrap_or_else(|| PathBuf::from("/")));
        glib::ExitCode::SUCCESS
    });
    app.connect_shutdown(|_| {
        if let Some(state) = STATE.with_borrow(|s| s.clone()) {
            state.save_config();
        }
    });
    app.run()
}

fn startup(app: &adw::Application) {
    glib::set_application_name("Fichiers");
    gtk::Window::set_default_icon_name(APP_ID);
    let (config, problem) = Config::load();
    if let Some(problem) = problem {
        tracing::warn!("préférences illisibles, valeurs par défaut utilisées : {problem}");
    }
    install_state(Some(app), app.upcast_ref(), config, Config::save);
    actions::setup(app);
    dbus::export(app);
}

/// Crée l'état partagé et suit les volumes et les signets.
pub fn install_state(
    app: Option<&adw::Application>,
    actions: &gio::ActionMap,
    config: Config,
    persist: fn(&Config) -> std::io::Result<()>,
) {
    theme::apply(&config);
    let state = Rc::new(State {
        app: app.cloned(),
        actions: actions.clone(),
        config: RefCell::new(config),
        bookmarks: RefCell::new(bookmarks::load()),
        starred: RefCell::new(bookmarks::load_starred()),
        cut: RefCell::default(),
        undo: RefCell::default(),
        redo: RefCell::default(),
        jobs: RefCell::default(),
        windows: RefCell::default(),
        pages: RefCell::default(),
        pickers: RefCell::default(),
        thumbs: thumbs::Loader::new(),
        volumes: gio::VolumeMonitor::get(),
        trash_full: Cell::new(false),
        trash_check: Cell::new(Check::Idle),
        save_pending: Cell::new(false),
        persist,
        monitors: RefCell::default(),
    });
    STATE.with_borrow_mut(|s| *s = Some(Rc::clone(&state)));
    state.watch_files();
    watch_volumes(&state.volumes);
}

fn watch_volumes(monitor: &gio::VolumeMonitor) {
    monitor.connect_mount_added(|_, _| emit(&Event::Places));
    monitor.connect_mount_removed(|_, mount| {
        // Un onglet ouvert sur un volume retiré n'a plus rien à montrer.
        let root = mount.root();
        for page in state().pages.borrow().clone() {
            page.leave(&root);
        }
        emit(&Event::Places);
    });
    monitor.connect_mount_changed(|_, _| emit(&Event::Places));
    monitor.connect_volume_added(|_, _| emit(&Event::Places));
    monitor.connect_volume_removed(|_, _| emit(&Event::Places));
    monitor.connect_volume_changed(|_, _| emit(&Event::Places));
}

fn handle(app: &adw::Application, args: &Args, cwd: &std::path::Path) {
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
        let existing = state.active_window().or_else(|| state.windows.borrow().last().cloned());
        match existing {
            Some(window) if !new_window => window.widget.present(),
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
