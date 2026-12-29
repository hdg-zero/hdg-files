//! Renommage par lot, avec aperçu en direct.

use std::cell::RefCell;
use std::rc::Rc;

use gio::prelude::*;
use hdg_files_core::Entry;
use hdg_files_core::batch_rename::{self, Case, Rule, preview};

use super::form::{CANCEL, Dialog, Form, Item, Kind, Row};
use crate::jobs;
use crate::page::Page;
use crate::window::Window;

/// Au-delà, l'aperçu ne se lit plus ; le contrôle porte toujours sur tous les éléments.
const MAX_SHOWN: usize = 200;

pub fn show(window: &Rc<Window>, page: &Rc<Page>, selection: &[Entry]) {
    let files: Vec<gio::File> = selection.iter().map(|e| e.file.clone()).collect();
    // Un même nom peut se trouver dans deux dossiers : le contrôle des doublons serait faux.
    if files.iter().any(|f| f.parent().map(|p| p.uri()) != files[0].parent().map(|p| p.uri())) {
        let form = Form::new(
            "Renommage par lot impossible",
            "Les éléments choisis sont dans des dossiers différents.",
        );
        Dialog::open(window, form.cancel("Fermer"));
        return;
    }
    let items: Vec<batch_rename::Item> = selection
        .iter()
        .map(|e| batch_rename::Item {
            name: e.name.clone(),
            is_dir: e.is_dir(),
            modified: e.modified,
        })
        .collect();
    let mut others = page.names();
    for item in &items {
        others.remove(&item.name);
    }

    let help = "Marqueurs : {nom}, {n}, {nn}, {nnn}, {date}. L'extension est conservée.";
    let methods = ["Modèle", "Rechercher et remplacer", "Casse"];
    let cases = ["minuscules", "MAJUSCULES", "Majuscule À Chaque Mot"];
    let mut form = Form::new(format!("Renommer {} éléments", items.len()), "")
        .rows([
            Row::choice("mode", "Méthode", methods, 0),
            Row::text("pattern", "Modèle", "{nom}").detail(help),
            Row::number("start", "Premier numéro", 1, 0, 1_000_000),
            Row::text("find", "Rechercher", ""),
            Row::text("with", "Remplacer par", ""),
            Row::choice("case", "Transformer en", cases, 0),
        ])
        .rows([Row::list(Kind::Preview, "preview", Vec::new())])
        .cancel("Annuler")
        .accept("accept", "Renommer")
        .focus("pattern");
    form.panel = true;

    let names: Rc<RefCell<Vec<String>>> = Rc::default();
    let update = {
        let names = Rc::clone(&names);
        move |form: &mut Form| {
            let mode = form.value("mode").number();
            for (key, wanted) in
                [("pattern", 0), ("start", 0), ("find", 1), ("with", 1), ("case", 2)]
            {
                if let Some(row) = form.row(key) {
                    row.visible = mode == wanted;
                }
            }
            let rule = match mode {
                0 => Rule::Template {
                    pattern: form.text("pattern"),
                    start: form.value("start").number() as u32,
                },
                1 => Rule::Replace { find: form.text("find"), with: form.text("with") },
                _ => Rule::Case(match form.value("case").number() {
                    0 => Case::Lower,
                    1 => Case::Upper,
                    _ => Case::Title,
                }),
            };
            let results = preview(&items, &rule, &others);
            let shown = results.iter().zip(&items).take(MAX_SHOWN).map(|(result, item)| Item {
                title: item.name.clone(),
                detail: result.name.clone(),
                error: result.problem.map(Into::into),
                ..Item::default()
            });
            let shown = shown.collect();
            if let Some(row) = form.row("preview") {
                row.items = shown;
            }
            let valid = results.iter().all(|r| r.problem.is_none());
            let changes = results.iter().zip(&items).any(|(r, i)| r.name != i.name);
            form.enable("accept", valid && changes);
            names.replace(results.into_iter().map(|r| r.name).collect());
        }
    };
    update(&mut form);
    let dialog = Dialog::with_changes(window, form, move |dialog, _| dialog.update(&update));
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        if dialog.answer().await != CANCEL {
            jobs::rename(&window, files.into_iter().zip(names.take()).collect());
        }
    });
}
