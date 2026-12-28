//! Lecture des métadonnées avec une attente bornée.
//!
//! Un `stat` sur un partage réseau injoignable, ou sur un automontage systemd hors de portée,
//! peut bloquer des dizaines de secondes sans pouvoir être interrompu. L'appel se fait donc dans
//! un thread à part, et l'appelant n'attend que le temps qu'il s'accorde.
//!
//! Une lecture sans réponse est gardée : au plus un thread par chemin reste bloqué, et les
//! demandes suivantes n'attendent plus.
//!
//! [`probe`] relit toujours le disque ; [`probe_recent`] accepte une réponse de quelques secondes.

use std::collections::HashMap;
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Attente maximale dans le thread de l'interface : imperceptible, et très au-dessus du temps de
/// réponse d'un disque local.
pub const UI_WAIT: Duration = Duration::from_millis(50);

/// Âge à partir duquel [`probe_recent`] relit le disque.
const FRESH: Duration = Duration::from_secs(2);

/// Délai pendant lequel l'ancienne réponse sert encore si la relecture tarde. Un volume lent
/// reste ainsi utilisable, et un volume qui vient de disparaître finit par ne plus répondre.
const GRACE: Duration = Duration::from_secs(2);

/// Au-delà, une réponse que personne ne demande est oubliée.
const FORGET: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Links {
    Follow,
    Keep,
}

#[derive(Debug, Clone)]
pub enum Probe {
    Found(Metadata),
    /// Absent ou illisible.
    Missing,
    /// Pas encore de réponse : le volume dort, est lent ou injoignable.
    Waiting,
}

impl Probe {
    pub fn is_waiting(&self) -> bool {
        matches!(self, Self::Waiting)
    }
}

type Key = (PathBuf, Links);
type Read = fn(&Path, Links) -> io::Result<Metadata>;

struct Request {
    started: Instant,
    /// Réponse et date de réception.
    answer: Mutex<Option<(Instant, Option<Metadata>)>>,
    ready: Condvar,
    /// Réponse précédente, `None` si elle manque ou si l'appelant n'en veut pas.
    previous: Option<Option<Metadata>>,
}

impl Request {
    fn is_older_than(&self, age: Duration) -> bool {
        lock(&self.answer).as_ref().is_some_and(|(received, _)| received.elapsed() >= age)
    }

    /// L'attente se compte depuis le début de la lecture : une seconde demande n'attend pas de
    /// nouveau.
    fn wait(&self, wait: Duration) -> Probe {
        let left = wait.saturating_sub(self.started.elapsed());
        let (answer, _) = self
            .ready
            .wait_timeout_while(lock(&self.answer), left, |a| a.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        let previous = self.previous.as_ref().filter(|_| self.started.elapsed() < GRACE);
        match answer.as_ref().map(|(_, metadata)| metadata).or(previous) {
            Some(Some(metadata)) => Probe::Found(metadata.clone()),
            Some(None) => Probe::Missing,
            None => Probe::Waiting,
        }
    }
}

struct Prober {
    read: Read,
    requests: Mutex<HashMap<Key, Arc<Request>>>,
}

impl Prober {
    fn new(read: Read) -> Self {
        Self { read, requests: Mutex::default() }
    }

    /// Accepte une réponse plus récente que `max_age`. Le verrou n'est pas tenu pendant
    /// l'attente : elle ne retarde pas les autres appelants.
    fn probe(&self, path: &Path, links: Links, wait: Duration, max_age: Duration) -> Probe {
        self.request(path, links, max_age).wait(wait)
    }

    fn request(&self, path: &Path, links: Links, max_age: Duration) -> Arc<Request> {
        let mut requests = lock(&self.requests);
        requests.retain(|_, request| !request.is_older_than(FORGET));
        let key = (path.to_path_buf(), links);
        let mut previous = None;
        if let Some(request) = requests.get(&key) {
            if !request.is_older_than(max_age) {
                return Arc::clone(request);
            }
            if !max_age.is_zero() {
                previous = lock(&request.answer).as_ref().map(|(_, metadata)| metadata.clone());
            }
        }
        let request = Arc::new(Request {
            started: Instant::now(),
            answer: Mutex::new(None),
            ready: Condvar::new(),
            previous,
        });
        let (read, path, shared) = (self.read, key.0.clone(), Arc::clone(&request));
        let spawned = std::thread::Builder::new().name("probe".into()).spawn(move || {
            let metadata = read(&path, links).ok();
            *lock(&shared.answer) = Some((Instant::now(), metadata));
            shared.ready.notify_all();
        });
        match spawned {
            Ok(_) => {
                requests.insert(key, Arc::clone(&request));
            }
            // Plus de thread disponible : non gardé, la demande suivante réessaiera.
            Err(error) => tracing::warn!(%error, "lecture de métadonnées impossible"),
        }
        request
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

static PROBER: LazyLock<Prober> = LazyLock::new(|| {
    Prober::new(|path, links| match links {
        Links::Follow => path.metadata(),
        Links::Keep => path.symlink_metadata(),
    })
});

/// Métadonnées actuelles de `path`, en attendant au plus `wait`.
pub fn probe(path: &Path, links: Links, wait: Duration) -> Probe {
    PROBER.probe(path, links, wait, Duration::ZERO)
}

/// Comme [`probe`], pour des demandes répétées : une réponse récente évite de relire le disque.
pub fn probe_recent(path: &Path, links: Links, wait: Duration) -> Probe {
    PROBER.probe(path, links, wait, FRESH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn answers_for_local_files() {
        let tmp = tempfile::tempdir().unwrap();
        let link = tmp.path().join("lien");
        std::os::unix::fs::symlink(tmp.path(), &link).unwrap();
        let wait = Duration::from_secs(10);
        assert!(matches!(probe(&link, Links::Follow, wait), Probe::Found(m) if m.is_dir()));
        assert!(matches!(probe(&link, Links::Keep, wait), Probe::Found(m) if m.is_symlink()));
        assert!(matches!(probe(&tmp.path().join("x"), Links::Keep, wait), Probe::Missing));
    }

    #[test]
    fn dead_volume_blocks_neither_the_caller_nor_other_paths() {
        static READS: AtomicUsize = AtomicUsize::new(0);
        let prober = Prober::new(|path, _| {
            if path == Path::new("/mort") {
                READS.fetch_add(1, Ordering::SeqCst);
                loop {
                    std::thread::park();
                }
            }
            path.metadata()
        });
        let start = Instant::now();
        assert!(prober.probe(Path::new("/mort"), Links::Keep, UI_WAIT, FRESH).is_waiting());
        assert!(start.elapsed() >= UI_WAIT);

        // Le survol continue : ni nouvelle attente, ni nouveau thread.
        let start = Instant::now();
        for _ in 0..1000 {
            assert!(prober.probe(Path::new("/mort"), Links::Keep, UI_WAIT, FRESH).is_waiting());
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        assert_eq!(READS.load(Ordering::SeqCst), 1);
        let other = prober.probe(Path::new("/"), Links::Keep, Duration::from_secs(10), FRESH);
        assert!(matches!(other, Probe::Found(_)));
    }

    #[test]
    fn late_answer_is_used() {
        let prober = Prober::new(|path, _| {
            std::thread::sleep(Duration::from_millis(200));
            path.metadata()
        });
        let root = Path::new("/");
        assert!(prober.probe(root, Links::Keep, Duration::ZERO, FRESH).is_waiting());
        assert!(!prober.probe(root, Links::Keep, Duration::from_secs(10), FRESH).is_waiting());
        assert!(!prober.probe(root, Links::Keep, Duration::ZERO, FRESH).is_waiting());
    }

    #[test]
    fn fresh_probe_sees_a_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("dossier");
        std::fs::create_dir(&dir).unwrap();
        let wait = Duration::from_secs(10);
        assert!(matches!(probe(&dir, Links::Follow, wait), Probe::Found(_)));
        std::fs::remove_dir(&dir).unwrap();
        assert!(matches!(probe(&dir, Links::Follow, wait), Probe::Missing));
    }

    #[test]
    fn previous_answer_covers_a_slow_refresh() {
        static READS: AtomicUsize = AtomicUsize::new(0);
        let prober = Prober::new(|path, _| {
            if READS.fetch_add(1, Ordering::SeqCst) > 0 {
                std::thread::sleep(Duration::from_millis(500));
            }
            path.metadata()
        });
        let age = Duration::from_millis(1);
        let root = Path::new("/");
        let first = prober.probe(root, Links::Keep, Duration::from_secs(10), age);
        assert!(matches!(first, Probe::Found(_)));
        std::thread::sleep(age * 5);
        let second = prober.probe(root, Links::Keep, Duration::ZERO, age);
        assert!(matches!(second, Probe::Found(_)));
        // Sans réponse récente acceptée, la relecture en cours est attendue.
        assert!(prober.probe(root, Links::Follow, Duration::ZERO, Duration::ZERO).is_waiting());
    }
}
