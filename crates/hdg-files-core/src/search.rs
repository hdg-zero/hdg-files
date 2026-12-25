//! Recherche récursive, par nom et au besoin dans le contenu, sans index à maintenir.

use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use gio::prelude::*;
use ignore::{WalkBuilder, WalkState};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::entry::{Entry, is_one_of};
use crate::error::{Result, check};
use crate::listing;
use crate::ops::native_path;

/// Au-delà, affiner la recherche est plus utile qu'une liste plus longue.
pub const MAX_RESULTS: usize = 10_000;
/// Taille maximale d'un fichier dont on lit le contenu.
const MAX_CONTENT: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Category {
    #[default]
    Any,
    Folders,
    Documents,
    Images,
    Audio,
    Video,
    Archives,
    Code,
}

impl Category {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::Any, "Tous les types"),
        (Self::Folders, "Dossiers"),
        (Self::Documents, "Documents"),
        (Self::Images, "Images"),
        (Self::Audio, "Audio"),
        (Self::Video, "Vidéos"),
        (Self::Archives, "Archives"),
        (Self::Code, "Code et texte"),
    ];

    fn matches(self, entry: &Entry) -> bool {
        let is = |parent: &str| gio::content_type_is_a(&entry.content_type, parent);
        match self {
            Self::Any => true,
            Self::Folders => entry.is_dir(),
            _ if entry.is_dir() => false,
            Self::Images => entry.content_type.starts_with("image/"),
            Self::Audio => entry.content_type.starts_with("audio/"),
            Self::Video => entry.content_type.starts_with("video/"),
            Self::Archives => crate::archive::is_archive(&entry.content_type),
            Self::Code => is("text/plain"),
            Self::Documents => {
                is("application/pdf")
                    || is("application/epub+zip")
                    || is("application/rtf")
                    || is("application/msword")
                    || entry.content_type.starts_with("application/vnd.oasis.opendocument")
                    || entry.content_type.starts_with("application/vnd.openxmlformats")
                    || entry.content_type.starts_with("application/vnd.ms-")
                    || is_one_of(&entry.content_type, &["text/plain", "text/markdown"])
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    pub text: String,
    pub in_content: bool,
    pub hidden: bool,
    pub category: Category,
    /// Modifié depuis cette date Unix.
    pub since: Option<i64>,
}

/// Texte comparé sans casse ni accents : « resume » trouve « Résumé ».
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.nfkd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

struct Matcher {
    terms: Vec<String>,
    content: Option<Vec<memchr::memmem::Finder<'static>>>,
    query: Query,
}

impl Matcher {
    fn new(query: &Query) -> Self {
        let terms: Vec<String> = fold(&query.text).split_whitespace().map(Into::into).collect();
        // Le contenu est comparé octet par octet : on couvre les casses usuelles du texte saisi.
        let content = (query.in_content && !query.text.trim().is_empty()).then(|| {
            let text = query.text.trim();
            let mut capitalized = text.to_lowercase();
            if let Some(first) = capitalized.chars().next() {
                capitalized.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
            }
            let mut forms =
                vec![text.to_owned(), text.to_lowercase(), text.to_uppercase(), capitalized];
            forms.sort();
            forms.dedup();
            forms.iter().map(|f| memchr::memmem::Finder::new(f.as_bytes()).into_owned()).collect()
        });
        Self { terms, content, query: query.clone() }
    }

    fn name(&self, name: &str) -> bool {
        let name = fold(name);
        self.terms.iter().all(|term| name.contains(term))
    }

    fn entry(&self, entry: &Entry) -> bool {
        self.query.category.matches(entry)
            && self.query.since.is_none_or(|since| entry.modified >= since)
    }

    fn content(&self, path: &Path, buffer: &mut Vec<u8>) -> bool {
        let Some(finders) = &self.content else {
            return false;
        };
        let Ok(file) = crate::fsutil::open_regular(path) else {
            return false;
        };
        if !file.metadata().is_ok_and(|m| m.len() <= MAX_CONTENT) {
            return false;
        }
        buffer.clear();
        let mut file = file.take(MAX_CONTENT);
        // Un octet nul dans les premiers kilo-octets signale un fichier binaire.
        if file.by_ref().take(8192).read_to_end(buffer).is_err()
            || memchr::memchr(0, buffer).is_some()
            || file.read_to_end(buffer).is_err()
        {
            return false;
        }
        finders.iter().any(|f| f.find(buffer).is_some())
    }
}

/// Cherche sous `root` et passe chaque lot de résultats à `emit`, depuis plusieurs threads.
///
/// Renvoie `true` si la limite [`MAX_RESULTS`] a été atteinte.
pub fn run(
    root: &gio::File,
    query: &Query,
    cancel: &gio::Cancellable,
    emit: &(dyn Fn(Vec<Entry>) + Sync),
) -> Result<bool> {
    let matcher = Matcher::new(query);
    match native_path(root) {
        Some(path) => run_local(&path, &matcher, cancel, emit),
        None => run_remote(root, &matcher, cancel, emit),
    }
}

/// Résultats accumulés par un thread, envoyés par lots.
struct Batch<'a> {
    entries: Vec<Entry>,
    since: std::time::Instant,
    emit: &'a (dyn Fn(Vec<Entry>) + Sync),
}

impl Batch<'_> {
    fn push(&mut self, entry: Entry) {
        self.entries.push(entry);
        if self.entries.len() >= 200 || self.since.elapsed().as_millis() >= 60 {
            self.flush();
        }
    }

    /// Montre un résultat trouvé il y a un moment, même si le suivant se fait attendre.
    fn flush_if_due(&mut self) {
        if !self.entries.is_empty() && self.since.elapsed().as_millis() >= 60 {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if !self.entries.is_empty() {
            (self.emit)(std::mem::take(&mut self.entries));
        }
        self.since = std::time::Instant::now();
    }
}

impl Drop for Batch<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

fn run_local(
    root: &Path,
    matcher: &Matcher,
    cancel: &gio::Cancellable,
    emit: &(dyn Fn(Vec<Entry>) + Sync),
) -> Result<bool> {
    let found = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
    let walker = WalkBuilder::new(root)
        .standard_filters(false)
        .hidden(!matcher.query.hidden)
        .follow_links(false)
        .threads(threads)
        .build_parallel();
    walker.run(|| {
        let mut buffer = Vec::new();
        let found = &found;
        let mut batch = Batch { entries: Vec::new(), since: std::time::Instant::now(), emit };
        Box::new(move |item| {
            if cancel.is_cancelled() || found.load(Ordering::Relaxed) >= MAX_RESULTS {
                return WalkState::Quit;
            }
            batch.flush_if_due();
            let Ok(item) = item else {
                return WalkState::Continue;
            };
            if item.depth() == 0 {
                return WalkState::Continue;
            }
            let regular = item.file_type().is_some_and(|t| t.is_file());
            let named = matcher.name(&item.file_name().to_string_lossy());
            if !named && !(regular && matcher.content.is_some()) {
                return WalkState::Continue;
            }
            // Type et date d'abord : ils évitent de lire le contenu d'un fichier écarté.
            if let Ok(entry) = listing::read_one(&gio::File::for_path(item.path()), cancel)
                && matcher.entry(&entry)
                && (named || matcher.content(item.path(), &mut buffer))
                && found.fetch_add(1, Ordering::Relaxed) < MAX_RESULTS
            {
                batch.push(entry);
            }
            WalkState::Continue
        })
    });
    check(cancel)?;
    Ok(found.load(Ordering::Relaxed) >= MAX_RESULTS)
}

/// Emplacements distants : un seul parcours, pour ne pas saturer la connexion.
fn run_remote(
    root: &gio::File,
    matcher: &Matcher,
    cancel: &gio::Cancellable,
    emit: &(dyn Fn(Vec<Entry>) + Sync),
) -> Result<bool> {
    let mut found = 0;
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        check(cancel)?;
        let read = listing::read_dir(&dir, cancel, |mut batch| {
            batch.retain(|e| matcher.query.hidden || !e.hidden);
            stack.extend(
                batch.iter().filter(|e| e.is_dir() && !e.is_symlink).map(|e| e.file.clone()),
            );
            batch.retain(|e| matcher.name(&e.name) && matcher.entry(e));
            found += batch.len();
            if !batch.is_empty() {
                emit(batch);
            }
            found < MAX_RESULTS
        });
        if read.is_err() {
            check(cancel)?;
        }
        if found >= MAX_RESULTS {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn search(root: &Path, query: &Query) -> Vec<String> {
        let names = Mutex::new(Vec::new());
        run(&gio::File::for_path(root), query, &gio::Cancellable::new(), &|batch| {
            names.lock().unwrap().extend(batch.into_iter().map(|e| e.name));
        })
        .unwrap();
        let mut names = names.into_inner().unwrap();
        names.sort();
        names
    }

    #[test]
    fn folds_case_and_accents() {
        assert_eq!(fold("Résumé ÉTÉ"), "resume ete");
        assert_eq!(fold("ABC"), "abc");
    }

    #[test]
    fn finds_by_name_content_and_category() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        std::fs::create_dir_all(p.join("projets/été")).unwrap();
        std::fs::write(p.join("projets/Résumé 2026.txt"), "Budget annuel").unwrap();
        std::fs::write(p.join("projets/été/resume.png"), b"\x89PNG\0budget").unwrap();
        std::fs::write(p.join(".resume"), "").unwrap();

        let by = |text: &str| Query { text: text.into(), ..Default::default() };
        assert_eq!(search(p, &by("resume")), ["Résumé 2026.txt", "resume.png"]);
        assert_eq!(search(p, &by("2026 résumé")), ["Résumé 2026.txt"]);
        assert_eq!(search(p, &Query { hidden: true, ..by("resume") }).len(), 3);
        assert_eq!(
            search(p, &Query { in_content: true, ..by("budget") }),
            ["Résumé 2026.txt"],
            "les binaires sont ignorés"
        );
        assert_eq!(search(p, &Query { category: Category::Images, ..by("") }), ["resume.png"]);
        assert_eq!(search(p, &Query { category: Category::Folders, ..by("ete") }), ["été"]);
        assert!(search(p, &Query { since: Some(i64::MAX), ..by("resume") }).is_empty());
    }

    #[test]
    fn cancelled_search_stops() {
        let cancel = gio::Cancellable::new();
        cancel.cancel();
        let result = run(&gio::File::for_path("/usr"), &Query::default(), &cancel, &|_| {});
        assert!(result.unwrap_err().is_cancelled());
    }
}
