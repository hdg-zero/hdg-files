//! Propriétés : taille calculée en direct, dates, permissions et application.

use std::rc::Rc;

use gio::prelude::*;
use hdg_files_core::entry::Details;
use hdg_files_core::ops::native_path;
use hdg_files_core::stats::{self, Totals};
use hdg_files_core::{Entry, format, fsutil, listing};

use crate::dialogs::{Dialog, Form, Group, Row};
use crate::location::Location;
use crate::window::Window;
use crate::{clipboard, dialogs, jobs, page};

pub fn show(window: &Rc<Window>, files: Vec<gio::File>) {
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        let entries = gio::spawn_blocking(move || {
            let cancel = gio::Cancellable::new();
            let read = |f: &gio::File| {
                let entry = listing::read_details(f, &cancel).ok()?;
                let free =
                    native_path(f).filter(|_| entry.is_dir()).and_then(|p| fsutil::free_space(&p));
                Some((entry, free))
            };
            files.iter().filter_map(read).collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        let free = entries.first().and_then(|(_, free)| *free);
        let entries: Vec<Entry> = entries.into_iter().map(|(entry, _)| entry).collect();
        if entries.is_empty() {
            window.toast("Cet élément n'existe plus");
            return;
        }
        open(&window, entries, free);
    });
}

const WHO: [(&str, &str, u32); 3] =
    [("owner", "Propriétaire", 6), ("group", "Groupe", 3), ("others", "Autres", 0)];

fn open(window: &Rc<Window>, entries: Vec<Entry>, free: Option<u64>) {
    let form = form(&entries, free);
    let selected_dirs = entries.iter().filter(|e| e.is_dir()).count() as u64;
    let files: Vec<gio::File> = entries.iter().map(|e| e.file.clone()).collect();
    let (weak, targets) = (Rc::downgrade(window), files.clone());
    let dialog = Dialog::with_changes(window, form, move |dialog, key| {
        let Some(window) = weak.upgrade() else { return };
        match key {
            "place" => {
                let copied = clipboard::set_text(&clipboard::paths_text(&targets));
                window.toast(if copied {
                    "Chemin copié"
                } else {
                    "Le presse-papiers n'est pas disponible"
                });
            }
            "app" => dialogs::open_with(&window, targets.clone(), &entries[0].content_type),
            "apply" => {
                let has_dir = entries.iter().any(Entry::is_dir);
                let form = dialog.form.borrow().clone();
                let execute = has_dir || form.value("execute").on();
                let mut bits = 0;
                for (key, _, shift) in WHO {
                    let mut access = access_bits(form.value(key).number());
                    // Parcourir un dossier demande le droit d'exécution, qui suit ici la lecture.
                    if execute && access & 4 != 0 {
                        access |= 1;
                    }
                    bits |= access << shift;
                }
                let recursive = form.value("recursive").on();
                jobs::chmod(&window, targets.clone(), 0o777, bits, recursive);
                dialog.update(|form| set_apply(form, false));
            }
            _ => dialog.update(|form| set_apply(form, true)),
        }
    });
    measure(&dialog, files, selected_dirs);
}

fn set_apply(form: &mut Form, on: bool) {
    for (_, _, enabled) in form.groups.iter_mut().filter_map(|g| g.action.as_mut()) {
        *enabled = on;
    }
}

fn form(entries: &[Entry], free: Option<u64>) -> Form {
    let first = &entries[0];
    let single = entries.len() == 1;
    let title = if single {
        Location::for_file(first.file.clone()).title()
    } else {
        format::count(entries.len() as u64, "élément", "éléments")
    };
    let kind = if single { page::kind_name(first) } else { String::new() };
    let mut general = vec![Row::info("size", "Taille", "Calcul…")];
    if single {
        let place = first.trash.as_ref().map_or_else(
            || clipboard::paths_text(&first.file.parent().into_iter().collect::<Vec<_>>()),
            |t| t.original.to_string_lossy().into_owned(),
        );
        let mut row = Row::info("place", "Emplacement", place);
        row.action = Some("copy");
        general.push(row);
        if let Some(target) = &first.symlink_target {
            general.push(Row::info("link", "Cible du lien", target.to_string_lossy()));
        }
        if let Some(free) = free {
            general.push(Row::info("free", "Espace libre du volume", format::size(free)));
        }
    }
    let mut form = Form::new(title, kind).rows(general);
    form.panel = true;
    form.icon = Some(page::describe_icon(first));

    let details: Vec<&Details> = entries.iter().filter_map(|e| e.details.as_deref()).collect();
    if single {
        let dates = [
            ("modified", "Modifié", first.modified),
            ("created", "Créé", details.first().map_or(0, |d| d.created)),
            ("accessed", "Dernier accès", details.first().map_or(0, |d| d.accessed)),
        ];
        let known = dates.into_iter().filter(|(_, _, time)| *time > 0);
        let rows = known.map(|(key, title, time)| Row::info(key, title, format::date_full(time)));
        form = form.group("Dates", rows);
        if !first.is_dir() {
            let app = gio::AppInfo::default_for_type(&first.content_type, false);
            let name = app.map_or_else(|| "Aucune application".into(), |a| a.name().to_string());
            let mut row = Row::info("app", &name, first.content_type.as_str());
            row.action = Some("next");
            form = form.group("Ouverture", [row]);
        }
    }
    let local = entries.iter().all(|e| native_path(&e.file).is_some());
    if local && details.len() == entries.len() && details.iter().all(|d| !d.owner.is_empty()) {
        form.groups.push(permissions(entries, &details));
    }
    form.cancel("Fermer")
}

/// Totalise la sélection dans un thread ; le calcul s'arrête si le dialogue est fermé.
fn measure(dialog: &Rc<Dialog>, files: Vec<gio::File>, selected_dirs: u64) {
    let cancel = gio::Cancellable::new();
    let (sender, receiver) = async_channel::unbounded();
    let stop = cancel.clone();
    std::thread::spawn(move || {
        let _ = stats::measure(&files, &cancel, |totals| {
            let _ = sender.send_blocking(totals);
        });
    });
    let dialog = Rc::downgrade(dialog);
    glib::spawn_future_local(async move {
        while let Ok(totals) = receiver.recv().await {
            let Some(dialog) = dialog.upgrade().filter(|d| d.is_open()) else {
                stop.cancel();
                return;
            };
            dialog.update(|form| {
                if let Some(row) = form.row("size") {
                    row.value = crate::protocol::Value::Text(describe(totals, selected_dirs));
                }
            });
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

const ACCESS: [&str; 4] = ["Aucun accès", "Lecture seule", "Lecture et écriture", "Écriture seule"];

fn access_index(bits: u32) -> usize {
    match (bits & 4 != 0, bits & 2 != 0) {
        (false, false) => 0,
        (true, false) => 1,
        (true, true) => 2,
        (false, true) => 3,
    }
}

fn access_bits(index: usize) -> u32 {
    [0, 4, 6, 2][index.min(3)]
}

fn permissions(entries: &[Entry], details: &[&Details]) -> Group {
    let first = details[0];
    let me = glib::user_name();
    // Seul le propriétaire, ou root, peut changer les permissions.
    let editable = details.iter().all(|d| *d.owner == *me.to_string_lossy() || me == "root");
    let owners = [first.owner.as_str(), first.group.as_str(), ""];
    let mut rows: Vec<Row> = WHO
        .into_iter()
        .zip(owners)
        .map(|((key, title, shift), who)| {
            Row::choice(key, title, ACCESS, access_index(first.mode >> shift)).detail(who)
        })
        .collect();
    let has_dir = entries.iter().any(Entry::is_dir);
    let execute = first.mode & 0o100 != 0;
    rows.push(Row::switch("execute", "Exécutable comme un programme", execute).visible(!has_dir));
    rows.push(
        Row::switch("recursive", "Appliquer au contenu des dossiers", false)
            .detail("Les fichiers ne deviennent pas exécutables")
            .visible(has_dir),
    );
    Group {
        title: "Permissions".into(),
        detail: if entries.len() == 1 {
            format!("{} ({:o})", format::mode(first.mode), first.mode & 0o7777)
        } else {
            "Les changements s'appliquent à toute la sélection.".into()
        },
        action: Some(("apply", "Appliquer", false)),
        rows: rows.into_iter().map(|row| row.enabled(editable)).collect(),
    }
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
