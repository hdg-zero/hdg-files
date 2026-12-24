//! Préférences, raccourcis et « À propos ».

use std::rc::Rc;

use adw::prelude::*;
use gtk::gdk;
use hdg_files_core::config::{Config, Theme, Thumbnails};

use super::{config, group};
use crate::actions;
use crate::app::{self, APP_ID};
use crate::theme::ACCENTS;
use crate::window::Window;

fn switch(title: &str, subtitle: &str, on: bool, set: fn(&mut Config, bool)) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).subtitle(subtitle).active(on).build();
    row.connect_active_notify(move |row| {
        let on = row.is_active();
        app::state().update_config(|c| set(c, on));
    });
    row
}

fn combo(title: &str, choices: &[&str], selected: u32, set: fn(&mut Config, u32)) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(choices))
        .selected(selected)
        .build();
    row.connect_selected_notify(move |row| {
        let selected = row.selected();
        app::state().update_config(|c| set(c, selected));
    });
    row
}

pub fn preferences(window: &Rc<Window>) {
    let current = config();

    let accent = accent_row(&current);
    accent.set_sensitive(current.theme == Theme::VerreNoir);
    let theme = combo(
        "Thème",
        &["Verre noir", "Système"],
        u32::from(current.theme == Theme::System),
        |c, i| c.theme = if i == 0 { Theme::VerreNoir } else { Theme::System },
    );
    let row = accent.clone();
    theme.connect_selected_notify(move |theme| row.set_sensitive(theme.selected() == 0));

    let single = switch(
        "Ouvrir d'un seul clic",
        "Ctrl+clic pour sélectionner",
        current.single_click,
        |c, on| c.single_click = on,
    );
    let hidden =
        switch("Fichiers cachés", "Ctrl+H", current.show_hidden, |c, on| c.show_hidden = on);
    let first =
        switch("Dossiers en premier", "", current.folders_first, |c, on| c.folders_first = on);

    let thumbnails = combo(
        "Afficher des vignettes",
        &["Fichiers locaux", "Toujours", "Jamais"],
        match current.thumbnails {
            Thumbnails::Local => 0,
            Thumbnails::Always => 1,
            Thumbnails::Never => 2,
        },
        |c, i| {
            c.thumbnails = match i {
                0 => Thumbnails::Local,
                1 => Thumbnails::Always,
                _ => Thumbnails::Never,
            };
        },
    );
    let size = adw::SpinRow::with_range(1.0, 10_000.0, 10.0);
    size.set_title("Taille maximale des fichiers");
    size.set_subtitle("En Mio");
    size.set_value(current.thumbnail_max_mib as f64);
    size.connect_value_notify(|row| {
        let value = row.value() as u64;
        app::state().update_config(|c| c.thumbnail_max_mib = value);
    });

    let terminal = adw::EntryRow::builder()
        .title("Commande du terminal (vide : automatique)")
        .text(&current.terminal)
        .show_apply_button(true)
        .build();
    terminal.connect_apply(|row| {
        let text = row.text().to_string();
        app::state().update_config(|c| c.terminal = text);
    });

    let page = adw::PreferencesPage::new();
    page.add(&group("Apparence", &[theme.upcast_ref(), accent.upcast_ref()]));
    page.add(&group("Dossiers", &[single.upcast_ref(), hidden.upcast_ref(), first.upcast_ref()]));
    page.add(&group("Vignettes", &[thumbnails.upcast_ref(), size.upcast_ref()]));
    page.add(&group("Intégration", &[terminal.upcast_ref()]));
    let dialog = adw::PreferencesDialog::builder().title("Préférences").build();
    dialog.add(&page);
    dialog.present(Some(&window.widget));
}

/// Pastilles des accents de hdg-hyprland.
fn accent_row(current: &Config) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title("Accent").build();
    let swatches = gtk::Box::builder().spacing(8).valign(gtk::Align::Center).build();
    let mut first: Option<gtk::ToggleButton> = None;
    for (name, color) in ACCENTS {
        let button = gtk::ToggleButton::builder()
            .css_classes(["swatch", "circular"])
            .tooltip_text(name)
            .active(current.accent.eq_ignore_ascii_case(color))
            .build();
        button.update_property(&[gtk::accessible::Property::Label(name)]);
        let dot = gtk::DrawingArea::builder().content_width(22).content_height(22).build();
        dot.set_halign(gtk::Align::Center);
        dot.set_valign(gtk::Align::Center);
        dot.set_draw_func(move |_, context, width, height| {
            let Ok(rgba) = gdk::RGBA::parse(color) else { return };
            let (w, h) = (f64::from(width), f64::from(height));
            context.set_source_rgb(
                f64::from(rgba.red()),
                f64::from(rgba.green()),
                f64::from(rgba.blue()),
            );
            context.arc(w / 2.0, h / 2.0, w.min(h) / 2.0, 0.0, std::f64::consts::TAU);
            let _ = context.fill();
        });
        button.set_child(Some(&dot));
        match &first {
            Some(first) => button.set_group(Some(first)),
            None => first = Some(button.clone()),
        }
        button.connect_toggled(move |button| {
            if button.is_active() {
                app::state().update_config(|c| c.accent = color.into());
            }
        });
        swatches.append(&button);
    }
    row.add_suffix(&swatches);
    row
}

pub fn shortcuts(window: &Rc<Window>) {
    let page = adw::PreferencesPage::new();
    for (title, entries) in actions::SHORTCUTS {
        let group = adw::PreferencesGroup::builder().title(title).build();
        for (keys, effect) in entries {
            let row = adw::ActionRow::builder().title(*effect).build();
            let label = gtk::Label::builder()
                .label(*keys)
                .css_classes(["keycap"])
                .valign(gtk::Align::Center)
                .build();
            row.add_suffix(&label);
            group.add(&row);
        }
        page.add(&group);
    }
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&adw::HeaderBar::new());
    adw::Dialog::builder()
        .title("Raccourcis clavier")
        .content_width(560)
        .content_height(620)
        .child(&view)
        .build()
        .present(Some(&window.widget));
}

pub fn about(window: &Rc<Window>) {
    adw::AboutDialog::builder()
        .application_name("hdg-files")
        .application_icon(APP_ID)
        .version(env!("CARGO_PKG_VERSION"))
        .developer_name("hdg-zero")
        .comments("Gestionnaire de fichiers pour Arch Linux et Hyprland.")
        .website(env!("CARGO_PKG_REPOSITORY"))
        .issue_url(concat!(env!("CARGO_PKG_REPOSITORY"), "/issues"))
        .license_type(gtk::License::MitX11)
        .build()
        .present(Some(&window.widget));
}
