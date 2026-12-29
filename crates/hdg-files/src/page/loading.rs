//! Remplissage du modèle : lecture du dossier, recherche et surveillance des changements.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gio::prelude::*;
use hdg_files_core::ops::native_path;
use hdg_files_core::probe::{Links, Probe, UI_WAIT, probe};
use hdg_files_core::search::{self, Query};
use hdg_files_core::{Entry, Error, listing, trash};

use super::{Item, Page, Status, compare};
use crate::location::Location;
use crate::thumbs::Thumb;
use crate::{dialogs, recent};

/// Au-delà, relire tout le dossier coûte moins cher que d'appliquer chaque changement.
const MAX_INCREMENTAL: usize = 400;
const FLUSH_DELAY: Duration = Duration::from_millis(120);
const SPINNER_DELAY: Duration = Duration::from_millis(250);
/// Intervalle minimal entre deux tris pendant un chargement.
const REFRESH_DELAY: Duration = Duration::from_millis(100);

enum Message {
    Batch(Vec<Entry>),
    Done(Result<(), Error>),
}

impl Page {
    /// Affiche `location` sans toucher à l'historique.
    pub(super) fn show(&self, location: Location, select: Vec<gio::File>) {
        let old = self.location.replace(location.clone());
        let fresh = old != location || self.is_searching() || self.model.borrow().items.is_empty();
        self.query.replace(None);
        self.pending_select.replace(select.iter().map(|f| f.uri().into()).collect());
        self.start(fresh, move |cancel, emit| read(&location, cancel, emit));
        self.watch();
        if let Some(window) = self.window() {
            window.location_changed(self.id);
        }
    }

    pub fn reload(&self) {
        let query = self.query.borrow().clone();
        let selected: Vec<String> = self.selected_files().iter().map(|f| f.uri().into()).collect();
        if !selected.is_empty() {
            self.pending_select.replace(selected);
        }
        match query {
            Some(query) => self.run_search(query, false),
            None => {
                let location = self.location();
                self.start(false, move |cancel, emit| read(&location, cancel, emit));
            }
        }
    }

    pub fn is_searching(&self) -> bool {
        self.query.borrow().is_some()
    }

    /// Lance une recherche sous le dossier courant, ou revient au dossier si `query` est vide.
    pub fn search(&self, query: Option<Query>) {
        match query {
            Some(query) => {
                self.query.replace(Some(query.clone()));
                self.run_search(query, true);
            }
            None if self.is_searching() => {
                self.query.replace(None);
                let location = self.location();
                self.start(true, move |cancel, emit| read(&location, cancel, emit));
            }
            None => return,
        }
        if let Some(window) = self.window() {
            window.page_changed();
        }
    }

    fn run_search(&self, query: Query, fresh: bool) {
        // Les vues spéciales n'ont pas d'arborescence : on cherche dans le dossier personnel.
        let root = self
            .location()
            .folder()
            .cloned()
            .unwrap_or_else(|| gio::File::for_path(glib::home_dir()));
        self.start(fresh, move |cancel, emit| {
            search::run(&root, &query, cancel, &|b| emit(b)).map(|_| ())
        });
    }

    /// Remplit le modèle depuis un thread. Un chargement précédent est abandonné. Sans `fresh`,
    /// le contenu actuel reste affiché jusqu'à la fin : une relecture ne fait pas sauter la vue.
    fn start(
        &self,
        fresh: bool,
        work: impl FnOnce(&gio::Cancellable, &(dyn Fn(Vec<Entry>) + Sync)) -> Result<(), Error>
        + Send
        + 'static,
    ) {
        self.load.borrow().cancel();
        let cancel = gio::Cancellable::new();
        self.load.replace(cancel.clone());
        self.loading.set(true);
        self.status.replace(Status::List);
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

        let answered = Rc::new(Cell::new(false));
        let (this, spinner, late) = (self.this.clone(), cancel.clone(), answered.clone());
        glib::timeout_add_local_once(SPINNER_DELAY, move || {
            if let Some(page) = this.upgrade()
                && page.loading.get()
                && !spinner.is_cancelled()
                && (page.count() == 0 || page.watch_pending.get() || fresh && !late.get())
            {
                // Sans réponse du volume, l'attente peut durer : les fichiers du dossier
                // précédent ne doivent pas passer pour ceux de celui-ci.
                page.replace_items(Vec::new());
                page.status.replace(Status::Loading);
                page.refresh();
            }
        });

        let this = self.this.clone();
        glib::spawn_future_local(async move {
            // L'ancien contenu reste affiché jusqu'au premier lot : pas de clignotement.
            let mut first = true;
            let mut kept = Vec::new();
            while let Ok(message) = receiver.recv().await {
                let Some(page) = this.upgrade() else { return };
                if cancel.is_cancelled() {
                    return;
                }
                answered.set(true);
                if std::mem::take(&mut first) {
                    // Le dossier vient de répondre : on peut le surveiller sans attendre.
                    if page.watch_pending.get() {
                        page.watch();
                    }
                    if fresh {
                        page.replace_items(Vec::new());
                        page.visit.set(page.visit.get() + 1);
                        page.range.set((0, page.range.get().1));
                    }
                }
                match message {
                    Message::Batch(entries) if fresh => {
                        page.insert(entries);
                        if page.count() == 0 {
                            page.refresh();
                        } else {
                            page.refresh_soon();
                        }
                    }
                    Message::Batch(entries) => kept.extend(entries),
                    Message::Done(result) => {
                        page.loading.set(false);
                        if !fresh {
                            page.replace_items(kept);
                        }
                        page.loaded(result);
                        return;
                    }
                }
            }
        });
    }

    fn insert(&self, entries: Vec<Entry>) {
        let mut model = self.model.borrow_mut();
        for entry in entries {
            let uri = entry.file.uri().to_string();
            if !model.by_uri.contains_key(&uri) {
                let index = model.items.len();
                model.by_uri.insert(uri.clone(), index);
                model.items.push(Item::new(entry, uri));
            }
        }
    }

    /// Remplace tout le contenu. Un élément inchangé garde sa vignette et son décompte.
    fn replace_items(&self, entries: Vec<Entry>) {
        let mut old: HashMap<String, Item> = {
            let mut model = self.model.borrow_mut();
            model.by_uri.clear();
            model.shown.clear();
            model.band.clear();
            (model.cursor, model.anchor, model.selected) = (None, None, 0);
            let items = std::mem::take(&mut model.items);
            if entries.is_empty() {
                return;
            }
            items.into_iter().filter(|i| !i.gone).map(|i| (i.uri.clone(), i)).collect()
        };
        self.insert(entries);
        for item in &mut self.model.borrow_mut().items {
            if let Some(old) = old.remove(&item.uri) {
                item.children = old.children;
                if old.entry.modified == item.entry.modified && old.entry.size == item.entry.size {
                    item.thumb = old.thumb;
                }
            }
        }
    }

    /// Trie et affiche. L'élément attendu est sélectionné dès qu'il est là.
    fn refresh(&self) {
        self.refresh_pending.set(false);
        let start = Instant::now();
        let before = self.cursor();
        self.arrange();
        // Des éléments arrivés avant lui ne chassent pas de l'écran celui qui a le clavier.
        if let Some(rank) = before
            && self.cursor() != before
            && self.on_screen(rank)
        {
            self.reveal.set(true);
        }
        self.refresh_time.set(start.elapsed());
        self.publish_all();
        self.apply_pending_select();
        if let Some(window) = self.window() {
            window.selection_changed();
        }
    }

    fn refresh_soon(&self) {
        if self.refresh_pending.replace(true) {
            return;
        }
        let this = self.this.clone();
        let delay = REFRESH_DELAY.max(self.refresh_time.get() * 4);
        glib::timeout_add_local_once(delay, move || {
            if let Some(page) = this.upgrade()
                && page.refresh_pending.get()
            {
                page.refresh();
            }
        });
    }

    fn loaded(&self, result: Result<(), Error>) {
        match result {
            Ok(()) => {
                self.status.replace(Status::List);
                self.refresh();
                tracing::info!("dossier lu : {} éléments", self.count());
                // Ce qui n'est pas arrivé n'existe pas : une création ultérieure du même nom ne
                // doit pas prendre la sélection.
                self.pending_select.borrow_mut().clear();
            }
            Err(Error::Cancelled) => {}
            Err(Error::NotMounted) => self.mount(),
            Err(error) => {
                self.replace_items(Vec::new());
                self.status.replace(Status::Error(error.to_string()));
                self.refresh();
            }
        }
    }

    /// Monte l'emplacement distant, avec demande d'identifiants si nécessaire, puis recharge.
    fn mount(&self) {
        let Some(folder) = self.location().folder().cloned() else { return };
        self.set_status(Status::Loading);
        let operation = dialogs::mount_operation(self.window().map(|w| w.id));
        let this = self.this.clone();
        glib::spawn_future_local(async move {
            let result = folder
                .mount_enclosing_volume_future(gio::MountMountFlags::NONE, Some(&operation))
                .await;
            let Some(page) = this.upgrade() else { return };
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

    fn watch(&self) {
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
                let this = self.this.clone();
                monitor.connect_changed(move |_, file, other, event| {
                    let Some(page) = this.upgrade() else { return };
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
                let file = gio::File::for_path(recent::path());
                let flags = gio::FileMonitorFlags::NONE;
                let Ok(monitor) = file.monitor_file(flags, gio::Cancellable::NONE) else { return };
                let this = self.this.clone();
                monitor.connect_changed(move |_, _, _, event| {
                    let done = matches!(
                        event,
                        gio::FileMonitorEvent::ChangesDoneHint | gio::FileMonitorEvent::Deleted
                    );
                    if let Some(page) = this.upgrade().filter(|_| done) {
                        page.reload();
                    }
                });
                self.monitors.borrow_mut().push(monitor);
            }
            // Prévenus par Event::Places.
            Location::Trash | Location::Starred => {}
        }
    }

    fn queue_change(&self, file: &gio::File) {
        self.changed.borrow_mut().insert(file.uri().into());
        self.flush_soon();
    }

    fn flush_soon(&self) {
        if self.flush_scheduled.replace(true) {
            return;
        }
        let this = self.this.clone();
        glib::timeout_add_local_once(FLUSH_DELAY, move || {
            if let Some(page) = this.upgrade() {
                page.flush_scheduled.set(false);
                page.flush();
            }
        });
    }

    pub(super) fn files_changed(&self, changed: &[gio::File], select: &[gio::File]) {
        let Some(folder) = self.location().folder().cloned() else {
            return;
        };
        let here = |f: &&gio::File| f.parent().is_some_and(|p| p.equal(&folder));
        let select: Vec<String> = select.iter().filter(here).map(|f| f.uri().into()).collect();
        if !select.is_empty() && !self.is_searching() {
            self.pending_select.replace(select);
            self.apply_pending_select();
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

    fn flush(&self) {
        // Pendant un chargement, la lecture en cours verra peut-être déjà le changement : on
        // attend qu'elle finisse pour ne rien manquer.
        if self.loading.get() {
            if !self.changed.borrow().is_empty() {
                self.flush_soon();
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
        let load = self.load.borrow().clone();
        let this = self.this.clone();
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
            let (Some(page), Ok(read)) = (this.upgrade(), read) else { return };
            // L'onglet a pu changer de dossier pendant la lecture.
            if !load.is_cancelled() {
                page.apply_changes(read);
            }
        });
    }

    fn apply_changes(&self, read: Vec<(String, Option<Entry>)>) {
        let folder = self.location().folder().cloned();
        let searching = self.is_searching();
        let order = self.order.get();
        let mut added = Vec::new();
        let mut arranged = true;
        {
            let mut model = self.model.borrow_mut();
            for (uri, entry) in read {
                let known = model.by_uri.get(&uri).copied();
                match (entry, known) {
                    (Some(entry), Some(index)) => {
                        let item = &mut model.items[index];
                        let old = &item.entry;
                        arranged &=
                            old.hidden == entry.hidden && compare(old, &entry, order).is_eq();
                        item.update(entry);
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
                    (None, Some(index)) => {
                        model.by_uri.remove(&uri);
                        model.items[index].gone = true;
                        arranged = false;
                    }
                    (None, None) => {}
                }
            }
        }
        if added.is_empty() && arranged {
            self.publish_rows();
            self.selection_changed();
            return;
        }
        self.insert(added);
        self.refresh();
    }
}

impl Item {
    fn new(entry: Entry, uri: String) -> Self {
        Self {
            entry,
            uri,
            children: None,
            counted: false,
            thumb: Thumb::None,
            selected: false,
            gone: false,
        }
    }

    fn update(&mut self, entry: Entry) {
        if self.entry.modified != entry.modified || self.entry.size != entry.size {
            self.thumb = Thumb::None;
        }
        self.counted = false;
        self.entry = entry;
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
            read_uris(recent::uris(), cancel, emit);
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
