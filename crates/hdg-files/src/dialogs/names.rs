//! Saisie d'un nom : création, renommage et compression.

use std::collections::HashSet;
use std::rc::Rc;

use gio::prelude::*;
use hdg_files_core::bookmarks::Bookmark;
use hdg_files_core::{Entry, archive, names, ops};

use super::batch;
use super::form::{CANCEL, Dialog, Form, Row};
use crate::jobs;
use crate::page::Page;
use crate::window::Window;

struct Ask<'a> {
    title: &'a str,
    accept: &'a str,
    initial: &'a str,
    /// Caractères sélectionnés à l'ouverture.
    select: usize,
    taken: HashSet<String>,
    extra: Option<Row>,
    anchored: bool,
}

/// Demande un nom ; le bouton reste inactif tant qu'il est refusé ou déjà pris. `full_name`
/// reçoit la saisie et le rang choisi dans la ligne `extra`. Renvoie aussi ce rang.
async fn ask(
    window: &Window,
    ask: Ask<'_>,
    full_name: impl Fn(&str, usize) -> String + Clone + 'static,
) -> Option<(String, usize)> {
    let mut name = Row::text("name", "Nom", ask.initial);
    name.select = Some(ask.select);
    let mut form = Form::new(ask.title, "")
        .rows(std::iter::once(name).chain(ask.extra))
        .cancel("Annuler")
        .accept("accept", ask.accept)
        .focus("name");
    form.anchored = ask.anchored;
    let check = {
        let (taken, full_name) = (ask.taken, full_name.clone());
        move |form: &mut Form| {
            let text = form.text("name");
            let name = full_name(text.trim(), form.value("extra").number());
            let problem = names::problem(&name)
                .or_else(|| taken.contains(&name).then_some("Un élément porte déjà ce nom."));
            if let Some(row) = form.row("name") {
                // Un champ encore vide n'est pas une erreur à signaler.
                row.error = problem.filter(|_| !text.is_empty()).map(Into::into);
            }
            form.enable("accept", problem.is_none() && !text.trim().is_empty());
        }
    };
    check(&mut form);
    let dialog = Dialog::with_changes(window, form, move |dialog, _| dialog.update(&check));
    if dialog.answer().await == CANCEL {
        return None;
    }
    let form = dialog.form.borrow();
    let choice = form.value("extra").number();
    Some((full_name(form.text("name").trim(), choice), choice))
}

/// Longueur du nom sans son extension : c'est ce que l'on veut changer.
fn stem(name: &str) -> usize {
    names::split_extension(name).0.chars().count()
}

/// Demande le nom affiché d'un signet. Vide, il reprend celui du dossier.
pub async fn ask_bookmark_name(window: &Window, bookmark: &Bookmark) -> Option<String> {
    let mut name =
        Row::text("name", "Nom du signet", bookmark.name()).placeholder(bookmark.folder_name());
    name.select = Some(bookmark.name().chars().count());
    let form = Form::new("Renommer le signet", "Le dossier garde son nom.")
        .rows([name])
        .cancel("Annuler")
        .accept("accept", "Renommer")
        .focus("name");
    let dialog = Dialog::open(window, form);
    let accepted = dialog.answer().await != CANCEL;
    accepted.then(|| dialog.form.borrow().text("name"))
}

/// Demande le nom d'un nouveau dossier, absent de `taken`.
pub async fn ask_folder_name(window: &Window, taken: HashSet<String>) -> Option<String> {
    let initial = names::free_name("Nouveau dossier", true, |n| taken.contains(n));
    let question = Ask {
        title: "Nouveau dossier",
        accept: "Créer",
        initial: &initial,
        select: initial.chars().count(),
        taken,
        extra: None,
        anchored: false,
    };
    ask(window, question, |text, _| text.to_owned()).await.map(|(name, _)| name)
}

pub fn new_folder(window: &Rc<Window>, page: &Rc<Page>) {
    let Some(parent) = page.location().folder().cloned() else { return };
    let (window, taken) = (Rc::clone(window), page.names());
    glib::spawn_future_local(async move {
        if let Some(name) = ask_folder_name(&window, taken).await {
            jobs::create(&window, format!("création de « {name} »"), move || {
                ops::create_dir(&parent, &name)
            });
        }
    });
}

/// Document vide, ou copie d'un fichier du dossier Modèles.
pub fn new_document(window: &Rc<Window>, page: &Rc<Page>) {
    let Some(parent) = page.location().folder().cloned() else { return };
    let (window, taken) = (Rc::clone(window), page.names());
    glib::spawn_future_local(async move {
        // Le dossier Modèles peut être sur un disque endormi.
        let templates = gio::spawn_blocking(templates).await.unwrap_or_default();
        let names: Vec<String> = templates.iter().map(ops::display_name).collect();
        let extensions: Vec<String> = std::iter::once(String::new())
            .chain(names.iter().map(|n| names::split_extension(n).1.to_owned()))
            .collect();
        let options = std::iter::once("Document vide".to_owned()).chain(names);
        let extra = (!templates.is_empty()).then(|| Row::choice("extra", "Modèle", options, 0));
        let initial = names::free_name("Nouveau document.txt", false, |n| taken.contains(n));
        let question = Ask {
            title: "Nouveau document",
            accept: "Créer",
            initial: &initial,
            select: stem(&initial),
            taken,
            extra,
            anchored: false,
        };
        // Le modèle impose son extension : « .odt » ne doit pas devenir « .txt ».
        let full_name = move |text: &str, choice: usize| match extensions.get(choice) {
            Some(ext) if !ext.is_empty() => format!("{}{ext}", names::split_extension(text).0),
            _ => text.to_owned(),
        };
        let Some((name, choice)) = ask(&window, question, full_name).await else { return };
        let template = choice.checked_sub(1).and_then(|i| templates.get(i)).cloned();
        jobs::create(&window, format!("création de « {name} »"), move || {
            ops::create_file(&parent, &name, template.as_ref())
        });
    });
}

fn templates() -> Vec<gio::File> {
    let Some(dir) = glib::user_special_dir(glib::UserDirectory::Templates) else {
        return Vec::new();
    };
    // Sans dossier Modèles, XDG désigne le dossier personnel.
    if dir == glib::home_dir() {
        return Vec::new();
    }
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files.truncate(50);
    files.iter().map(gio::File::for_path).collect()
}

pub fn rename(window: &Rc<Window>, page: &Rc<Page>) {
    match &page.selected()[..] {
        [] => {}
        [one] => rename_one(window, page, one.clone()),
        many => batch::show(window, page, many),
    }
}

/// Bulle sous l'élément, comme dans Nautilus.
fn rename_one(window: &Rc<Window>, page: &Rc<Page>, entry: Entry) {
    let mut taken = page.names();
    taken.remove(&entry.name);
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        let question = Ask {
            title: "Renommer",
            accept: "Renommer",
            initial: &entry.name,
            // « projet.v2 » n'a une extension que si c'est un fichier.
            select: if entry.is_dir() { entry.name.chars().count() } else { stem(&entry.name) },
            taken,
            extra: None,
            anchored: true,
        };
        let answer = ask(&window, question, |text, _| text.to_owned()).await;
        if let Some((name, _)) = answer.filter(|(name, _)| *name != entry.name) {
            jobs::rename(&window, vec![(entry.file, name)]);
        }
    });
}

pub fn compress(window: &Rc<Window>, page: &Rc<Page>) {
    let files = page.selected_files();
    let Some(dir) = files.first().and_then(|f| f.parent()) else { return };
    let base = match &page.selected()[..] {
        [one] if one.is_dir() => one.name.clone(),
        [one] => names::split_extension(&one.name).0.to_owned(),
        _ => ops::display_name(&dir),
    };
    let formats = archive::FORMATS.iter().map(|f| format!("{}  ({})", f.extension, f.label));
    let extra = Row::choice("extra", "Format", formats, 0);
    let (window, taken) = (Rc::clone(window), page.names());
    glib::spawn_future_local(async move {
        let question = Ask {
            title: "Créer une archive",
            accept: "Créer",
            initial: &base,
            select: base.chars().count(),
            taken,
            extra: Some(extra),
            anchored: false,
        };
        let full_name = |text: &str, choice: usize| {
            let format = &archive::FORMATS[choice.min(archive::FORMATS.len() - 1)];
            format!("{text}{}", format.extension)
        };
        if let Some((name, _)) = ask(&window, question, full_name).await {
            jobs::compress(&window, files, dir, name);
        }
    });
}
