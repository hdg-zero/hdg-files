//! Chargement des vignettes : quelques threads, le dernier demandé d'abord.
//!
//! En défilant vite, seules les lignes encore visibles comptent : la file est une pile, et une
//! demande dont la ligne a disparu est abandonnée avant d'être traitée. L'interface reçoit
//! l'adresse d'un fichier PNG écrit par ce programme, jamais l'image d'origine.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use gio::prelude::*;
use hdg_files_core::config::{Config, Thumbnails};
use hdg_files_core::ops::native_path;
use hdg_files_core::thumbnail::{self, Size};
use hdg_files_core::{Entry, Kind};

use crate::{app, bridge};

/// Vignette d'un élément.
#[derive(Default)]
pub enum Thumb {
    #[default]
    None,
    Ready(Size, String),
    Failed,
}

struct Request {
    page: u64,
    path: PathBuf,
    uri: String,
    modified: i64,
    content_type: String,
    size: Size,
    /// Dossier privé, pour ce que le cache commun ne peut pas recevoir.
    spare: PathBuf,
}

struct Reply {
    page: u64,
    uri: String,
    modified: i64,
    thumb: Thumb,
}

struct Queue {
    pending: Mutex<Vec<Request>>,
    ready: Condvar,
}

/// Demandes en cours : page et adresse.
type Waiting = Rc<RefCell<HashSet<(u64, String)>>>;

pub struct Loader {
    queue: Arc<Queue>,
    waiting: Waiting,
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
        let waiting = Waiting::default();
        let targets = Rc::clone(&waiting);
        glib::spawn_future_local(async move {
            while let Ok(reply) = receiver.recv().await {
                targets.borrow_mut().remove(&(reply.page, reply.uri.clone()));
                let windows = app::state().windows();
                if let Some(page) = windows.iter().find_map(|w| w.page_by_id(reply.page)) {
                    page.set_thumb(&reply.uri, reply.modified, reply.thumb);
                }
            }
        });
        Self { queue, waiting }
    }

    /// Demande la vignette d'un élément, si son type et les préférences s'y prêtent.
    pub fn request(
        &self,
        page: u64,
        uri: &str,
        entry: &Entry,
        thumb: &Thumb,
        pixels: i32,
        config: &Config,
    ) {
        let size = if pixels > 256 { Size::XLarge } else { Size::Large };
        match thumb {
            Thumb::Failed => return,
            Thumb::Ready(known, _) if *known >= size => return,
            _ => {}
        }
        let Some(path) = wanted(entry, config) else { return };
        let bridge = app::state().bridge.borrow().clone();
        let Some(bridge) = bridge else { return };
        if !self.waiting.borrow_mut().insert((page, uri.to_owned())) {
            return;
        }
        let mut pending = self.queue.pending.lock().unwrap_or_else(PoisonError::into_inner);
        pending.push(Request {
            page,
            path,
            uri: uri.to_owned(),
            modified: entry.modified,
            content_type: entry.content_type.clone(),
            size,
            spare: bridge.folder().join("vignettes"),
        });
        self.queue.ready.notify_one();
    }

    /// Abandonne les demandes de `page` pas encore commencées et qui ne sont plus à l'écran.
    pub fn keep(&self, page: u64, visible: &HashSet<String>) {
        let mut waiting = self.waiting.borrow_mut();
        let mut pending = self.queue.pending.lock().unwrap_or_else(PoisonError::into_inner);
        pending.retain(|request| {
            let keep = request.page != page || visible.contains(&request.uri);
            if !keep {
                waiting.remove(&(page, request.uri.clone()));
            }
            keep
        });
    }
}

fn wanted(entry: &Entry, config: &Config) -> Option<PathBuf> {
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
    entry.file.path()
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
        let file = std::panic::catch_unwind(|| {
            thumbnail::file(
                &cache,
                &request.spare,
                &request.path,
                &request.uri,
                request.modified,
                &request.content_type,
                request.size,
            )
        });
        let thumb = match file {
            // La date distingue deux versions de la même vignette, que l'interface garde en mémoire.
            Ok(Ok(file)) => Thumb::Ready(
                request.size,
                format!("{}?{}", bridge::image_url(&file), request.modified),
            ),
            _ => Thumb::Failed,
        };
        let (page, uri, modified) = (request.page, request.uri, request.modified);
        if sender.send_blocking(Reply { page, uri, modified, thumb }).is_err() {
            return;
        }
    }
}
