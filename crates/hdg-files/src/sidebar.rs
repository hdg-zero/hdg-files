//! Barre latérale : emplacements, signets, volumes et opérations en cours.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use hdg_files_core::bookmarks::{self, Bookmark};
use hdg_files_core::fsutil;
use hdg_files_core::ops::native_path;
use hdg_files_core::probe::{Links, Probe, UI_WAIT, probe};

use crate::app;
use crate::host::{Host, HostRef};
use crate::location::{Location, USER_DIRS, folder_icon};
use crate::page::{self, Choice, accept_drops};
use crate::window::Window;
use crate::{dialogs, jobs, launch};

/// Signet glissé dans la liste, désigné par son adresse. Un type à part : ni les dossiers ni les
/// autres applications ne le prennent pour un fichier à déplacer.
#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "HdgDraggedBookmark")]
struct Dragged(String);

/// Ce qu'ouvre une ligne.
#[derive(Clone)]
enum Target {
    Place(Location),
    /// Le dossier, et l'adresse telle qu'écrite dans le fichier des signets.
    Bookmark(gio::File, String),
    Mount(gio::Mount),
    Volume(gio::Volume),
}

pub struct Sidebar {
    pub widget: gtk::ScrolledWindow,
    pub jobs: gtk::Revealer,
    jobs_box: gtk::Box,
    list: gtk::ListBox,
    rows: RefCell<Vec<(gtk::ListBoxRow, Target)>>,
    host: HostRef,
    rebuild_pending: Cell<bool>,
}

impl Sidebar {
    pub fn new() -> Rc<Self> {
        let list = gtk::ListBox::builder()
            .css_classes(["sidebar-list"])
            .selection_mode(gtk::SelectionMode::Single)
            .build();
        list.update_property(&[gtk::accessible::Property::Label("Emplacements")]);
        let widget = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .vexpand(true)
            .build();
        let jobs_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .margin_start(10)
            .margin_end(10)
            .margin_bottom(6)
            .build();
        let jobs = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .child(&jobs_box)
            .build();
        let sidebar = Rc::new(Self {
            widget,
            jobs,
            jobs_box,
            list,
            rows: RefCell::default(),
            host: HostRef::default(),
            rebuild_pending: Cell::new(false),
        });
        let weak = Rc::downgrade(&sidebar);
        sidebar.list.connect_row_activated(move |_, row| {
            if let Some(sidebar) = weak.upgrade() {
                let target = sidebar.target_of(row);
                if let Some(target) = target {
                    sidebar.open(&target, false);
                }
            }
        });
        sidebar
    }

    pub fn set_host(self: &Rc<Self>, host: &Rc<dyn Host>) {
        self.host.set(host);
        self.build();
    }

    fn target_of(&self, row: &gtk::ListBoxRow) -> Option<Target> {
        self.rows.borrow().iter().find(|(r, _)| r == row).map(|(_, t)| t.clone())
    }

    /// Reconstruit la liste au prochain tour : les événements de volumes arrivent en rafale.
    pub fn rebuild(self: &Rc<Self>) {
        if self.rebuild_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(sidebar) = weak.upgrade() {
                sidebar.rebuild_pending.set(false);
                sidebar.build();
                let page = sidebar.host.get().and_then(|h| h.page());
                if let Some(page) = page {
                    sidebar.select(&page.location());
                }
            }
        });
    }

    fn build(self: &Rc<Self>) {
        self.rows.borrow_mut().clear();
        self.list.remove_all();
        let state = app::state();

        self.place(Location::home());
        self.place(Location::Recent);
        self.place(Location::Starred);
        let home = glib::home_dir();
        for (dir, name, icon) in USER_DIRS {
            // « Modèles » sert aux nouveaux documents, pas à la navigation.
            if dir == glib::UserDirectory::Templates {
                continue;
            }
            // Sur un partage injoignable, le dossier reste affiché : seule son absence le retire.
            let present = |path: &std::path::Path| match probe(path, Links::Follow, UI_WAIT) {
                Probe::Found(metadata) => metadata.is_dir(),
                Probe::Missing => false,
                Probe::Waiting => true,
            };
            if let Some(path) = glib::user_special_dir(dir).filter(|p| *p != home && present(p)) {
                let location = Location::Folder(gio::File::for_path(path));
                self.add(name, icon, Target::Place(location), None);
            }
        }
        // Le sélecteur n'offre pas un fichier supprimé à une application.
        if self.host.manager().is_some() {
            state.check_trash();
            let full = state.trash_full.get();
            let icon = if full { "user-trash-full-symbolic" } else { "user-trash-symbolic" };
            self.add("Corbeille", icon, Target::Place(Location::Trash), None);
        }

        let bookmarks = state.bookmarks.borrow().clone();
        if !bookmarks.is_empty() {
            self.section("Signets");
        }
        for bookmark in bookmarks {
            let file = gio::File::for_uri(&bookmark.uri);
            self.add(
                &bookmark.name(),
                folder_icon(&file),
                Target::Bookmark(file, bookmark.uri),
                None,
            );
        }

        self.section("Appareils");
        self.place(Location::Folder(gio::File::for_path("/")));
        self.volumes(&state.volumes);
        self.section("Réseau");
        self.place(Location::Folder(gio::File::for_uri("network:///")));
    }

    fn volumes(self: &Rc<Self>, monitor: &gio::VolumeMonitor) {
        let mut seen: Vec<gio::Mount> = Vec::new();
        for volume in monitor.volumes() {
            let icon = symbolic(&volume.symbolic_icon(), "drive-harddisk-symbolic");
            match volume.get_mount() {
                Some(mount) => {
                    let eject = self.unmount_button(&mount);
                    self.add(&volume.name(), &icon, Target::Mount(mount.clone()), eject);
                    seen.push(mount);
                }
                None => self.add(&volume.name(), &icon, Target::Volume(volume), None),
            }
        }
        // Montages sans volume : partages réseau, images disque.
        for mount in monitor.mounts() {
            if !mount.is_shadowed() && !seen.contains(&mount) {
                let icon = symbolic(&mount.symbolic_icon(), "folder-remote-symbolic");
                let eject = self.unmount_button(&mount);
                self.add(&mount.name(), &icon, Target::Mount(mount), eject);
            }
        }
    }

    fn section(&self, title: &str) {
        let label =
            gtk::Label::builder().label(title).xalign(0.0).css_classes(["sidebar-section"]).build();
        let row = gtk::ListBoxRow::builder()
            .child(&label)
            .selectable(false)
            .activatable(false)
            .can_target(false)
            .focusable(false)
            .build();
        self.list.append(&row);
    }

    fn place(self: &Rc<Self>, location: Location) {
        let (title, icon) = (location.title(), location.icon());
        self.add(&title, icon, Target::Place(location), None);
    }

    fn add(self: &Rc<Self>, title: &str, icon: &str, target: Target, end: Option<gtk::Button>) {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 11);
        content.append(&gtk::Image::from_icon_name(icon));
        let label = gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Middle)
            .build();
        content.append(&label);
        if let Some(end) = end {
            content.append(&end);
        }
        let row = gtk::ListBoxRow::builder().child(&content).build();
        row.update_property(&[gtk::accessible::Property::Label(title)]);
        match &target {
            Target::Place(Location::Trash) => self.accept_trash(&row),
            Target::Place(Location::Folder(file)) | Target::Bookmark(file, _) => {
                row.set_tooltip_text(Some(&Location::Folder(file.clone()).text()));
                accept_drops(&row, file.clone(), self.host.clone());
            }
            Target::Mount(mount) => accept_drops(&row, mount.root(), self.host.clone()),
            _ => {}
        }
        if self.host.manager().is_some() {
            self.add_clicks(&row, &target);
            if let Target::Bookmark(file, uri) = &target {
                add_reorder(&row, uri);
                self.add_rename_key(&row, uri);
                mark_missing(&row, file);
            }
        }
        self.list.append(&row);
        self.rows.borrow_mut().push((row, target));
    }

    fn accept_trash(&self, row: &gtk::ListBoxRow) {
        let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::MOVE);
        let host = self.host.clone();
        target.connect_drop(move |_, value, _, _| {
            match (host.manager(), value.get::<gdk::FileList>()) {
                (Some(window), Ok(list)) => {
                    jobs::trash(&window, list.files());
                    true
                }
                _ => false,
            }
        });
        row.add_controller(target);
    }

    fn unmount_button(self: &Rc<Self>, mount: &gio::Mount) -> Option<gtk::Button> {
        if self.host.manager().is_none() || !mount.can_unmount() && !mount.can_eject() {
            return None;
        }
        let button = gtk::Button::builder()
            .icon_name("media-eject-symbolic")
            .tooltip_text(if mount.can_eject() { "Éjecter" } else { "Démonter" })
            .has_frame(false)
            .valign(gtk::Align::Center)
            .build();
        let (weak, mount) = (Rc::downgrade(self), mount.clone());
        button.connect_clicked(move |button| {
            button.set_sensitive(false);
            if let Some(sidebar) = weak.upgrade() {
                sidebar.unmount(mount.clone());
            }
        });
        Some(button)
    }

    fn unmount(self: &Rc<Self>, mount: gio::Mount) {
        let Some(window) = self.host.manager() else { return };
        // Un onglet ouvert sur le volume le garderait occupé.
        let root = mount.root();
        for page in app::state().pages.borrow().clone() {
            page.leave(&root);
        }
        let operation = gtk::MountOperation::new(Some(&window.widget));
        let sidebar = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let flags = gio::MountUnmountFlags::NONE;
            let name = mount.name();
            let result = if mount.can_eject() {
                mount.eject_with_operation_future(flags, Some(&operation)).await
            } else {
                mount.unmount_with_operation_future(flags, Some(&operation)).await
            };
            match result {
                Ok(()) => window.toast(&format!("« {name} » peut être retiré")),
                Err(e) if e.matches(gio::IOErrorEnum::FailedHandled) => {}
                Err(e) => window.toast(&format!("« {name} » reste monté : {}", e.message())),
            }
            if let Some(sidebar) = sidebar.upgrade() {
                sidebar.rebuild();
            }
        });
    }

    fn open(self: &Rc<Self>, target: &Target, new_tab: bool) {
        let Some(host) = self.host.get() else { return };
        let go = move |host: Rc<dyn Host>, location: Location| match Rc::clone(&host).manager() {
            Some(window) if new_tab => {
                window.add_tab(location, false);
            }
            _ => host.navigate(location),
        };
        match target {
            Target::Place(location) => go(host, location.clone()),
            Target::Bookmark(file, _) => go(host, Location::for_file(file.clone())),
            Target::Mount(mount) => go(host, Location::Folder(mount.default_location())),
            Target::Volume(volume) => {
                let volume = volume.clone();
                let operation = gtk::MountOperation::new(Some(&host.toplevel()));
                glib::spawn_future_local(async move {
                    let mounted =
                        volume.mount_future(gio::MountMountFlags::NONE, Some(&operation)).await;
                    match mounted {
                        Err(e) if e.matches(gio::IOErrorEnum::FailedHandled) => {}
                        Err(e) if !e.matches(gio::IOErrorEnum::AlreadyMounted) => {
                            host.toast(&format!("Montage impossible : {}", e.message()));
                        }
                        _ => {
                            if let Some(mount) = volume.get_mount() {
                                go(host, Location::Folder(mount.default_location()));
                            }
                        }
                    }
                });
            }
        }
    }

    fn add_clicks(self: &Rc<Self>, row: &gtk::ListBoxRow, target: &Target) {
        let click = gtk::GestureClick::builder().button(0).build();
        let (weak, target) = (Rc::downgrade(self), target.clone());
        click.connect_pressed(move |gesture, _, x, y| {
            let (Some(sidebar), Some(row)) = (weak.upgrade(), gesture.widget()) else { return };
            match gesture.current_button() {
                gdk::BUTTON_MIDDLE => sidebar.open(&target, true),
                gdk::BUTTON_SECONDARY => sidebar.menu(&row, &target, x, y),
                _ => return,
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        row.add_controller(click);
    }

    /// F2 renomme le signet qui a le clavier.
    fn add_rename_key(self: &Rc<Self>, row: &gtk::ListBoxRow, uri: &str) {
        let (weak, uri) = (Rc::downgrade(self), uri.to_owned());
        let action = gtk::CallbackAction::new(move |_, _| {
            if let Some(window) = weak.upgrade().and_then(|sidebar| sidebar.host.manager()) {
                rename_bookmark(&window, uri.clone());
            }
            glib::Propagation::Stop
        });
        let keys = gtk::ShortcutController::new();
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("F2"),
            Some(action),
        ));
        row.add_controller(keys);
    }

    fn rename(&self, target: &Target) {
        if let (Target::Bookmark(_, uri), Some(window)) = (target, self.host.manager()) {
            rename_bookmark(&window, uri.clone());
        }
    }

    /// Menu contextuel d'une ligne, avec ses propres actions.
    fn menu(self: &Rc<Self>, row: &gtk::Widget, target: &Target, x: f64, y: f64) {
        let group = gio::SimpleActionGroup::new();
        let menu = gio::Menu::new();
        let add = |label: &str, name: &str, run: Box<dyn Fn()>| {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(move |_, _| run());
            group.add_action(&action);
            menu.append(Some(label), Some(&format!("place.{name}")));
        };
        let on = |run: fn(&Rc<Self>, &Target)| -> Box<dyn Fn()> {
            let (weak, target) = (Rc::downgrade(self), target.clone());
            Box::new(move || {
                if let Some(sidebar) = weak.upgrade() {
                    run(&sidebar, &target);
                }
            })
        };
        add("Ouvrir", "open", on(|s, t| s.open(t, false)));
        add("Ouvrir dans un nouvel onglet", "open-tab", on(|s, t| s.open(t, true)));
        match target {
            Target::Bookmark(..) => {
                add("Renommer…", "rename", on(|s, t| s.rename(t)));
                add("Monter", "up", on(|_, t| move_bookmark(t, -1)));
                add("Descendre", "down", on(|_, t| move_bookmark(t, 1)));
                add("Retirer des signets", "remove", on(|_, t| remove_bookmark(t)));
            }
            Target::Mount(mount) => {
                if mount.can_unmount() || mount.can_eject() {
                    let label = if mount.can_eject() { "Éjecter" } else { "Démonter" };
                    let unmount = on(|s, t| {
                        if let Target::Mount(mount) = t {
                            s.unmount(mount.clone());
                        }
                    });
                    add(label, "unmount", unmount);
                }
                if launch::has_hdg_disk() && mount.root().path().is_some() {
                    let analyse = on(|s, t| {
                        if let (Target::Mount(mount), Some(window)) = (t, s.host.manager())
                            && let Some(path) = mount.root().path()
                        {
                            launch::hdg_disk(&window, &path);
                        }
                    });
                    add("Analyser avec hdg-disk", "disk", analyse);
                }
            }
            Target::Place(Location::Trash) => {
                menu.append(Some("Vider la corbeille…"), Some("win.empty-trash"));
            }
            _ => {}
        }
        row.insert_action_group("place", Some(&group));
        page::popup(row, &menu, x, y);
    }

    pub fn select(&self, location: &Location) {
        let rows = self.rows.borrow();
        let row = rows.iter().find(|(_, target)| match target {
            Target::Place(place) => place == location,
            Target::Bookmark(file, _) => location.folder().is_some_and(|f| f.equal(file)),
            Target::Mount(mount) => location.folder().is_some_and(|f| f.equal(&mount.root())),
            Target::Volume(_) => false,
        });
        self.list.select_row(row.map(|(row, _)| row));
    }

    /// Une ligne par opération en cours.
    pub fn update_jobs(&self) {
        let jobs = app::state().jobs.borrow().clone();
        self.jobs.set_reveal_child(!jobs.is_empty());
        // Réutilise les lignes existantes : les recréer ferait perdre le survol des boutons.
        let mut child = self.jobs_box.first_child();
        for job in &jobs {
            let row = match child.take() {
                Some(row) => row,
                None => {
                    let row = job_row();
                    self.jobs_box.append(&row);
                    row.upcast()
                }
            };
            fill_job(&row, job);
            child = row.next_sibling();
        }
        while let Some(extra) = child {
            child = extra.next_sibling();
            self.jobs_box.remove(&extra);
        }
    }
}

fn job_row() -> gtk::Grid {
    let grid = gtk::Grid::builder().column_spacing(8).row_spacing(3).css_classes(["job"]).build();
    let title = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::Middle)
        .build();
    let bar = gtk::ProgressBar::new();
    let detail = gtk::Label::builder()
        .xalign(0.0)
        .css_classes(["caption", "dim-label", "numeric"])
        .ellipsize(pango::EllipsizeMode::Middle)
        .build();
    let cancel = gtk::Button::builder()
        .icon_name("process-stop-symbolic")
        .tooltip_text("Annuler l'opération")
        .has_frame(false)
        .valign(gtk::Align::Center)
        .build();
    cancel.connect_clicked(|button| {
        // La ligne peut servir à une autre opération : le rang donne la bonne.
        let Some(row) = button.parent() else { return };
        let index = std::iter::successors(row.prev_sibling(), gtk::Widget::prev_sibling).count();
        if let Some(job) = app::state().jobs.borrow().get(index) {
            job.cancel.cancel();
        }
    });
    grid.attach(&title, 0, 0, 1, 1);
    grid.attach(&bar, 0, 1, 1, 1);
    grid.attach(&detail, 0, 2, 1, 1);
    grid.attach(&cancel, 1, 0, 1, 3);
    grid
}

fn fill_job(row: &gtk::Widget, job: &jobs::Job) {
    let Some(grid) = row.downcast_ref::<gtk::Grid>() else { return };
    let label = |line| grid.child_at(0, line).and_downcast::<gtk::Label>();
    if let Some(title) = label(0) {
        title.set_label(&job.title);
        title.set_tooltip_text(Some(&job.title));
    }
    if let Some(detail) = label(2) {
        detail.set_label(&job.detail());
    }
    if let Some(bar) = grid.child_at(0, 1).and_downcast::<gtk::ProgressBar>() {
        match job.progress.borrow().fraction() {
            Some(fraction) => bar.set_fraction(fraction),
            None => bar.pulse(),
        }
    }
}

fn symbolic(icon: &gio::Icon, fallback: &str) -> String {
    icon.downcast_ref::<gio::ThemedIcon>()
        .and_then(|i| i.names().first().map(ToString::to_string))
        .unwrap_or_else(|| fallback.to_owned())
}

fn rename_bookmark(window: &Rc<Window>, uri: String) {
    let find = move |list: &[Bookmark]| list.iter().position(|b| b.uri == uri);
    let mut list = app::state().bookmarks.borrow().clone();
    let Some(bookmark) = find(&list).map(|i| list.swap_remove(i)) else { return };
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        let Some(name) = dialogs::ask_bookmark_name(&window.widget, &bookmark).await else {
            return;
        };
        // La liste a pu changer pendant la saisie.
        let state = app::state();
        let mut list = state.bookmarks.borrow().clone();
        if let Some(index) = find(&list) {
            list[index].rename(&name);
            state.set_bookmarks(list);
        }
    });
}

/// Glisser un signet entre deux autres change son rang.
fn add_reorder(row: &gtk::ListBoxRow, uri: &str) {
    let source = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
    let dragged = Dragged(uri.to_owned());
    source.connect_prepare(move |source, _, _| {
        // L'icône seule : la ligne entière cacherait le trait qui montre la place.
        let icon = source.widget().and_then(|row| row.first_child()?.first_child());
        source.set_icon(Some(&gtk::WidgetPaintable::new(icon.as_ref()).current_image()), -10, -10);
        Some(gdk::ContentProvider::for_value(&dragged.to_value()))
    });
    row.add_controller(source);

    let mark = |target: &gtk::DropTarget, after: Option<bool>| {
        if let Some(row) = target.widget() {
            page::set_class(&row, "drop-before", after == Some(false));
            page::set_class(&row, "drop-after", after == Some(true));
        }
    };
    let is_after = |target: &gtk::DropTarget, y: f64| {
        target.widget().is_some_and(|r| y * 2.0 > r.height().into())
    };
    let target = gtk::DropTarget::new(Dragged::static_type(), gdk::DragAction::MOVE);
    target.set_preload(true);
    let anchor = uri.to_owned();
    page::follow_drag(&target, move |target, _, y| match target.value_as::<Dragged>() {
        None => Choice::Waiting,
        Some(dragged) if dragged.0 == anchor => Choice::Action(gdk::DragAction::empty()),
        Some(_) => {
            mark(target, Some(is_after(target, y)));
            Choice::Action(gdk::DragAction::MOVE)
        }
    });
    target.connect_leave(move |target| mark(target, None));
    let anchor = uri.to_owned();
    target.connect_drop(move |target, value, _, y| {
        mark(target, None);
        let Ok(dragged) = value.get::<Dragged>() else { return false };
        let state = app::state();
        let mut list = state.bookmarks.borrow().clone();
        let changed = bookmarks::reorder(&mut list, &dragged.0, &anchor, is_after(target, y));
        if changed {
            state.set_bookmarks(list);
        }
        changed
    });
    row.add_controller(target);
}

/// Estompe un signet dont le dossier n'existe plus. Un partage n'est pas interrogé : chaque
/// ouverture de fenêtre tenterait de le monter.
fn mark_missing(row: &gtk::ListBoxRow, file: &gio::File) {
    let Some(path) = native_path(file) else { return };
    let row = row.downgrade();
    glib::spawn_future_local(async move {
        let text = path.to_string_lossy().into_owned();
        let missing = gio::spawn_blocking(move || {
            fsutil::is_on_local_disk(&path)
                && matches!(probe(&path, Links::Follow, UI_WAIT), Probe::Missing)
        });
        if let (Ok(true), Some(row)) = (missing.await, row.upgrade()) {
            row.add_css_class("missing");
            row.set_tooltip_text(Some(&format!(
                "{text}\nDossier introuvable : déplacé, renommé ou supprimé"
            )));
        }
    });
}

fn move_bookmark(target: &Target, offset: isize) {
    let Target::Bookmark(_, uri) = target else { return };
    let state = app::state();
    let mut list = state.bookmarks.borrow().clone();
    let Some(index) = list.iter().position(|b| b.uri == *uri) else { return };
    if let Some(other) = index.checked_add_signed(offset).filter(|i| *i < list.len()) {
        list.swap(index, other);
        state.set_bookmarks(list);
    }
}

fn remove_bookmark(target: &Target) {
    let Target::Bookmark(_, uri) = target else { return };
    let state = app::state();
    let mut list = state.bookmarks.borrow().clone();
    list.retain(|b| b.uri != *uri);
    state.set_bookmarks(list);
}
