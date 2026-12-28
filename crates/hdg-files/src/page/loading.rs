//! Remplissage du modèle : lecture du dossier, recherche et surveillance des changements.

use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::ops::native_path;
use hdg_files_core::probe::{Links, Probe, UI_WAIT, probe};
use hdg_files_core::search::{self, Query};
use hdg_files_core::{Entry, Error, listing, trash};

use super::{Page, compare};
use crate::item::FileItem;
use crate::location::Location;

/// Au-delà, relire tout le dossier coûte moins cher que d'appliquer chaque changement.
const MAX_INCREMENTAL: usize = 400;
const FLUSH_DELAY: Duration = Duration::from_millis(120);
const SPINNER_DELAY: Duration = Duration::from_millis(250);
/// À partir de ce nombre, le tri est étalé pour ne pas figer l'interface.
const INCREMENTAL_SORT: u32 = 20_000;

enum Message {
    Batch(Vec<Entry>),
    Done(Result<(), Error>),
}

impl Page {
    /// Affiche `location` sans toucher à l'historique.
    pub(super) fn show(self: &Rc<Self>, location: Location, select: Vec<gio::File>) {
        self.location.replace(location.clone());
        self.query.replace(None);
        self.pending_select.replace(select.iter().map(|f| f.uri().into()).collect());
        self.columns.adapt(&location, false);
        self.start(move |cancel, emit| read(&location, cancel, emit));
        self.watch();
        if let Some(host) = self.host() {
            host.page_changed(self);
        }
    }

    pub fn reload(self: &Rc<Self>) {
        let query = self.query.borrow().clone();
        let selected: Vec<String> = self.selected_files().iter().map(|f| f.uri().into()).collect();
        if !selected.is_empty() {
            self.pending_select.replace(selected);
        }
        match query {
            Some(query) => self.run_search(query),
            None => {
                let location = self.location();
                self.start(move |cancel, emit| read(&location, cancel, emit));
            }
        }
    }

    pub fn is_searching(&self) -> bool {
        self.query.borrow().is_some()
    }

    /// Lance une recherche sous le dossier courant, ou revient au dossier si `query` est vide.
    pub fn search(self: &Rc<Self>, query: Option<Query>) {
        match query {
            Some(query) => {
                self.query.replace(Some(query.clone()));
                self.columns.adapt(&self.location(), true);
                self.run_search(query);
            }
            None if self.is_searching() => {
                self.query.replace(None);
                self.columns.adapt(&self.location(), false);
                self.reload();
            }
            None => return,
        }
        if let Some(host) = self.host() {
            host.page_changed(self);
        }
    }

    fn run_search(self: &Rc<Self>, query: Query) {
        // Les vues spéciales n'ont pas d'arborescence : on cherche dans le dossier personnel.
        let root = self
            .location()
            .folder()
            .cloned()
            .unwrap_or_else(|| gio::File::for_path(glib::home_dir()));
        self.start(move |cancel, emit| {
            search::run(&root, &query, cancel, &|b| emit(b)).map(|_| ())
        });
    }

    /// Vide le modèle et le remplit depuis un thread. Un chargement précédent est abandonné.
    fn start(
        self: &Rc<Self>,
        work: impl FnOnce(&gio::Cancellable, &(dyn Fn(Vec<Entry>) + Sync)) -> Result<(), Error>
        + Send
        + 'static,
    ) {
        self.load.borrow().cancel();
        let cancel = gio::Cancellable::new();
        self.load.replace(cancel.clone());
        self.loading.set(true);
        self.keep_top.set(true);
        self.changed.borrow_mut().clear();

        let (sender, receiver) = async_channel::unbounded();
        let worker_cancel = cancel.clone();
        std::thread::spawn(move || {
            let batches = sender.clone();
            let emit = move |batch| {
                let _ = batches.send_blocking(Message::Batch(batch));
            };
            let result = work(&worker_cancel, &emit);
            let _ = sender.send_blocking(Message::Done(result));
        });

        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(SPINNER_DELAY, {
            let (weak, cancel) = (weak.clone(), cancel.clone());
            move || {
                if let Some(page) = weak.upgrade()
                    && page.loading.get()
                    && !cancel.is_cancelled()
                    && (page.store.n_items() == 0 || page.watch_pending.get())
                {
                    // Sans réponse du volume, l'attente peut durer : les fichiers du dossier
                    // précédent ne doivent pas passer pour ceux de celui-ci.
                    page.by_uri.borrow_mut().clear();
                    page.store.remove_all();
                    page.stack.set_visible_child_name("loading");
                }
            }
        });

        glib::spawn_future_local(async move {
            // L'ancien contenu reste affiché jusqu'au premier lot : pas de clignotement.
            let mut first = true;
            while let Ok(message) = receiver.recv().await {
                let Some(page) = weak.upgrade() else { return };
                if cancel.is_cancelled() {
                    return;
                }
                if std::mem::take(&mut first) {
                    // Le dossier vient de répondre : on peut le surveiller sans attendre.
                    if page.watch_pending.get() {
                        page.watch();
                    }
                    page.by_uri.borrow_mut().clear();
                    page.store.remove_all();
                }
                match message {
                    Message::Batch(entries) => page.insert(entries),
                    Message::Done(result) => {
                        page.loading.set(false);
                        page.loaded(result);
                        return;
                    }
                }
            }
        });
    }

    fn insert(&self, entries: Vec<Entry>) {
        let mut by_uri = self.by_uri.borrow_mut();
        let items: Vec<FileItem> = entries
            .into_iter()
            .filter_map(|entry| {
                let uri = entry.file.uri().to_string();
                if by_uri.contains_key(&uri) {
                    return None;
                }
                let item = FileItem::new(entry);
                by_uri.insert(uri, item.clone());
                Some(item)
            })
            .collect();
        drop(by_uri);
        self.sorted.set_incremental(self.store.n_items() + items.len() as u32 > INCREMENTAL_SORT);
        self.store.extend_from_slice(&items);
    }

    fn loaded(self: &Rc<Self>, result: Result<(), Error>) {
        match result {
            Ok(()) => {
                self.update_visible_child();
                self.update_pill();
                self.settle();
            }
            Err(Error::Cancelled) => {}
            Err(Error::NotMounted) => self.mount(),
            Err(error) => {
                let retry = gtk::Button::builder()
                    .label("Réessayer")
                    .halign(gtk::Align::Center)
                    .css_classes(["pill"])
                    .build();
                let weak = Rc::downgrade(self);
                retry.connect_clicked(move |_| {
                    if let Some(page) = weak.upgrade() {
                        page.reload();
                    }
                });
                self.show_status(
                    "dialog-error-symbolic",
                    "Impossible d'afficher ce dossier",
                    &error.to_string(),
                    Some(&retry),
                );
            }
        }
    }

    /// Monte l'emplacement distant, avec demande d'identifiants si nécessaire, puis recharge.
    fn mount(self: &Rc<Self>) {
        let Some(folder) = self.location().folder().cloned() else { return };
        self.stack.set_visible_child_name("loading");
        let operation = gtk::MountOperation::new(self.host().map(|h| h.toplevel()).as_ref());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = folder
                .mount_enclosing_volume_future(gio::MountMountFlags::NONE, Some(&operation))
                .await;
            let Some(page) = weak.upgrade() else { return };
            if page.location() != Location::Folder(folder) {
                return;
            }
            match result {
                Err(error) if !error.matches(gio::IOErrorEnum::AlreadyMounted) => {
                    let error = if error.matches(gio::IOErrorEnum::FailedHandled) {
                        Error::msg("Connexion annulée")
                    } else {
                        Error::msg(error.message())
                    };
                    page.loaded(Err(error));
                }
                _ => page.reload(),
            }
        });
    }

    // ── Surveillance ──────────────────────────────────────────────────────────────────────────

    fn watch(self: &Rc<Self>) {
        self.monitors.borrow_mut().clear();
        self.watch_pending.set(false);
        match self.location() {
            Location::Folder(folder) => {
                // Poser la surveillance interroge le volume. S'il ne répond pas, la lecture en
                // cours dira quand il est là.
                let silent = |path| probe(path, Links::Follow, UI_WAIT).is_waiting();
                if native_path(&folder).as_deref().is_some_and(silent) {
                    self.watch_pending.set(true);
                    return;
                }
                let flags = gio::FileMonitorFlags::WATCH_MOVES;
                let Ok(monitor) = folder.monitor_directory(flags, gio::Cancellable::NONE) else {
                    return;
                };
                monitor.set_rate_limit(200);
                let weak = Rc::downgrade(self);
                monitor.connect_changed(move |_, file, other, event| {
                    let Some(page) = weak.upgrade() else { return };
                    // La fin d'écriture arrive avec ChangesDoneHint : inutile de relire avant.
                    if event == gio::FileMonitorEvent::Changed {
                        return;
                    }
                    page.queue_change(file);
                    if let Some(other) = other {
                        page.queue_change(other);
                    }
                });
                self.monitors.borrow_mut().push(monitor);
            }
            Location::Recent => {
                let weak = Rc::downgrade(self);
                let manager = gtk::RecentManager::default();
                let handler = Rc::new(std::cell::Cell::new(None));
                let slot = Rc::clone(&handler);
                let id = manager.connect_changed(move |manager| match weak.upgrade() {
                    Some(page) if page.location() == Location::Recent => page.reload(),
                    // Onglet fermé ou parti ailleurs : on se désabonne.
                    _ => {
                        if let Some(id) = slot.take() {
                            manager.disconnect(id);
                        }
                    }
                });
                handler.set(Some(id));
            }
            // Prévenus par Event::Places.
            Location::Trash | Location::Starred => {}
        }
    }

    fn queue_change(self: &Rc<Self>, file: &gio::File) {
        self.changed.borrow_mut().insert(file.uri().into());
        if self.flush_scheduled.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(FLUSH_DELAY, move || {
            if let Some(page) = weak.upgrade() {
                page.flush_scheduled.set(false);
                page.flush();
            }
        });
    }

    pub(super) fn files_changed(self: &Rc<Self>, changed: &[gio::File], select: &[gio::File]) {
        let Some(folder) = self.location().folder().cloned() else {
            return;
        };
        let here = |f: &&gio::File| f.parent().is_some_and(|p| p.equal(&folder));
        let select: Vec<String> = select.iter().filter(here).map(|f| f.uri().into()).collect();
        if !select.is_empty() && !self.is_searching() {
            self.pending_select.replace(select);
        }
        for file in changed.iter().filter(|f| self.is_searching() || here(f)) {
            self.queue_change(file);
        }
        // Le dossier affiché a lui-même été déplacé, renommé ou supprimé.
        if changed.iter().any(|f| folder.equal(f) || folder.has_prefix(f))
            && native_path(&folder).is_some_and(|p| is_gone(&p))
        {
            self.leave(&folder);
        }
    }

    fn flush(self: &Rc<Self>) {
        // Pendant un chargement, la lecture en cours verra peut-être déjà le changement : on
        // attend qu'elle finisse pour ne rien manquer.
        if self.loading.get() {
            let pending = !self.changed.borrow().is_empty();
            if pending && !self.flush_scheduled.replace(true) {
                let weak = Rc::downgrade(self);
                glib::timeout_add_local_once(FLUSH_DELAY, move || {
                    if let Some(page) = weak.upgrade() {
                        page.flush_scheduled.set(false);
                        page.flush();
                    }
                });
            }
            return;
        }
        let changed = std::mem::take(&mut *self.changed.borrow_mut());
        if changed.is_empty() {
            return;
        }
        if changed.len() > MAX_INCREMENTAL && !self.is_searching() {
            self.reload();
            return;
        }
        let folder = self.location().folder().cloned();
        let searching = self.is_searching();
        let load = self.load.borrow().clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let cancel = load.clone();
            let read = gio::spawn_blocking(move || {
                changed
                    .into_iter()
                    .map(|uri| {
                        let file = gio::File::for_uri(&uri);
                        (uri, listing::read_one(&file, &cancel).ok())
                    })
                    .collect::<Vec<_>>()
            })
            .await;
            let (Some(page), Ok(read)) = (weak.upgrade(), read) else { return };
            // L'onglet a pu changer de dossier pendant la lecture.
            if load.is_cancelled() {
                return;
            }
            let mut added = Vec::new();
            let mut removed = HashSet::new();
            let mut moved = HashSet::new();
            let order = page.order.get();
            for (uri, entry) in read {
                let known = page.by_uri.borrow().get(&uri).cloned();
                match (entry, known) {
                    (Some(entry), Some(item)) => {
                        let same_place = item.with(|old| {
                            old.hidden == entry.hidden && compare(old, &entry, order).is_eq()
                        });
                        item.update(entry);
                        if !same_place {
                            moved.insert(item);
                        }
                    }
                    (Some(entry), None) => {
                        let inside = folder
                            .as_ref()
                            .is_some_and(|f| entry.file.parent().is_some_and(|p| p.equal(f)));
                        // Un résultat de recherche nouveau ne peut pas être jugé ici.
                        if inside && !searching {
                            added.push(entry);
                        }
                    }
                    (None, Some(item)) => {
                        page.by_uri.borrow_mut().remove(&uri);
                        removed.insert(item);
                    }
                    (None, None) => {}
                }
            }
            // Le tri et le filtre ne regardent un élément que si sa position est signalée. Un seul
            // parcours du modèle suffit pour tous.
            if !moved.is_empty() {
                let positions: Vec<u32> = (0..)
                    .zip(page.store.iter::<FileItem>())
                    .filter(|(_, item)| item.as_ref().is_ok_and(|i| moved.contains(i)))
                    .map(|(position, _)| position)
                    .collect();
                for position in positions {
                    page.store.items_changed(position, 1, 1);
                }
            }
            if !removed.is_empty() {
                page.store
                    .retain(|o| o.downcast_ref::<FileItem>().is_none_or(|i| !removed.contains(i)));
            }
            page.insert(added);
            page.update_visible_child();
            page.update_pill();
            page.apply_pending_select();
        });
    }
}

/// Sans réponse du volume, le dossier est supposé présent.
fn is_gone(path: &Path) -> bool {
    match probe(path, Links::Follow, UI_WAIT) {
        Probe::Found(metadata) => !metadata.is_dir(),
        Probe::Missing => true,
        Probe::Waiting => false,
    }
}

fn read(
    location: &Location,
    cancel: &gio::Cancellable,
    emit: &(dyn Fn(Vec<Entry>) + Sync),
) -> Result<(), Error> {
    match location {
        Location::Folder(folder) => listing::read_dir(folder, cancel, |batch| {
            emit(batch);
            true
        }),
        Location::Trash => {
            emit(listing::read_trash(trash::list(), cancel));
            Ok(())
        }
        Location::Starred => {
            read_uris(hdg_files_core::bookmarks::load_starred(), cancel, emit);
            Ok(())
        }
        Location::Recent => {
            read_uris(recent_uris(), cancel, emit);
            Ok(())
        }
    }
}

/// Les éléments disparus sont simplement ignorés.
fn read_uris(uris: Vec<String>, cancel: &gio::Cancellable, emit: &(dyn Fn(Vec<Entry>) + Sync)) {
    let entries = uris
        .iter()
        .filter_map(|uri| listing::read_one(&gio::File::for_uri(uri), cancel).ok())
        .collect();
    emit(entries);
}

/// Fichiers récents de GTK. `GtkRecentManager` n'est utilisable que dans le thread principal :
/// ici on lit directement le fichier qu'il partage.
fn recent_uris() -> Vec<String> {
    let mut file = glib::BookmarkFile::new();
    if file.load_from_file(glib::user_data_dir().join("recently-used.xbel")).is_err() {
        return Vec::new();
    }
    let mut dated: Vec<(i64, String)> = file
        .uris()
        .iter()
        .map(|uri| {
            let visited = file.visited_date_time(uri).map_or(0, |d| d.to_unix());
            (visited, uri.to_string())
        })
        .collect();
    dated.sort_unstable_by(|a, b| b.cmp(a));
    dated.truncate(300);
    dated.into_iter().map(|(_, uri)| uri).collect()
}
