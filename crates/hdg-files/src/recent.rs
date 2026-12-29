//! Fichiers récents, dans la liste partagée par les applications du bureau.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// Au-delà, les plus anciens ne sont plus montrés.
const MAX_SHOWN: usize = 300;

/// Lire puis réécrire la liste doit rester d'un seul tenant.
static WRITING: Mutex<()> = Mutex::new(());

pub fn path() -> PathBuf {
    glib::user_data_dir().join("recently-used.xbel")
}

/// Adresses, de la plus récente à la plus ancienne.
pub fn uris() -> Vec<String> {
    let mut file = glib::BookmarkFile::new();
    if file.load_from_file(path()).is_err() {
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
    dated.truncate(MAX_SHOWN);
    dated.into_iter().map(|(_, uri)| uri).collect()
}

/// Inscrit des fichiers ouverts, `(adresse, type)`. À appeler hors du thread de l'interface.
pub fn add(files: &[(String, String)]) {
    let _lock = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let path = path();
    let mut list = glib::BookmarkFile::new();
    // Une liste illisible n'est pas réécrite : elle appartient aussi aux autres applications.
    if path.exists() && list.load_from_file(&path).is_err() {
        return;
    }
    for (uri, content_type) in files {
        list.set_mime_type(uri, content_type);
        list.add_application(uri, Some("hdg-files"), Some("hdg-files %u"));
        if let Ok(now) = glib::DateTime::now_utc() {
            list.set_visited_date_time(uri, &now);
        }
    }
    if let Err(error) = list.to_file(&path) {
        tracing::warn!(%error, "fichiers récents non enregistrés");
    }
}
