//! Barre latérale : emplacements, signets, volumes et opérations en cours.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use hdg_files_core::ops::native_path;
use hdg_files_core::probe::{Links, Probe, UI_WAIT, probe};

use crate::host::{Host, HostRef};
use crate::location::{Location, USER_DIRS, folder_icon};
use crate::page::{self, accept_drops, accept_trash};
use crate::window::Window;
use crate::{app, bookmark_row, jobs, launch};

/// Ce qu'ouvre une ligne.
#[derive(Clone)]
enum Target {
    Place(Location),
    /// Le dossier, et l'adresse telle qu'écrite dans le fichier des signets.
    Bookmark(gio::File, String),
    Mount(gio::Mount),
    Volume(gio::Volume),
}

impl PartialEq for Target {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Place(a), Self::Place(b)) => a == b,
            (Self::Bookmark(_, a), Self::Bookmark(_, b)) => a == b,
            (Self::Mount(a), Self::Mount(b)) => a == b,
            (Self::Volume(a), Self::Volume(b)) => a == b,
            _ => false,
        }
    }
}

/// Contenu d'une ligne. Deux lignes égales s'affichent et se comportent de la même façon.
#[derive(Clone, PartialEq)]
enum Line {
    Section(&'static str),
    Entry {
        title: String,
        icon: String,
        target: Target,
        /// Avec un bouton pour démonter ou éjecter.
        ejectable: bool,
    },
}

impl Line {
    fn new(title: impl Into<String>, icon: impl Into<String>, target: Target) -> Self {
        Self::Entry { title: title.into(), icon: icon.into(), target, ejectable: false }
    }

    fn place(location: Location) -> Self {
        Self::new(location.title(), location.icon(), Target::Place(location))
    }

    fn target(&self) -> Option<&Target> {
        match self {
            Self::Section(_) => None,
            Self::Entry { target, .. } => Some(target),
        }
    }
}

pub struct Sidebar {
    pub widget: gtk::ScrolledWindow,
    pub jobs: gtk::Revealer,
    jobs_box: gtk::Box,
    list: gtk::ListBox,
    rows: RefCell<Vec<(gtk::ListBoxRow, Line)>>,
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
        self.rows.borrow().iter().find(|(r, _)| r == row).and_then(|(_, l)| l.target().cloned())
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

    /// Met la liste à jour en ne remplaçant que les lignes qui changent : une ligne survolée ou
    /// visée par un glissement reste en place.
    fn build(self: &Rc<Self>) {
        let lines = self.lines();
        let (start, removed) = {
            let rows = self.rows.borrow();
            let same = |((_, old), new): &(&(gtk::ListBoxRow, Line), &Line)| old == *new;
            let start = rows.iter().zip(&lines).take_while(same).count();
            let end = rows[start..].iter().rev().zip(lines[start..].iter().rev());
            (start, start..rows.len() - end.take_while(same).count())
        };
        let added = start..lines.len() + removed.end - self.rows.borrow().len();
        for (row, _) in self.rows.borrow_mut().drain(removed) {
            self.list.remove(&row);
        }
        for (index, line) in added.clone().zip(&lines[added]) {
            let row = self.row(line);
            self.list.insert(&row, index as i32);
            self.rows.borrow_mut().insert(index, (row, line.clone()));
        }

        let rows = self.rows.borrow();
        let folders = rows.iter().filter_map(|(row, line)| match line.target()? {
            Target::Bookmark(file, _) => Some((row.downgrade(), native_path(file)?)),
            _ => None,
        });
        bookmark_row::mark_missing(folders.collect());
    }

    fn lines(&self) -> Vec<Line> {
        let state = app::state();
        let mut lines = vec![
            Line::place(Location::home()),
            Line::place(Location::Recent),
            Line::place(Location::Starred),
        ];
        let home = glib::home_dir();
        // Sur un partage injoignable, le dossier reste affiché : seule son absence le retire.
        let present = |path: &std::path::Path| match probe(path, Links::Follow, UI_WAIT) {
            Probe::Found(metadata) => metadata.is_dir(),
            Probe::Missing => false,
            Probe::Waiting => true,
        };
        for (dir, name, icon) in USER_DIRS {
            // « Modèles » sert aux nouveaux documents, pas à la navigation.
            if dir == glib::UserDirectory::Templates {
                continue;
            }
            if let Some(path) = glib::user_special_dir(dir).filter(|p| *p != home && present(p)) {
                let location = Location::Folder(gio::File::for_path(path));
                lines.push(Line::new(name, icon, Target::Place(location)));
            }
        }
        // Le sélecteur n'offre pas un fichier supprimé à une application.
        if self.host.manager().is_some() {
            state.check_trash();
            let full = state.trash_full.get();
            let icon = if full { "user-trash-full-symbolic" } else { "user-trash-symbolic" };
            lines.push(Line::new("Corbeille", icon, Target::Place(Location::Trash)));
        }

        let bookmarks = state.bookmarks.borrow();
        if !bookmarks.is_empty() {
            lines.push(Line::Section("Signets"));
        }
        lines.extend(bookmarks.iter().map(|bookmark| {
            let file = gio::File::for_uri(&bookmark.uri);
            let icon = folder_icon(&file);
            Line::new(bookmark.name(), icon, Target::Bookmark(file, bookmark.uri.clone()))
        }));

        lines.push(Line::Section("Appareils"));
        lines.push(Line::place(Location::Folder(gio::File::for_path("/"))));
        self.add_volumes(&state.volumes, &mut lines);
        lines.push(Line::Section("Réseau"));
        lines.push(Line::place(Location::Folder(gio::File::for_uri("network:///"))));
        lines
    }

    fn add_volumes(&self, monitor: &gio::VolumeMonitor, lines: &mut Vec<Line>) {
        let manager = self.host.manager().is_some();
        let mounted = |title: glib::GString, icon: String, mount: gio::Mount| Line::Entry {
            title: title.into(),
            icon,
            ejectable: manager && (mount.can_unmount() || mount.can_eject()),
            target: Target::Mount(mount),
        };
        let mut seen: Vec<gio::Mount> = Vec::new();
        for volume in monitor.volumes() {
            let icon = symbolic(&volume.symbolic_icon(), "drive-harddisk-symbolic");
            match volume.get_mount() {
                Some(mount) => {
                    lines.push(mounted(volume.name(), icon, mount.clone()));
                    seen.push(mount);
                }
                None => lines.push(Line::new(volume.name(), icon, Target::Volume(volume))),
            }
        }
        // Montages sans volume : partages réseau, images disque.
        for mount in monitor.mounts() {
            if !mount.is_shadowed() && !seen.contains(&mount) {
                let icon = symbolic(&mount.symbolic_icon(), "folder-remote-symbolic");
                lines.push(mounted(mount.name(), icon, mount));
            }
        }
    }

    fn row(self: &Rc<Self>, line: &Line) -> gtk::ListBoxRow {
        let (title, icon, target, ejectable) = match line {
            Line::Section(title) => return section_row(title),
            Line::Entry { title, icon, target, ejectable } => (title, icon, target, *ejectable),
        };
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 11);
        content.append(&gtk::Image::from_icon_name(icon));
        let label = gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Middle)
            .build();
        content.append(&label);
        let row = gtk::ListBoxRow::builder().child(&content).build();
        row.update_property(&[gtk::accessible::Property::Label(title)]);
        match target {
            // La liste des machines du réseau n'est pas un dossier où écrire.
            Target::Place(Location::Folder(file)) if file.has_uri_scheme("network") => {}
            Target::Place(Location::Trash) => accept_trash(&row, self.host.clone()),
            Target::Place(Location::Folder(file)) | Target::Bookmark(file, _) => {
                row.set_tooltip_text(Some(&Location::Folder(file.clone()).text()));
                accept_drops(&row, file.clone(), self.host.clone());
            }
            Target::Mount(mount) => {
                if ejectable {
                    content.append(&self.unmount_button(mount));
                }
                accept_drops(&row, mount.root(), self.host.clone());
            }
            _ => {}
        }
        if self.host.manager().is_some() {
            self.add_clicks(&row, target);
            if let Target::Bookmark(_, uri) = target {
                bookmark_row::setup(&row, uri, &self.host);
            }
        }
        row
    }

    fn unmount_button(self: &Rc<Self>, mount: &gio::Mount) -> gtk::Button {
        let button = gtk::Button::builder()
            .icon_name("media-eject-symbolic")
            .tooltip_text(if mount.can_eject() { "Éjecter" } else { "Démonter" })
            .has_frame(false)
            .valign(gtk::Align::Center)
            .build();
        let (weak, mount) = (Rc::downgrade(self), mount.clone());
        button.connect_clicked(move |button| {
            let Some(window) = weak.upgrade().and_then(|sidebar| sidebar.host.manager()) else {
                return;
            };
            button.set_sensitive(false);
            let (button, mount) = (button.clone(), mount.clone());
            glib::spawn_future_local(async move {
                unmount(window, mount).await;
                // La ligne reste si le volume est occupé.
                button.set_sensitive(true);
            });
        });
        button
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
            Target::Bookmark(_, uri) => {
                let with = |run: fn(&str)| -> Box<dyn Fn()> {
                    let uri = uri.clone();
                    Box::new(move || run(&uri))
                };
                let (host, name) = (self.host.clone(), uri.clone());
                let rename = move || {
                    if let Some(window) = host.manager() {
                        bookmark_row::rename(&window, name.clone());
                    }
                };
                add("Renommer…", "rename", Box::new(rename));
                add("Monter", "up", with(|uri| bookmark_row::shift(uri, -1)));
                add("Descendre", "down", with(|uri| bookmark_row::shift(uri, 1)));
                add("Retirer des signets", "remove", with(bookmark_row::remove));
            }
            Target::Mount(mount) => {
                if mount.can_unmount() || mount.can_eject() {
                    let label = if mount.can_eject() { "Éjecter" } else { "Démonter" };
                    let unmount = on(|s, t| {
                        if let (Target::Mount(mount), Some(window)) = (t, s.host.manager()) {
                            glib::spawn_future_local(unmount(window, mount.clone()));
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
        let row = rows.iter().find(|(_, line)| match line.target() {
            Some(Target::Place(place)) => place == location,
            Some(Target::Bookmark(file, _)) => location.folder().is_some_and(|f| f.equal(file)),
            Some(Target::Mount(mount)) => location.folder().is_some_and(|f| f.equal(&mount.root())),
            Some(Target::Volume(_)) | None => false,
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

fn section_row(title: &str) -> gtk::ListBoxRow {
    let label =
        gtk::Label::builder().label(title).xalign(0.0).css_classes(["sidebar-section"]).build();
    gtk::ListBoxRow::builder()
        .child(&label)
        .selectable(false)
        .activatable(false)
        .can_target(false)
        .focusable(false)
        .build()
}

async fn unmount(window: Rc<Window>, mount: gio::Mount) {
    // Un onglet ouvert sur le volume le garderait occupé.
    let root = mount.root();
    for page in app::state().pages.borrow().clone() {
        page.leave(&root);
    }
    let operation = gtk::MountOperation::new(Some(&window.widget));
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
