//! Barre latérale : emplacements, signets et volumes.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gio::prelude::*;
use hdg_files_core::bookmarks::{self, Bookmark};
use hdg_files_core::ops::native_path;
use hdg_files_core::probe::{Links, Probe, UI_WAIT, probe};
use serde_json::json;

use crate::location::{Location, USER_DIRS, folder_icon};
use crate::menus::{Effect, Item, Run};
use crate::window::Window;
use crate::{app, dialogs, launch};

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

#[derive(Clone)]
enum Line {
    Section(&'static str),
    Entry {
        title: String,
        icon: &'static str,
        target: Target,
        /// « Démonter » ou « Éjecter », si c'est possible.
        eject: Option<&'static str>,
    },
}

impl Line {
    fn new(title: impl Into<String>, icon: &'static str, target: Target) -> Self {
        Self::Entry { title: title.into(), icon, target, eject: None }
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

    /// Même ligne, peut-être avec un autre nom.
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Section(a), Self::Section(b)) => a == b,
            _ => self.target().is_some() && self.target() == other.target(),
        }
    }
}

#[derive(Default)]
pub struct Sidebar {
    /// Une ligne garde son numéro tant qu'elle existe : celle qui est survolée reste en place.
    rows: RefCell<Vec<(u32, Line)>>,
    next: Cell<u32>,
    /// Signets dont le dossier local n'existe plus.
    missing: RefCell<HashSet<String>>,
    rebuild_pending: Cell<bool>,
}

impl Sidebar {
    /// Reconstruit la liste au prochain tour : les événements de volumes arrivent en rafale.
    pub fn rebuild(&self) {
        if self.rebuild_pending.replace(true) {
            return;
        }
        glib::idle_add_local_once(|| {
            let state = app::state();
            state.sidebar.rebuild_pending.set(false);
            state.sidebar.build();
            for window in state.windows() {
                window.touch();
            }
        });
    }

    pub fn build(&self) {
        let lines = lines();
        {
            let mut rows = self.rows.borrow_mut();
            let mut old = std::mem::take(&mut *rows);
            for line in lines {
                let known = old.iter().position(|(_, l)| l.is_same(&line));
                let id = known.map(|i| old.swap_remove(i).0).unwrap_or_else(|| {
                    self.next.set(self.next.get() + 1);
                    self.next.get()
                });
                rows.push((id, line));
            }
        }
        self.publish();
        self.find_missing();
    }

    pub fn publish(&self) {
        let missing = self.missing.borrow();
        let rows = self.rows.borrow();
        let list: Vec<_> = rows
            .iter()
            .map(|(id, line)| match line {
                Line::Section(title) => json!({ "id": id, "section": title }),
                Line::Entry { title, icon, target, eject } => {
                    let lost = matches!(target, Target::Bookmark(_, uri) if missing.contains(uri));
                    let mut tip = match target {
                        Target::Place(Location::Folder(file)) | Target::Bookmark(file, _) => {
                            Location::Folder(file.clone()).text()
                        }
                        _ => String::new(),
                    };
                    if lost {
                        tip.push_str("\nDossier introuvable : déplacé, renommé ou supprimé");
                    }
                    json!({
                        "id": id,
                        "title": title,
                        "icon": icon,
                        "tip": tip,
                        "eject": eject,
                        "missing": lost,
                        "bookmark": matches!(target, Target::Bookmark(..)),
                    })
                }
            })
            .collect();
        app::send(&json!({ "type": "sidebar", "list": list }));
    }

    /// Estompe les signets dont le dossier local n'existe plus, et rétablit ceux qui sont revenus.
    fn find_missing(&self) {
        let folders: Vec<(String, PathBuf)> = self
            .rows
            .borrow()
            .iter()
            .filter_map(|(_, line)| match line.target()? {
                Target::Bookmark(file, uri) => Some((uri.clone(), native_path(file)?)),
                _ => None,
            })
            .collect();
        if folders.is_empty() {
            return;
        }
        glib::spawn_future_local(async move {
            let (uris, paths): (Vec<_>, Vec<_>) = folders.into_iter().unzip();
            let missing = gio::spawn_blocking(move || bookmarks::missing(&paths)).await;
            let Ok(missing) = missing else { return };
            let lost = uris.into_iter().zip(missing).filter(|(_, m)| *m).map(|(u, _)| u).collect();
            let state = app::state();
            if state.sidebar.missing.replace(lost) != *state.sidebar.missing.borrow() {
                state.sidebar.publish();
            }
        });
    }

    fn target(&self, id: u32) -> Option<Target> {
        let rows = self.rows.borrow();
        rows.iter().find(|(i, _)| *i == id).and_then(|(_, line)| line.target().cloned())
    }

    /// Dossier d'une ligne, pour y déposer des fichiers.
    pub fn location(&self, id: u32) -> Option<Location> {
        match self.target(id)? {
            Target::Place(location) => Some(location),
            Target::Bookmark(file, _) => Some(Location::Folder(file)),
            Target::Mount(mount) => Some(Location::Folder(mount.root())),
            Target::Volume(_) => None,
        }
    }

    /// Ligne qui correspond à l'emplacement affiché.
    pub fn selected(&self, location: &Location) -> Option<u32> {
        let rows = self.rows.borrow();
        let row = rows.iter().find(|(_, line)| match line.target() {
            Some(Target::Place(place)) => place == location,
            Some(Target::Bookmark(file, _)) => location.folder().is_some_and(|f| f.equal(file)),
            Some(Target::Mount(mount)) => location.folder().is_some_and(|f| f.equal(&mount.root())),
            Some(Target::Volume(_)) | None => false,
        });
        row.map(|(id, _)| *id)
    }

    pub fn open(&self, window: &Rc<Window>, id: u32, new_tab: bool) {
        if let Some(target) = self.target(id) {
            open(window, target, new_tab);
        }
    }

    pub fn eject(&self, window: &Rc<Window>, id: u32) {
        if let Some(Target::Mount(mount)) = self.target(id).filter(|_| window.is_manager()) {
            glib::spawn_future_local(unmount(Rc::clone(window), mount));
        }
    }

    pub fn rename(&self, window: &Rc<Window>, id: u32) {
        if let Some(Target::Bookmark(_, uri)) = self.target(id).filter(|_| window.is_manager()) {
            rename(window, uri);
        }
    }

    /// Glisse un signet avant ou après un autre.
    pub fn reorder(&self, id: u32, anchor: u32, after: bool) {
        if let (Some(Target::Bookmark(_, moved)), Some(Target::Bookmark(_, anchor))) =
            (self.target(id), self.target(anchor))
            && app::state().is_manager()
        {
            edit(|list| bookmarks::reorder(list, &moved, &anchor, after));
        }
    }

    pub fn menu(&self, id: u32) -> Vec<Item> {
        let Some(target) = self.target(id) else { return Vec::new() };
        let add = |label: &str, run: Run| Item::new(label, Effect::Run(run));
        let (here, tab) = (target.clone(), target.clone());
        let mut menu = vec![
            add("Ouvrir", Box::new(|w| open(w, here, false))),
            add("Ouvrir dans un nouvel onglet", Box::new(|w| open(w, tab, true))),
        ];
        match target {
            Target::Bookmark(_, uri) => {
                let (up, down, removed) = (uri.clone(), uri.clone(), uri.clone());
                menu.extend([
                    add("Renommer…", Box::new(|w| rename(w, uri))),
                    add("Monter", Box::new(move |_| shift(&up, -1))),
                    add("Descendre", Box::new(move |_| shift(&down, 1))),
                    add("Retirer des signets", Box::new(move |_| remove(&removed))),
                ]);
            }
            Target::Mount(mount) => {
                let path = mount.root().path();
                if let Some(label) = eject_label(&mount) {
                    let run = |w: &Rc<Window>| {
                        glib::spawn_future_local(unmount(Rc::clone(w), mount));
                    };
                    menu.push(add(label, Box::new(run)));
                }
                if let Some(path) = path.filter(|_| launch::has_hdg_disk()) {
                    let run = move |w: &Rc<Window>| launch::hdg_disk(w, &path);
                    menu.push(add("Analyser avec hdg-disk", Box::new(run)));
                }
            }
            Target::Place(Location::Trash) => {
                menu.push(Item::new("Vider la corbeille…", Effect::Action("empty-trash")));
            }
            _ => {}
        }
        menu
    }
}

fn lines() -> Vec<Line> {
    let state = app::state();
    let mut lines = vec![
        Line::place(Location::home()),
        Line::place(Location::Recent),
        Line::place(Location::Starred),
    ];
    let home = glib::home_dir();
    // Sur un partage injoignable, le dossier reste affiché : seule son absence le retire.
    let present = |path: &Path| match probe(path, Links::Follow, UI_WAIT) {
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
    if state.is_manager() {
        state.check_trash();
        let icon = if state.trash_full.get() { "trash-full" } else { "trash" };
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
    add_volumes(&state.volumes, state.is_manager(), &mut lines);
    // Sans gvfs, GIO ne sait pas parcourir le réseau : l'entrée ne mènerait à rien.
    if gio::Vfs::default().supported_uri_schemes().iter().any(|s| s == "network") {
        lines.push(Line::Section("Réseau"));
        lines.push(Line::place(Location::Folder(gio::File::for_uri("network:///"))));
    }
    lines
}

fn add_volumes(monitor: &gio::VolumeMonitor, manager: bool, lines: &mut Vec<Line>) {
    let mounted = |title: glib::GString, icon: &'static str, mount: gio::Mount| Line::Entry {
        title: title.into(),
        icon,
        eject: eject_label(&mount).filter(|_| manager),
        target: Target::Mount(mount),
    };
    let mut seen: Vec<gio::Mount> = Vec::new();
    for volume in monitor.volumes() {
        let icon = device_icon(&volume.symbolic_icon(), "disk");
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
            let icon = device_icon(&mount.symbolic_icon(), "remote");
            lines.push(mounted(mount.name(), icon, mount));
        }
    }
}

fn eject_label(mount: &gio::Mount) -> Option<&'static str> {
    if mount.can_eject() { Some("Éjecter") } else { mount.can_unmount().then_some("Démonter") }
}

/// Pictogramme d'un appareil, d'après le nom d'icône que donne GIO.
fn device_icon(icon: &gio::Icon, fallback: &'static str) -> &'static str {
    let name = icon
        .downcast_ref::<gio::ThemedIcon>()
        .and_then(|i| i.names().first().map(ToString::to_string))
        .unwrap_or_default();
    icon_for(&name, fallback)
}

fn icon_for(name: &str, fallback: &'static str) -> &'static str {
    let table: [(&[&str], &str); 7] = [
        (&["usb", "removable"], "usb"),
        (&["optical", "cdrom", "dvd"], "disc"),
        (&["phone", "multimedia-player"], "phone"),
        (&["camera"], "camera"),
        (&["flash", "media-"], "sd"),
        (&["remote", "server", "network"], "remote"),
        (&["drive"], "disk"),
    ];
    let found = table.iter().find(|(words, _)| words.iter().any(|w| name.contains(w)));
    found.map_or(fallback, |(_, icon)| icon)
}

fn open(window: &Rc<Window>, target: Target, new_tab: bool) {
    let go = move |window: &Rc<Window>, location: Location| {
        if new_tab && window.is_manager() {
            window.add_tab(location, false);
        } else {
            window.go(location);
        }
    };
    match target {
        Target::Place(location) => go(window, location),
        Target::Bookmark(file, _) => go(window, Location::for_file(file)),
        Target::Mount(mount) => go(window, Location::Folder(mount.default_location())),
        Target::Volume(volume) => {
            let window = Rc::clone(window);
            let operation = dialogs::mount_operation(Some(window.id));
            glib::spawn_future_local(async move {
                let flags = gio::MountMountFlags::NONE;
                match volume.mount_future(flags, Some(&operation)).await {
                    Err(e) if e.matches(gio::IOErrorEnum::FailedHandled) => {}
                    Err(e) if !e.matches(gio::IOErrorEnum::AlreadyMounted) => {
                        window.toast(&format!("Montage impossible : {}", e.message()));
                    }
                    _ => {
                        if let Some(mount) = volume.get_mount() {
                            go(&window, Location::Folder(mount.default_location()));
                        }
                    }
                }
            });
        }
    }
}

async fn unmount(window: Rc<Window>, mount: gio::Mount) {
    // Un onglet ouvert sur le volume le garderait occupé.
    app::leave(&mount.root());
    let operation = dialogs::mount_operation(Some(window.id));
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

/// Modifie la liste des signets. `change` renvoie `false` s'il n'y a rien à enregistrer.
fn edit(change: impl FnOnce(&mut Vec<Bookmark>) -> bool) {
    let state = app::state();
    let mut list = state.bookmarks.borrow().clone();
    if change(&mut list) {
        state.set_bookmarks(list);
    }
}

/// Demande un nouveau nom pour le signet ; son dossier garde le sien.
fn rename(window: &Rc<Window>, uri: String) {
    let bookmark = app::state().bookmarks.borrow().iter().find(|b| b.uri == uri).cloned();
    let Some(bookmark) = bookmark else { return };
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        let Some(name) = dialogs::ask_bookmark_name(&window, &bookmark).await else { return };
        // La liste a pu changer pendant la saisie.
        edit(|list| {
            let found = list.iter_mut().find(|b| b.uri == uri);
            found.map(|bookmark| bookmark.rename(&name)).is_some()
        });
    });
}

/// Monte ou descend le signet d'un rang.
fn shift(uri: &str, offset: isize) {
    edit(|list| {
        let Some(index) = list.iter().position(|b| b.uri == uri) else { return false };
        let other = index.checked_add_signed(offset).filter(|i| *i < list.len());
        other.map(|other| list.swap(index, other)).is_some()
    });
}

fn remove(uri: &str) {
    edit(|list| {
        let count = list.len();
        list.retain(|b| b.uri != uri);
        list.len() != count
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_icons() {
        assert_eq!(icon_for("drive-removable-media-usb-symbolic", "disk"), "usb");
        assert_eq!(icon_for("drive-harddisk-symbolic", "remote"), "disk");
        assert_eq!(icon_for("media-optical-symbolic", "disk"), "disc");
        assert_eq!(icon_for("folder-remote-symbolic", "disk"), "remote");
        assert_eq!(icon_for("", "disk"), "disk");
    }
}
