//! Fenêtre de propriétés : taille calculée en direct, dates, permissions et application.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::entry::Details;
use hdg_files_core::ops::native_path;
use hdg_files_core::stats::{self, Totals};
use hdg_files_core::{Entry, format, fsutil, listing};

use crate::location::Location;
use crate::window::Window;
use crate::{app, clipboard, dialogs, icons, jobs, theme};

pub fn show(parent: &adw::ApplicationWindow, files: Vec<gio::File>) {
    let parent = parent.clone();
    glib::spawn_future_local(async move {
        let targets = files.clone();
        let entries = gio::spawn_blocking(move || {
            let cancel = gio::Cancellable::new();
            targets
                .iter()
                .filter_map(|f| listing::read_details(f, &cancel).ok())
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        let window = app::state().windows.borrow().iter().find(|w| w.widget == parent).cloned();
        let Some(window) = window else { return };
        if entries.is_empty() {
            window.toast("Cet élément n'existe plus");
            return;
        }
        build(&window, &entries).present(Some(&parent));
    });
}

/// Ligne « intitulé, valeur » dont la valeur se copie.
fn info(title: &str, value: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .subtitle(glib::markup_escape_text(value))
        .subtitle_selectable(true)
        .css_classes(["property"])
        .build()
}

fn build(window: &Rc<Window>, entries: &[Entry]) -> adw::Dialog {
    let page = adw::PreferencesPage::new();
    let header = adw::PreferencesGroup::new();
    let first = &entries[0];
    let single = entries.len() == 1;

    let icon = gtk::Image::builder().pixel_size(72).margin_bottom(6).build();
    icons::show(&icon, first, theme::folder_accent(&app::state().config.borrow()));
    let name = if single {
        Location::for_file(first.file.clone()).title()
    } else {
        format::count(entries.len() as u64, "élément", "éléments")
    };
    let title = gtk::Label::builder()
        .label(&name)
        .css_classes(["title-3"])
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .justify(gtk::Justification::Center)
        .selectable(true)
        .focusable(false)
        .build();
    let top = gtk::Box::new(gtk::Orientation::Vertical, 4);
    top.append(&icon);
    top.append(&title);
    if single {
        let kind = gtk::Label::builder()
            .label(crate::page::kind_name(first))
            .css_classes(["dim-label"])
            .build();
        top.append(&kind);
    }
    header.add(&top);
    page.add(&header);

    let general = adw::PreferencesGroup::new();
    let size = info("Taille", "Calcul…");
    general.add(&size);
    if single {
        general.add(&location_row(window, first));
        if let Some(target) = &first.symlink_target {
            general.add(&info("Cible du lien", &target.to_string_lossy()));
        }
        if let Some(free) =
            native_path(&first.file).filter(|_| first.is_dir()).and_then(|p| fsutil::free_space(&p))
        {
            general.add(&info("Espace libre du volume", &format::size(free)));
        }
    }
    page.add(&general);

    let details: Vec<&Details> = entries.iter().filter_map(|e| e.details.as_deref()).collect();
    if single {
        let dates = adw::PreferencesGroup::builder().title("Dates").build();
        for (title, time) in [
            ("Modifié", first.modified),
            ("Créé", details.first().map_or(0, |d| d.created)),
            ("Dernier accès", details.first().map_or(0, |d| d.accessed)),
        ] {
            if time > 0 {
                dates.add(&info(title, &format::date_full(time)));
            }
        }
        page.add(&dates);
        if !first.is_dir() {
            page.add(&app_group(window, first));
        }
    }
    let local = entries.iter().all(|e| native_path(&e.file).is_some());
    if local && details.len() == entries.len() && details.iter().all(|d| !d.owner.is_empty()) {
        page.add(&permissions(window, entries, &details));
    }

    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&adw::HeaderBar::new());
    let dialog = adw::Dialog::builder()
        .title("Propriétés")
        .content_width(460)
        .content_height(620)
        .child(&view)
        .build();
    // Sans élément actif, la fenêtre ne recevrait pas Échap.
    view.set_focusable(true);
    dialog.set_focus(Some(&view));
    measure(&dialog, &size, entries);
    dialog
}

fn location_row(window: &Rc<Window>, entry: &Entry) -> adw::ActionRow {
    let place = entry.trash.as_ref().map_or_else(
        || clipboard::paths_text(&entry.file.parent().into_iter().collect::<Vec<_>>()),
        |t| t.original.to_string_lossy().into_owned(),
    );
    let row = info("Emplacement", &place);
    let copy = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text("Copier le chemin complet")
        .valign(gtk::Align::Center)
        .has_frame(false)
        .build();
    let (weak, file) = (Rc::downgrade(window), entry.file.clone());
    copy.connect_clicked(move |_| {
        clipboard::set_text(&clipboard::paths_text(std::slice::from_ref(&file)));
        if let Some(window) = weak.upgrade() {
            window.toast("Chemin copié");
        }
    });
    row.add_suffix(&copy);
    row
}

/// Totalise la sélection dans un thread ; le calcul s'arrête si la fenêtre est fermée.
fn measure(dialog: &adw::Dialog, row: &adw::ActionRow, entries: &[Entry]) {
    let cancel = gio::Cancellable::new();
    dialog.connect_closed(glib::clone!(
        #[strong]
        cancel,
        move |_| cancel.cancel()
    ));
    let files: Vec<gio::File> = entries.iter().map(|e| e.file.clone()).collect();
    let (sender, receiver) = async_channel::unbounded();
    std::thread::spawn(move || {
        let _ = stats::measure(&files, &cancel, |totals| {
            let _ = sender.send_blocking(totals);
        });
    });
    let row = row.downgrade();
    let selected_dirs = entries.iter().filter(|e| e.is_dir()).count() as u64;
    glib::spawn_future_local(async move {
        while let Ok(totals) = receiver.recv().await {
            let Some(row) = row.upgrade() else { return };
            row.set_subtitle(&describe(totals, selected_dirs));
        }
    });
}

fn describe(totals: Totals, selected_dirs: u64) -> String {
    let mut text = format::size(totals.bytes);
    if totals.disk_bytes != totals.bytes {
        text.push_str(&format!(" ({} sur le disque)", format::size(totals.disk_bytes)));
    }
    if selected_dirs > 0 {
        text.push_str(&format!(
            ", {}, {}",
            format::count(totals.files, "fichier", "fichiers"),
            format::count(
                totals.dirs.saturating_sub(selected_dirs),
                "sous-dossier",
                "sous-dossiers"
            )
        ));
    }
    if totals.unreadable > 0 {
        text.push_str(&format!(
            ", {}",
            format::count(totals.unreadable, "élément illisible", "éléments illisibles")
        ));
    }
    text
}

fn app_group(window: &Rc<Window>, entry: &Entry) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title("Ouverture").build();
    let app = gio::AppInfo::default_for_type(&entry.content_type, false);
    let row = adw::ActionRow::builder()
        .title(app.map_or_else(
            || "Aucune application".into(),
            |a| glib::markup_escape_text(&a.name()).to_string(),
        ))
        .subtitle(glib::markup_escape_text(&entry.content_type))
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let (weak, file, content_type) =
        (Rc::downgrade(window), entry.file.clone(), entry.content_type.clone());
    row.connect_activated(move |_| {
        if let Some(window) = weak.upgrade() {
            dialogs::open_with(&window, vec![file.clone()], &content_type);
        }
    });
    group.add(&row);
    group
}

const ACCESS: [&str; 4] = ["Aucun accès", "Lecture seule", "Lecture et écriture", "Écriture seule"];

fn access_index(bits: u32) -> u32 {
    match (bits & 4 != 0, bits & 2 != 0) {
        (false, false) => 0,
        (true, false) => 1,
        (true, true) => 2,
        (false, true) => 3,
    }
}

fn access_bits(index: u32) -> u32 {
    [0, 4, 6, 2][index.min(3) as usize]
}

fn permissions(
    window: &Rc<Window>,
    entries: &[Entry],
    details: &[&Details],
) -> adw::PreferencesGroup {
    let first = details[0];
    let group = adw::PreferencesGroup::builder()
        .title("Permissions")
        .description(if entries.len() == 1 {
            format!("{} ({:o})", format::mode(first.mode), first.mode & 0o7777)
        } else {
            "Les changements s'appliquent à toute la sélection.".into()
        })
        .build();
    let me = glib::user_name();
    // Seul le propriétaire, ou root, peut changer les permissions.
    let editable = details.iter().all(|d| *d.owner == *me.to_string_lossy() || me == "root");
    let mut combos = Vec::new();
    for (title, who, shift) in [
        ("Propriétaire", first.owner.as_str(), 6),
        ("Groupe", first.group.as_str(), 3),
        ("Autres", "", 0),
    ] {
        let row = adw::ComboRow::builder()
            .title(title)
            .subtitle(glib::markup_escape_text(who))
            .model(&gtk::StringList::new(&ACCESS))
            .selected(access_index(first.mode >> shift))
            .sensitive(editable)
            .build();
        group.add(&row);
        combos.push((row, shift));
    }
    let has_dir = entries.iter().any(Entry::is_dir);
    let execute = adw::SwitchRow::builder()
        .title("Exécutable comme un programme")
        .active(first.mode & 0o100 != 0)
        .sensitive(editable)
        .visible(!has_dir)
        .build();
    let recursive = adw::SwitchRow::builder()
        .title("Appliquer au contenu des dossiers")
        .subtitle("Les fichiers ne deviennent pas exécutables")
        .sensitive(editable)
        .visible(has_dir)
        .build();
    group.add(&execute);
    group.add(&recursive);

    let apply = gtk::Button::builder()
        .label("Appliquer")
        .css_classes(["suggested-action"])
        .valign(gtk::Align::Center)
        .sensitive(false)
        .build();
    group.set_header_suffix(Some(&apply));
    let enable = {
        let apply = apply.clone();
        move || apply.set_sensitive(true)
    };
    for (row, _) in &combos {
        let enable = enable.clone();
        row.connect_selected_notify(move |_| enable());
    }
    for row in [&execute, &recursive] {
        let enable = enable.clone();
        row.connect_active_notify(move |_| enable());
    }

    let files: Vec<gio::File> = entries.iter().map(|e| e.file.clone()).collect();
    let weak = Rc::downgrade(window);
    apply.connect_clicked(move |button| {
        let Some(window) = weak.upgrade() else { return };
        let mut bits = 0;
        for (row, shift) in &combos {
            let mut access = access_bits(row.selected());
            // Parcourir un dossier demande le droit d'exécution, qui suit ici la lecture.
            if (has_dir || execute.is_active()) && access & 4 != 0 {
                access |= 1;
            }
            bits |= access << shift;
        }
        jobs::chmod(&window, files.clone(), 0o777, bits, recursive.is_active());
        button.set_sensitive(false);
    });
    group
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_round_trip() {
        for index in 0..4 {
            assert_eq!(access_index(access_bits(index)), index);
        }
    }

    #[test]
    fn size_description() {
        let totals = Totals { files: 2, dirs: 3, bytes: 2048, disk_bytes: 8192, unreadable: 1 };
        assert_eq!(
            describe(totals, 1),
            "2,00 Kio (8,00 Kio sur le disque), 2 fichiers, 2 sous-dossiers, 1 élément illisible"
        );
    }
}
