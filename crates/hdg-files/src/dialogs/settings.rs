//! Préférences, raccourcis et « À propos ».

use std::rc::Rc;

use hdg_files_core::config::{Config, Theme, Thumbnails};
use serde_json::json;

use super::form::{Dialog, Form, Row};
use crate::theme::ACCENTS;
use crate::window::Window;
use crate::{actions, app};

pub fn preferences(window: &Rc<Window>) {
    let current = app::state().config.borrow().clone();
    let thumbnails = match current.thumbnails {
        Thumbnails::Local => 0,
        Thumbnails::Always => 1,
        Thumbnails::Never => 2,
    };
    let system = current.theme == Theme::System;
    let mut accent = Row::swatches("accent", "Accent", &current.accent).enabled(!system);
    accent.options = ACCENTS.iter().flat_map(|(n, c)| [(*n).to_owned(), (*c).to_owned()]).collect();
    let mib = i64::try_from(current.thumbnail_max_mib).unwrap_or(i64::MAX).clamp(1, 10_000);
    let mut form = Form::new("Préférences", "")
        .group(
            "Apparence",
            [Row::choice("theme", "Thème", ["Verre noir", "Système"], usize::from(system)), accent],
        )
        .group(
            "Dossiers",
            [
                Row::switch("single", "Ouvrir d'un seul clic", current.single_click)
                    .detail("Ctrl+clic pour sélectionner"),
                Row::switch("hidden", "Fichiers cachés", current.show_hidden).detail("Ctrl+H"),
                Row::switch("first", "Dossiers en premier", current.folders_first),
            ],
        )
        .group(
            "Vignettes",
            [
                Row::choice(
                    "thumbnails",
                    "Afficher des vignettes",
                    ["Fichiers locaux", "Toujours", "Jamais"],
                    thumbnails,
                ),
                Row::number("size", "Taille maximale des fichiers", mib, 1, 10_000)
                    .detail("En Mio"),
            ],
        )
        .group(
            "Intégration",
            [Row::text("terminal", "Commande du terminal", current.terminal)
                .placeholder("Automatique")],
        )
        .cancel("Fermer");
    form.panel = true;
    Dialog::with_changes(window, form, |dialog, key| {
        let value = dialog.form.borrow().value(key);
        let set = |change: &dyn Fn(&mut Config)| app::state().update_config(change);
        match key {
            "theme" => {
                let system = value.number() == 1;
                set(&|c| c.theme = if system { Theme::System } else { Theme::VerreNoir });
                dialog.update(|form| {
                    if let Some(row) = form.row("accent") {
                        row.enabled = !system;
                    }
                });
            }
            "accent" => {
                if let Some((_, color)) = ACCENTS.iter().find(|(_, c)| *c == value.text()) {
                    set(&|c| c.accent = (*color).into());
                }
            }
            "single" => set(&|c| c.single_click = value.on()),
            "hidden" => set(&|c| c.show_hidden = value.on()),
            "first" => set(&|c| c.folders_first = value.on()),
            "thumbnails" => set(&|c| {
                c.thumbnails = match value.number() {
                    0 => Thumbnails::Local,
                    1 => Thumbnails::Always,
                    _ => Thumbnails::Never,
                }
            }),
            "size" => set(&|c| c.thumbnail_max_mib = value.number().clamp(1, 10_000) as u64),
            "terminal" => set(&|c| c.terminal = value.text().into()),
            _ => {}
        }
    });
}

pub fn shortcuts(window: &Rc<Window>) {
    let mut form = Form::new("Raccourcis clavier", "").cancel("Fermer");
    form.panel = true;
    for (title, entries) in actions::SHORTCUTS {
        form = form.group(title, entries.iter().map(|(keys, effect)| Row::keycap(effect, keys)));
    }
    Dialog::open(window, form);
}

pub fn about(window: &Rc<Window>) {
    let link = |key, label: &str, url: &str| {
        let mut row = Row::info(key, label, url);
        row.action = Some("open");
        row
    };
    const SITE: &str = env!("CARGO_PKG_REPOSITORY");
    const ISSUES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");
    let mut form = Form::new("hdg-files", "Gestionnaire de fichiers pour Arch Linux et Hyprland.")
        .rows([
            Row::info("version", "Version", env!("CARGO_PKG_VERSION")),
            Row::info("license", "Licence", "MIT"),
            link("site", "Site", SITE),
            link("issues", "Signaler un problème", ISSUES),
        ]);
    form.icon = Some(json!({ "app": true }));
    let window = Rc::clone(window);
    let parent = Rc::downgrade(&window);
    Dialog::with_changes(&window, form.cancel("Fermer"), move |_, key| {
        let url = match key {
            "site" => SITE,
            "issues" => ISSUES,
            _ => return,
        };
        let opened = gio::AppInfo::launch_default_for_uri(url, gio::AppLaunchContext::NONE);
        if let (Err(error), Some(window)) = (opened, parent.upgrade()) {
            window.toast(&format!("Lien non ouvert : {}", error.message()));
        }
    });
}
