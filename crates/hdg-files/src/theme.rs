//! Thème « Verre noir » de hdg-hyprland, ou apparence du système.

use std::cell::RefCell;

use gtk::gdk;
use hdg_files_core::config::{Config, Theme};

use crate::icons;

/// Accents des fonds d'écran de hdg-hyprland.
pub const ACCENTS: [(&str, &str); 7] = [
    ("Ardoise", "#9fb6c6"),
    ("Isométrie", "#7fd2ff"),
    ("Ondes", "#7fdcc6"),
    ("Prisme", "#8fb8ff"),
    ("Éclipse", "#f5c58c"),
    ("Aube", "#f3c97a"),
    ("Noir pur", "#8297a6"),
];

thread_local! {
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
}

/// Couleur des dossiers, ou `None` si le thème du système fournit les icônes.
pub fn folder_accent(config: &Config) -> Option<gdk::RGBA> {
    match config.theme {
        Theme::VerreNoir => gdk::RGBA::parse(config.accent.as_str()).ok(),
        Theme::System => None,
    }
}

pub fn apply(config: &Config) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let manager = adw::StyleManager::default();
    let mut css = String::from(include_str!("style.css"));
    match config.theme {
        Theme::VerreNoir => {
            manager.set_color_scheme(adw::ColorScheme::ForceDark);
            // La couleur a été validée à la lecture des préférences.
            css.push_str(&include_str!("verre-noir.css").replace("@ACCENT@", &config.accent));
            // Depuis libadwaita 1.6, l'accent du système passe par des variables CSS, que
            // GTK 4.14 ne sait pas lire.
            if (adw::major_version(), adw::minor_version()) >= (1, 6) {
                css.push_str(&format!(
                    ":root {{ --accent-bg-color: {0}; --accent-color: {0}; --accent-fg-color: #0a0e11; }}\n",
                    config.accent
                ));
            }
        }
        Theme::System => manager.set_color_scheme(adw::ColorScheme::Default),
    }
    css.push_str(include_str!("drop.css"));
    if let Some(accent) = folder_accent(config) {
        icons::set_accent(accent);
    }

    PROVIDER.with_borrow_mut(|provider| {
        if let Some(old) = provider.take() {
            gtk::style_context_remove_provider_for_display(&display, &old);
        }
        let new = gtk::CssProvider::new();
        new.connect_parsing_error(|_, section, error| {
            tracing::warn!("style.css, {section:?} : {error}");
        });
        new.load_from_string(&css);
        gtk::style_context_add_provider_for_display(
            &display,
            &new,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        *provider = Some(new);
    });
}
