//! Chargement des vignettes : quelques threads, le dernier demandé d'abord.
//!
//! En défilant vite, seules les cellules encore visibles comptent : la file est une pile, et une
//! demande dont la cellule a disparu est abandonnée avant d'être traitée.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use gtk::prelude::*;
use gtk::{gdk, glib};
use hdg_files_core::config::{Config, Thumbnails};
use hdg_files_core::ops::native_path;
use hdg_files_core::thumbnail::{self, Size};
use hdg_files_core::{Entry, Kind};

use crate::item::FileItem;

/// Mémoire accordée aux vignettes. Les plus anciennes hors écran sont oubliées, et relues du cache
/// au besoin.
const MAX_BYTES: usize = 64 * 1024 * 1024;

struct Request {
    id: u64,
    path: PathBuf,
    uri: String,
    modified: i64,
    content_type: String,
    size: Size,
}

type Reply = (u64, Size, Option<(u32, u32, Vec<u8>)>);

/// Vignettes affichées, de la plus ancienne à la plus récente, avec leur poids en octets.
#[derive(Default)]
struct Shown {
    items: VecDeque<(glib::WeakRef<FileItem>, usize)>,
    bytes: usize,
}

struct Queue {
    pending: Mutex<Vec<Request>>,
    ready: Condvar,
}

/// Éléments en attente de leur vignette, par numéro de demande.
type Waiting = Rc<RefCell<Vec<(u64, glib::WeakRef<FileItem>)>>>;

pub struct Loader {
    queue: Arc<Queue>,
    waiting: Waiting,
    next: Cell<u64>,
}

impl Loader {
    pub fn new() -> Self {
        let queue = Arc::new(Queue { pending: Mutex::default(), ready: Condvar::new() });
        let (sender, receiver) = async_channel::unbounded::<Reply>();
        let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 4));
        for _ in 0..threads {
            let (queue, sender) = (Arc::clone(&queue), sender.clone());
            std::thread::spawn(move || work(&queue, &sender));
        }

        let waiting: Waiting = Rc::default();
        let targets = Rc::clone(&waiting);
        glib::spawn_future_local(async move {
            let mut shown = Shown::default();
            while let Ok((id, size, image)) = receiver.recv().await {
                let item = {
                    let mut waiting = targets.borrow_mut();
                    let Some(index) = waiting.iter().position(|(i, _)| *i == id) else { continue };
                    waiting.swap_remove(index).1.upgrade()
                };
                let Some(item) = item else { continue };
                let Some((width, height, data)) = image else {
                    item.mark_thumbnail_failed();
                    continue;
                };
                let bytes = data.len();
                let texture = gdk::MemoryTexture::new(
                    width as i32,
                    height as i32,
                    gdk::MemoryFormat::R8g8b8a8,
                    &glib::Bytes::from_owned(data),
                    width as usize * 4,
                );
                item.show_thumbnail(Some(texture.upcast()), Some(size));
                shown.push(&item, bytes);
            }
        });
        Self { queue, waiting, next: Cell::new(0) }
    }

    /// Demande la vignette de `item`, si son type et les préférences s'y prêtent.
    pub fn request(&self, item: &FileItem, pixels: i32, config: &Config) {
        let size = if pixels > 256 { Size::XLarge } else { Size::Large };
        if item.thumbnail_failed() || item.thumbnail_size().is_some_and(|s| s >= size) {
            return;
        }
        let Some((path, uri, modified, content_type)) = item.with(|e| wanted(e, config)) else {
            return;
        };
        let mut waiting = self.waiting.borrow_mut();
        if waiting.iter().any(|(_, w)| w.upgrade().as_ref() == Some(item)) {
            return;
        }
        let id = self.next.get();
        self.next.set(id + 1);
        waiting.push((id, item.downgrade()));
        let mut pending = self.queue.pending.lock().unwrap_or_else(PoisonError::into_inner);
        pending.push(Request { id, path, uri, modified, content_type, size });
        self.queue.ready.notify_one();
    }

    /// Abandonne une demande qui n'a pas encore commencé.
    pub fn cancel(&self, item: &FileItem) {
        let mut waiting = self.waiting.borrow_mut();
        let Some(index) = waiting.iter().position(|(_, w)| w.upgrade().as_ref() == Some(item))
        else {
            return;
        };
        let id = waiting[index].0;
        let mut pending = self.queue.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(position) = pending.iter().position(|r| r.id == id) {
            pending.remove(position);
            waiting.swap_remove(index);
        }
    }
}

fn wanted(entry: &Entry, config: &Config) -> Option<(PathBuf, String, i64, String)> {
    let allowed = match config.thumbnails {
        Thumbnails::Never => false,
        Thumbnails::Local => native_path(&entry.file).is_some(),
        Thumbnails::Always => true,
    };
    if !allowed
        || entry.kind != Kind::File
        || entry.size == 0
        || entry.size > config.thumbnail_max_mib.saturating_mul(1024 * 1024)
        || !thumbnail::supported(&entry.content_type)
    {
        return None;
    }
    // Un emplacement distant est lu par son montage FUSE, s'il en a un.
    let path = entry.file.path()?;
    Some((path, entry.file.uri().into(), entry.modified, entry.content_type.clone()))
}

impl Shown {
    fn push(&mut self, item: &FileItem, bytes: usize) {
        self.items.push_back((item.downgrade(), bytes));
        self.bytes += bytes;
        for _ in 0..self.items.len() {
            if self.bytes <= MAX_BYTES {
                return;
            }
            let Some((weak, bytes)) = self.items.pop_front() else { return };
            match weak.upgrade() {
                Some(item) if item.is_bound() => {
                    self.items.push_back((weak, bytes));
                    continue;
                }
                Some(item) => item.show_thumbnail(None, None),
                None => {}
            }
            self.bytes -= bytes;
        }
    }
}

fn work(queue: &Queue, sender: &async_channel::Sender<Reply>) {
    let cache = thumbnail::cache_dir();
    loop {
        let request = {
            let mut pending = queue.pending.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                match pending.pop() {
                    Some(request) => break request,
                    None => {
                        pending = queue.ready.wait(pending).unwrap_or_else(PoisonError::into_inner);
                    }
                }
            }
        };
        // Un décodeur peut paniquer sur un fichier corrompu : le thread doit survivre.
        let image = std::panic::catch_unwind(|| {
            thumbnail::load(
                &cache,
                &request.path,
                &request.uri,
                request.modified,
                &request.content_type,
                request.size,
            )
        });
        let reply = match image {
            Ok(Ok(image)) => Some((image.width(), image.height(), image.into_raw())),
            _ => None,
        };
        if sender.send_blocking((request.id, request.size, reply)).is_err() {
            return;
        }
    }
}
