//! Lignes envoyées à l'interface : celles qui sont à l'écran, et rien d'autre.

use std::collections::HashSet;
use std::time::Duration;

use gio::prelude::*;
use hdg_files_core::config::{Theme, View};
use hdg_files_core::ops::native_path;
use hdg_files_core::{Entry, Kind, format, listing};
use serde::Serialize;
use serde_json::json;

use super::{GRID_SIZES, Item, LIST_SIZES, Page, kind_name, time};
use crate::location;
use crate::thumbs::Thumb;
use crate::{app, clipboard};

/// Les vignettes et les décomptes arrivent un par un : on regroupe leur affichage.
const GROUP: Duration = Duration::from_millis(16);
/// Plus de lignes qu'un écran n'en montre : une demande démesurée est ramenée à cela.
const MAX_ROWS: usize = 3000;

#[derive(Serialize)]
struct Row<'a> {
    name: &'a str,
    /// Dossier, ou famille du fichier pour son pictogramme.
    icon: &'a str,
    folder: bool,
    /// Noms d'icônes du thème du système, si c'est lui qui s'applique.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    themed: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thumb: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    emblem: Option<&'static str>,
    /// Coupé ou caché : affiché en transparence.
    faded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    cells: Option<Cells>,
}

/// Colonnes de la vue en liste.
#[derive(Serialize)]
struct Cells {
    place: String,
    size: String,
    kind: String,
    modified: String,
}

impl Page {
    pub fn set_range(&self, first: usize, count: usize) {
        let range = (first, count.min(MAX_ROWS));
        self.revealed.set(false);
        if self.range.replace(range) != range {
            self.publish_rows();
            self.publish_marks();
        }
    }

    /// La ligne est-elle à l'écran, ou l'interface est-elle en train de l'y amener ?
    pub(super) fn on_screen(&self, rank: usize) -> bool {
        let (first, count) = self.range.get();
        self.revealed.get() || (first..first + count).contains(&rank)
    }

    /// Renvoie les lignes à l'écran au prochain regroupement.
    pub(super) fn publish_rows_soon(&self) {
        if self.rows_pending.replace(true) {
            return;
        }
        let this = self.this.clone();
        glib::timeout_add_local_once(GROUP, move || {
            if let Some(page) = this.upgrade()
                && page.rows_pending.get()
            {
                page.publish_rows();
            }
        });
    }

    pub(super) fn publish_rows(&self) {
        self.rows_pending.set(false);
        if !self.is_shown() {
            return;
        }
        let state = app::state();
        let (first, count) = self.range.get();
        let list = state.config.borrow().view == View::List;
        self.request_details(first, count);
        let model = self.model.borrow();
        let shown = model.shown.iter().skip(first).take(count);
        let rows: Vec<_> = shown.map(|i| self.row(&model.items[*i], list)).collect();
        app::send(&json!({ "type": "rows", "page": self.id, "first": first, "rows": rows }));
    }

    fn row<'a>(&self, item: &'a Item, list: bool) -> Row<'a> {
        let state = app::state();
        let entry = &item.entry;
        let config = state.config.borrow();
        Row {
            name: &entry.name,
            icon: icon(entry),
            folder: entry.is_dir(),
            themed: if config.theme == Theme::System { themed(entry) } else { Vec::new() },
            thumb: match &item.thumb {
                Thumb::Ready(_, url) => Some(url.clone()),
                _ => None,
            },
            emblem: emblem(entry, &item.uri),
            faded: entry.hidden || state.cut.borrow().contains(&item.uri),
            cells: list.then(|| self.cells(item)),
        }
    }

    fn cells(&self, item: &Item) -> Cells {
        let entry = &item.entry;
        let size = match entry.kind {
            Kind::Directory => {
                item.children.map(|n| format::count(n, "élément", "éléments")).unwrap_or_default()
            }
            Kind::File => format::size(entry.size),
            _ => "—".into(),
        };
        Cells {
            place: self.place(entry),
            size,
            kind: kind_name(entry),
            modified: format::date(time(entry)),
        }
    }

    /// Dossier contenant l'élément, relatif à la recherche en cours quand c'est possible.
    fn place(&self, entry: &Entry) -> String {
        if let Some(trash) = &entry.trash {
            let parent = trash.original.parent().map(|p| p.to_string_lossy().into_owned());
            return shorten(parent.unwrap_or_default());
        }
        let Some(parent) = entry.file.parent() else { return String::new() };
        if let Some(folder) = self.location.borrow().folder() {
            if folder.equal(&parent) {
                return "Ici".into();
            }
            if let Some(relative) = folder.relative_path(&parent) {
                return relative.to_string_lossy().into_owned();
            }
        }
        shorten(clipboard::paths_text(&[parent]))
    }

    /// Demande les vignettes et les décomptes de ce qui est à l'écran, et abandonne les autres.
    fn request_details(&self, first: usize, count: usize) {
        let state = app::state();
        let config = state.config.borrow().clone();
        let (pixels, list) = match config.view {
            View::Grid => (GRID_SIZES[usize::from(config.grid_zoom)], false),
            View::List => (LIST_SIZES[usize::from(config.list_zoom)], true),
        };
        let mut model = self.model.borrow_mut();
        let model = &mut *model;
        let mut visible = HashSet::new();
        let mut folders = Vec::new();
        for index in model.shown.iter().skip(first).take(count) {
            let item = &mut model.items[*index];
            visible.insert(item.uri.clone());
            if list && item.entry.kind == Kind::Directory && !item.counted {
                item.counted = true;
                if let Some(path) = native_path(&item.entry.file) {
                    folders.push((item.uri.clone(), path));
                }
            }
        }
        state.thumbs.keep(self.id, &visible);
        for index in model.shown.iter().skip(first).take(count) {
            let item = &model.items[*index];
            state.thumbs.request(self.id, &item.uri, &item.entry, &item.thumb, pixels, &config);
        }
        if folders.is_empty() {
            return;
        }
        let (this, hidden) = (self.this.clone(), config.show_hidden);
        glib::spawn_future_local(async move {
            let counts = gio::spawn_blocking(move || {
                let count = |path: std::path::PathBuf| listing::count_children(&path, hidden);
                folders.into_iter().map(|(uri, path)| (uri, count(path))).collect::<Vec<_>>()
            })
            .await;
            let (Some(page), Ok(counts)) = (this.upgrade(), counts) else { return };
            {
                let mut model = page.model.borrow_mut();
                for (uri, count) in counts {
                    if let Some(index) = model.by_uri.get(&uri).copied() {
                        model.items[index].children = count;
                    }
                }
            }
            page.publish_rows_soon();
        });
    }

    /// Une vignette est prête, ou ne le sera jamais. Celle d'une version dépassée est ignorée.
    pub fn set_thumb(&self, uri: &str, modified: i64, thumb: Thumb) {
        let found = {
            let mut model = self.model.borrow_mut();
            let index = model.by_uri.get(uri).copied();
            let index = index.filter(|i| model.items[*i].entry.modified == modified);
            if let Some(index) = index {
                model.items[index].thumb = thumb;
            }
            index.is_some()
        };
        if found {
            self.publish_rows_soon();
        }
    }
}

/// Icône d'un élément isolé, dans les champs que la vue utilise aussi.
pub fn describe_icon(entry: &Entry) -> serde_json::Value {
    let system = app::state().config.borrow().theme == Theme::System;
    json!({
        "icon": icon(entry),
        "folder": entry.is_dir(),
        "themed": if system { themed(entry) } else { Vec::new() },
    })
}

fn emblem(entry: &Entry, uri: &str) -> Option<&'static str> {
    if entry.is_symlink {
        Some("link")
    } else if app::state().is_starred(uri) {
        Some("star")
    } else if !entry.can_write && entry.trash.is_none() {
        Some("lock")
    } else {
        None
    }
}

/// Icônes du thème du système pour cet élément, de la plus précise à la plus générale.
fn themed(entry: &Entry) -> Vec<String> {
    match entry.kind {
        Kind::Directory => vec!["folder".into()],
        Kind::BrokenLink => vec!["emblem-unreadable".into()],
        Kind::Mountable => vec!["folder-remote".into()],
        Kind::File | Kind::Special => gio::content_type_get_icon(&entry.content_type)
            .downcast_ref::<gio::ThemedIcon>()
            .map(|icon| icon.names().iter().map(ToString::to_string).collect())
            .unwrap_or_default(),
    }
}

/// Famille d'un élément, pour son pictogramme.
fn icon(entry: &Entry) -> &'static str {
    match entry.kind {
        Kind::Directory => match location::folder_icon(&entry.file) {
            _ if entry.trash.is_some() => "",
            "folder" | "remote" => "",
            name => name,
        },
        Kind::BrokenLink => "broken",
        Kind::Special => "special",
        Kind::Mountable => "remote",
        Kind::File => family(&entry.content_type),
    }
}

fn family(content_type: &str) -> &'static str {
    let (class, kind) = content_type.split_once('/').unwrap_or((content_type, ""));
    let has = |words: &[&str]| words.iter().any(|w| kind.contains(w));
    match class {
        "image" => "image",
        "audio" => "audio",
        "video" => "video",
        "font" => "font",
        _ if has(&["pdf", "postscript", "epub", "djvu"]) => "pdf",
        _ if has(&["spreadsheet", "excel", "csv", "gnumeric"]) => "sheet",
        _ if has(&["presentation", "powerpoint"]) => "slides",
        _ if has(&["opendocument.text", "wordprocessing", "msword", "rtf", "abiword"]) => {
            "document"
        }
        _ if has(&["font"]) => "font",
        _ if has(&["cd-image", "iso9660", "disk-image", "raw-disk"]) => "disc",
        _ if has(&["sqlite", "database", "sql"]) => "database",
        _ if has(&["pkcs", "pgp", "x509", "pem"]) => "key",
        _ if has(&["sharedlib", "executable", "x-object", "appimage"]) => "program",
        _ if hdg_files_core::archive::is_archive(content_type)
            || has(&["zip", "compressed", "-tar", "x-7z", "rar", "package", "archive"]) =>
        {
            "archive"
        }
        _ if has(&["shellscript"]) => "script",
        _ if class == "text" && kind == "plain" => "text",
        _ if class == "text" || has(&["json", "xml", "javascript", "yaml", "toml", "x-php"]) => {
            if has(&["markdown", "log"]) {
                "text"
            } else {
                "code"
            }
        }
        _ => "file",
    }
}

fn shorten(path: String) -> String {
    let home = glib::home_dir();
    match path.strip_prefix(&*home.to_string_lossy()) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path,
    }
}

impl Page {
    /// Dossier où déposer sur l'élément `index`.
    pub fn folder_at(&self, index: usize) -> Option<gio::File> {
        self.entry_at(index).filter(Entry::is_dir).map(|e| e.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families() {
        for (content_type, expected) in [
            ("image/svg+xml", "image"),
            ("application/pdf", "pdf"),
            ("text/plain", "text"),
            ("text/x-python", "code"),
            ("application/zip", "archive"),
            ("application/vnd.oasis.opendocument.spreadsheet", "sheet"),
            ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "document"),
            ("application/octet-stream", "file"),
        ] {
            assert_eq!(family(content_type), expected, "{content_type}");
        }
    }
}
