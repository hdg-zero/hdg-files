//! Accents du thème « Verre noir » et icônes de dossier et de fichier, teintées à la volée.

use std::cell::Cell;
use std::path::Path;

use gio::prelude::*;
use hdg_files_core::config::Config;

use crate::app::{self, Event};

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

/// Écrit `folder-<accent>.svg`. Un fichier par couleur : l'interface garde les images par adresse.
pub fn write_icons(folder: &Path, config: &Config) -> std::io::Result<()> {
    let accent = parse(&config.accent);
    let back = hex(mix(accent, [0; 3], 0.42));
    let top = hex(mix(accent, [255; 3], 0.10));
    let bottom = hex(mix(accent, [0; 3], 0.14));
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="g" x1="0" y1="24" x2="0" y2="53" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient></defs><path fill="{back}" d="M10 13H23Q25 13 26.4 14.4L29.6 17.6Q31 19 33 19H54Q59 19 59 24V48Q59 53 54 53H10Q5 53 5 48V18Q5 13 10 13Z"/><path fill="url(#g)" d="M10 24H54Q59 24 59 29V48Q59 53 54 53H10Q5 53 5 48V29Q5 24 10 24Z"/><path fill="#fff" fill-opacity=".28" d="M9.5 24h45v1h-45z"/></svg>"##
    );
    std::fs::write(folder.join(folder_icon(config)), svg)
}

pub fn folder_icon(config: &Config) -> String {
    format!("folder-{}.svg", config.accent.trim_start_matches('#').to_lowercase())
}

/// Encre des pictogrammes posés sur un dossier.
pub fn folder_ink(config: &Config) -> String {
    hex(mix(parse(&config.accent), [0; 3], 0.62))
}

/// La couleur a été validée à la lecture des préférences.
fn parse(color: &str) -> [u8; 3] {
    let part =
        |i: usize| color.get(i..i + 2).and_then(|t| u8::from_str_radix(t, 16).ok()).unwrap_or(0x80);
    [part(1), part(3), part(5)]
}

fn mix(a: [u8; 3], b: [u8; 3], part: f32) -> [u8; 3] {
    std::array::from_fn(|i| {
        let (a, b) = (f32::from(a[i]), f32::from(b[i]));
        (a + (b - a) * part).round() as u8
    })
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(parse("#9fb6c6"), [0x9f, 0xb6, 0xc6]);
        assert_eq!(hex(mix([0, 100, 255], [255; 3], 0.5)), "#80b2ff");
        for (_, color) in ACCENTS {
            assert!(hdg_files_core::config::is_color(color));
        }
    }
}

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME: &str = "color-scheme";

thread_local! {
    /// Clair tant que le bureau n'a rien dit, comme les applications GNOME.
    static LIGHT: Cell<bool> = const { Cell::new(true) };
    static FOLLOWED: Cell<bool> = const { Cell::new(false) };
}

/// Le bureau demande-t-il une apparence claire ?
pub fn light() -> bool {
    LIGHT.get()
}

fn set_scheme(value: &glib::Variant) {
    // `Read` emballe deux fois sa réponse.
    let mut value = value.clone();
    while let Some(inner) = value.as_variant() {
        value = inner;
    }
    let light = value.get::<u32>() != Some(1);
    if LIGHT.replace(light) != light {
        app::emit(&Event::Config);
    }
}

/// Suit le mode clair ou sombre du bureau : Qt ne le demande que sous GNOME et KDE.
/// `start` permet de démarrer le portail ; le sélecteur, que le portail attend, ne le doit pas.
pub fn follow_system(start: bool) {
    if FOLLOWED.replace(true) {
        return;
    }
    glib::spawn_future_local(async move {
        let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else { return };
        let _subscription = bus.subscribe_to_signal(
            Some(PORTAL),
            Some(SETTINGS),
            Some("SettingChanged"),
            Some(PORTAL_PATH),
            Some(APPEARANCE),
            gio::DBusSignalFlags::NONE,
            |signal| {
                if let Some((_, key, value)) =
                    signal.parameters.get::<(String, String, glib::Variant)>()
                    && key == COLOR_SCHEME
                {
                    set_scheme(&value);
                }
            },
        );
        let flags =
            if start { gio::DBusCallFlags::NONE } else { gio::DBusCallFlags::NO_AUTO_START };
        let read = bus.call_future(
            Some(PORTAL),
            PORTAL_PATH,
            SETTINGS,
            "Read",
            Some(&(APPEARANCE, COLOR_SCHEME).to_variant()),
            None,
            flags,
            5000,
        );
        match read.await {
            Ok(reply) => set_scheme(&reply.child_value(0)),
            Err(error) => tracing::debug!(%error, "mode clair ou sombre inconnu"),
        }
        // L'abonnement vit autant que le programme.
        std::future::pending::<()>().await;
    });
}
