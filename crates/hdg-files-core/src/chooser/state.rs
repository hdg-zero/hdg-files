//! Ce que le sélecteur retient d'une demande à l'autre, dans `~/.local/state/hdg-files/`.
//!
//! Un fichier à part : le gestionnaire de fichiers réécrit `config.toml` en entier depuis sa
//! mémoire, et deux processus se voleraient leurs préférences.

use std::io;
use std::path::{Path, PathBuf};

use gio::prelude::*;
use serde::{Deserialize, Serialize};

use crate::config::{Config, MAX_ZOOM, SortBy, View};
use crate::fsutil;

/// Applications dont on retient le dernier dossier.
const MAX_FOLDERS: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct State {
    pub window_width: i32,
    pub window_height: i32,
    /// Affichage choisi dans le sélecteur. Absent, celui du gestionnaire de fichiers s'applique.
    display: Option<Display>,
    /// Du plus ancien au plus récent.
    folders: Vec<Folder>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Display {
    view: View,
    grid_zoom: u8,
    list_zoom: u8,
    sort_by: SortBy,
    sort_descending: bool,
    folders_first: bool,
    show_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Folder {
    app: String,
    uri: String,
}

impl Default for State {
    fn default() -> Self {
        Self { window_width: 920, window_height: 600, display: None, folders: Vec::new() }
    }
}

impl From<&Config> for Display {
    fn from(config: &Config) -> Self {
        Self {
            view: config.view,
            grid_zoom: config.grid_zoom,
            list_zoom: config.list_zoom,
            sort_by: config.sort_by,
            sort_descending: config.sort_descending,
            folders_first: config.folders_first,
            show_hidden: config.show_hidden,
        }
    }
}

pub fn path() -> PathBuf {
    glib::user_state_dir().join("hdg-files/portal.toml")
}

impl State {
    /// Un fichier absent ou illisible donne un état neuf : rien d'important n'y est gardé.
    pub fn load() -> Self {
        std::fs::read_to_string(path()).map(|text| Self::parse(&text)).unwrap_or_default()
    }

    fn parse(text: &str) -> Self {
        let mut state: Self = toml::from_str(text).unwrap_or_default();
        state.window_width = state.window_width.clamp(360, 16_384);
        state.window_height = state.window_height.clamp(294, 16_384);
        state
    }

    pub fn save(&self) -> io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        fsutil::write_atomic(&path(), text.as_bytes())
    }

    /// Applique l'affichage retenu aux préférences du gestionnaire de fichiers.
    pub fn apply(&self, config: &mut Config) {
        // Un simple clic validerait la fenêtre dès la sélection.
        config.single_click = false;
        if let Some(display) = &self.display {
            config.view = display.view;
            config.grid_zoom = display.grid_zoom.min(MAX_ZOOM);
            config.list_zoom = display.list_zoom.min(MAX_ZOOM);
            config.sort_by = display.sort_by;
            config.sort_descending = display.sort_descending;
            config.folders_first = display.folders_first;
            config.show_hidden = display.show_hidden;
        }
    }

    pub fn remember_display(&mut self, config: &Config) {
        self.display = Some(config.into());
    }

    pub fn last_folder(&self, app: &str) -> Option<PathBuf> {
        let folder = self.folders.iter().find(|f| f.app == app)?;
        gio::File::for_uri(&folder.uri).path()
    }

    pub fn remember_folder(&mut self, app: &str, folder: &Path) {
        self.folders.retain(|f| f.app != app);
        // Une adresse, et non un chemin : elle garde les noms qui ne sont pas en UTF-8.
        let uri = gio::File::for_path(folder).uri().into();
        self.folders.push(Folder { app: app.into(), uri });
        let extra = self.folders.len().saturating_sub(MAX_FOLDERS);
        self.folders.drain(..extra);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    use super::*;

    #[test]
    fn round_trip() {
        let mut state = State::default();
        let folder = Path::new("/tmp").join(OsStr::from_bytes(b"\xe9"));
        state.remember_folder("org.a", Path::new("/tmp"));
        state.remember_folder("org.b", &folder);
        state.remember_folder("org.a", Path::new("/"));
        state.remember_display(&Config { view: View::List, ..Config::default() });
        let read = State::parse(&toml::to_string_pretty(&state).unwrap());
        assert_eq!(read, state);
        assert_eq!(read.last_folder("org.a").unwrap(), Path::new("/"));
        assert_eq!(read.last_folder("org.b").unwrap(), folder);
        assert_eq!(read.last_folder("org.c"), None);
        let mut config = Config { single_click: true, ..Config::default() };
        read.apply(&mut config);
        assert!(config.view == View::List && !config.single_click);
    }

    #[test]
    fn bounded_and_tolerant() {
        let mut state = State::default();
        for i in 0..MAX_FOLDERS + 5 {
            state.remember_folder(&format!("app{i}"), Path::new("/"));
        }
        assert_eq!(state.folders.len(), MAX_FOLDERS);
        assert_eq!(state.last_folder("app0"), None);
        assert_eq!(State::parse("n'importe quoi"), State::default());
        assert_eq!(State::parse("window-width = 1").window_width, 360);
    }
}
