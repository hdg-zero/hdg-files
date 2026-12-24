//! Préférences, dans `~/.config/hdg-files/config.toml`.

use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::fsutil;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum View {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SortBy {
    #[default]
    Name,
    Modified,
    Size,
    Type,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    /// Palette « Verre noir » de hdg-hyprland.
    #[default]
    VerreNoir,
    /// Apparence Adwaita, claire ou sombre selon le système.
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Thumbnails {
    /// Fichiers locaux seulement.
    #[default]
    Local,
    Always,
    Never,
}

/// Une valeur absente reprend son défaut : un ancien fichier reste lisible.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Config {
    pub theme: Theme,
    /// Couleur d'accent du thème Verre noir, `#rrggbb`.
    pub accent: String,
    pub view: View,
    /// Niveau de zoom, de 0 à 4.
    pub grid_zoom: u8,
    pub list_zoom: u8,
    pub sort_by: SortBy,
    pub sort_descending: bool,
    pub folders_first: bool,
    pub show_hidden: bool,
    pub single_click: bool,
    pub thumbnails: Thumbnails,
    /// Taille maximale d'un fichier dont on crée la vignette, en Mio.
    pub thumbnail_max_mib: u64,
    /// Commande du terminal. Vide : détection automatique.
    pub terminal: String,
    pub show_sidebar: bool,
    pub window_width: i32,
    pub window_height: i32,
    pub maximized: bool,
}

pub const DEFAULT_ACCENT: &str = "#9fb6c6";
pub const MAX_ZOOM: u8 = 4;

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            accent: DEFAULT_ACCENT.into(),
            view: View::default(),
            grid_zoom: 2,
            list_zoom: 1,
            sort_by: SortBy::default(),
            sort_descending: false,
            folders_first: true,
            show_hidden: false,
            single_click: false,
            thumbnails: Thumbnails::default(),
            thumbnail_max_mib: 50,
            terminal: String::new(),
            show_sidebar: true,
            window_width: 1080,
            window_height: 680,
            maximized: false,
        }
    }
}

pub fn path() -> PathBuf {
    glib::user_config_dir().join("hdg-files/config.toml")
}

impl Config {
    /// Lit les préférences. Un fichier illisible donne les valeurs par défaut et un message.
    pub fn load() -> (Self, Option<String>) {
        match std::fs::read_to_string(path()) {
            Ok(text) => match Self::parse(&text) {
                Ok(config) => (config, None),
                Err(error) => {
                    // La prochaine préférence modifiée réécrira ce fichier : on garde la saisie.
                    let _ = std::fs::copy(path(), path().with_extension("toml.bak"));
                    (Self::default(), Some(error))
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Self::default(), None),
            Err(e) => (Self::default(), Some(e.to_string())),
        }
    }

    fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|e| e.message().to_owned())?;
        config.grid_zoom = config.grid_zoom.min(MAX_ZOOM);
        config.list_zoom = config.list_zoom.min(MAX_ZOOM);
        config.window_width = config.window_width.clamp(360, 16_384);
        config.window_height = config.window_height.clamp(294, 16_384);
        if !is_color(&config.accent) {
            config.accent = DEFAULT_ACCENT.into();
        }
        Ok(config)
    }

    pub fn save(&self) -> io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        fsutil::write_atomic(&path(), text.as_bytes())
    }
}

/// `#rrggbb` strictement : la valeur est insérée dans une feuille de style.
pub fn is_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let config = Config { view: View::List, accent: "#7fd2ff".into(), ..Default::default() };
        assert_eq!(Config::parse(&toml::to_string(&config).unwrap()).unwrap(), config);
    }

    #[test]
    fn partial_and_out_of_range_values() {
        let config = Config::parse("grid-zoom = 99\naccent = \"red; }\"\ninconnu = 1").unwrap();
        assert_eq!(config.grid_zoom, MAX_ZOOM);
        assert_eq!(config.accent, DEFAULT_ACCENT);
        assert!(Config::parse("view = 3").is_err());
    }
}
