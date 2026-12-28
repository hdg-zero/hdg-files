//! Saisie d'un nom : création, renommage et compression.

use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use hdg_files_core::bookmarks::Bookmark;
use hdg_files_core::{archive, names, ops};

use super::{SUGGESTED, alert, batch};
use crate::item::FileItem;
use crate::jobs;
use crate::page::Page;
use crate::window::Window;

/// Demande un nom ; le bouton reste inactif tant qu'il est refusé ou déjà pris.
async fn ask(
    parent: &impl IsA<gtk::Widget>,
    title: &str,
    accept: &str,
    initial: &str,
    taken: HashSet<String>,
    extra: Option<&gtk::Widget>,
    full_name: impl Fn(&str) -> String + 'static,
) -> Option<String> {
    let dialog = alert(title, "", &[("cancel", "Annuler"), ("accept", accept)]);
    dialog.set_response_appearance("accept", SUGGESTED);
    dialog.set_default_response(Some("accept"));
    let entry = gtk::Entry::builder().text(initial).activates_default(true).hexpand(true).build();
    entry.update_property(&[gtk::accessible::Property::Label("Nom")]);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(&entry);
    if let Some(extra) = extra {
        content.append(extra);
    }
    let hint =
        gtk::Label::builder().xalign(0.0).css_classes(["caption", "error"]).wrap(true).build();
    content.append(&hint);
    dialog.set_extra_child(Some(&content));
    dialog.set_focus(Some(&entry));

    let full_name = Rc::new(full_name);
    let check = {
        let (dialog, full_name) = (dialog.downgrade(), Rc::clone(&full_name));
        move |text: &str| {
            let Some(dialog) = dialog.upgrade() else { return };
            let name = full_name(text.trim());
            let problem = names::problem(&name)
                .or_else(|| taken.contains(&name).then_some("Un élément porte déjà ce nom."));
            // Un champ encore vide n'est pas une erreur à signaler.
            hint.set_label(if text.is_empty() { "" } else { problem.unwrap_or_default() });
            dialog.set_response_enabled("accept", problem.is_none() && !text.trim().is_empty());
        }
    };
    check(initial);
    entry.connect_changed(move |entry| check(&entry.text()));
    // Le nom sans son extension : c'est ce que l'on veut changer.
    let stem = names::split_extension(initial).0.chars().count();
    glib::idle_add_local_once(glib::clone!(
        #[weak]
        entry,
        move || entry.select_region(0, stem as i32)
    ));

    let accepted = dialog.choose_future(Some(parent)).await == "accept";
    accepted.then(|| full_name(entry.text().trim()))
}

/// Demande le nom affiché d'un signet. Vide, il reprend celui du dossier.
pub async fn ask_bookmark_name(
    parent: &impl IsA<gtk::Widget>,
    bookmark: &Bookmark,
) -> Option<String> {
    let dialog = alert(
        "Renommer le signet",
        "Le dossier garde son nom.",
        &[("cancel", "Annuler"), ("accept", "Renommer")],
    );
    dialog.set_response_appearance("accept", SUGGESTED);
    dialog.set_default_response(Some("accept"));
    let entry = gtk::Entry::builder()
        .text(bookmark.name())
        .placeholder_text(bookmark.folder_name())
        .activates_default(true)
        .build();
    entry.update_property(&[gtk::accessible::Property::Label("Nom du signet")]);
    dialog.set_extra_child(Some(&entry));
    dialog.set_focus(Some(&entry));
    let accepted = dialog.choose_future(Some(parent)).await == "accept";
    accepted.then(|| entry.text().into())
}

/// Demande le nom d'un nouveau dossier, absent de `taken`.
pub async fn ask_folder_name(
    parent: &impl IsA<gtk::Widget>,
    taken: HashSet<String>,
) -> Option<String> {
    let initial = names::free_name("Nouveau dossier", true, |n| taken.contains(n));
    ask(parent, "Nouveau dossier", "Créer", &initial, taken, None, str::to_owned).await
}

pub fn new_folder(window: &Rc<Window>, page: &Rc<Page>) {
    let Some(parent) = page.location().folder().cloned() else { return };
    let (window, taken) = (Rc::clone(window), page.names());
    glib::spawn_future_local(async move {
        if let Some(name) = ask_folder_name(&window.widget, taken).await {
            jobs::create(&window, format!("création de « {name} »"), move || {
                ops::create_dir(&parent, &name)
            });
        }
    });
}

/// Document vide, ou copie d'un fichier du dossier Modèles.
pub fn new_document(window: &Rc<Window>, page: &Rc<Page>) {
    let Some(parent) = page.location().folder().cloned() else { return };
    let templates = templates();
    let mut labels = vec!["Document vide".to_owned()];
    labels.extend(templates.iter().map(ops::display_name));
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let choice = gtk::DropDown::from_strings(&labels);
    choice.set_tooltip_text(Some("Modèle (dossier Modèles)"));
    let (window, taken) = (Rc::clone(window), page.names());
    let initial = names::free_name("Nouveau document.txt", false, |n| taken.contains(n));
    glib::spawn_future_local(async move {
        let extra = (!templates.is_empty()).then(|| choice.upcast_ref::<gtk::Widget>());
        let extensions: Vec<String> = std::iter::once(String::new())
            .chain(
                templates
                    .iter()
                    .map(|t| names::split_extension(&ops::display_name(t)).1.to_owned()),
            )
            .collect();
        let selected = choice.clone();
        // Le modèle impose son extension : « .odt » ne doit pas devenir « .txt ».
        let full_name = move |text: &str| match extensions.get(selected.selected() as usize) {
            Some(ext) if !ext.is_empty() => format!("{}{ext}", names::split_extension(text).0),
            _ => text.to_owned(),
        };
        let name =
            ask(&window.widget, "Nouveau document", "Créer", &initial, taken, extra, full_name)
                .await;
        let Some(name) = name else { return };
        let template =
            (choice.selected() as usize).checked_sub(1).and_then(|i| templates.get(i)).cloned();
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
    let items = page.selected_items();
    match &items[..] {
        [] => {}
        [one] => rename_one(window, page, one),
        _ => batch::show(window, page, &items),
    }
}

/// Bulle sous l'élément, comme dans Nautilus.
fn rename_one(window: &Rc<Window>, page: &Rc<Page>, item: &FileItem) {
    let Some(anchor) = page.widget_of(item) else { return };
    let entry = item.entry();
    let mut taken = page.names();
    taken.remove(&entry.name);

    let input = gtk::Entry::builder().text(&entry.name).width_chars(28).build();
    input.update_property(&[gtk::accessible::Property::Label("Nouveau nom")]);
    let accept = gtk::Button::builder().label("Renommer").css_classes(["suggested-action"]).build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.append(&input);
    row.append(&accept);
    let hint =
        gtk::Label::builder().xalign(0.0).css_classes(["caption", "error"]).visible(false).build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    content.append(&row);
    content.append(&hint);
    let popover =
        gtk::Popover::builder().child(&content).position(gtk::PositionType::Bottom).build();
    popover.set_parent(&anchor);
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });

    input.connect_changed(glib::clone!(
        #[weak]
        accept,
        #[weak]
        hint,
        move |input| {
            let name = input.text();
            let problem = names::problem(&name).or_else(|| {
                taken.contains(name.as_str()).then_some("Un élément porte déjà ce nom.")
            });
            hint.set_visible(problem.is_some());
            hint.set_label(problem.unwrap_or_default());
            accept.set_sensitive(problem.is_none());
        }
    ));
    input.connect_activate(glib::clone!(
        #[weak]
        accept,
        move |_| {
            if accept.is_sensitive() {
                accept.emit_clicked();
            }
        }
    ));
    let weak = Rc::downgrade(window);
    let (file, old) = (entry.file.clone(), entry.name.clone());
    accept.connect_clicked(glib::clone!(
        #[weak]
        popover,
        #[weak]
        input,
        move |_| {
            let name = input.text().to_string();
            popover.popdown();
            if let Some(window) = weak.upgrade().filter(|_| name != old) {
                jobs::rename(&window, vec![(file.clone(), name)]);
            }
        }
    ));
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        popover,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, _| {
            if key == gdk::Key::Escape {
                popover.popdown();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }
    ));
    input.add_controller(keys);

    popover.popup();
    input.grab_focus();
    let stem = if entry.is_dir() { &entry.name } else { names::split_extension(&entry.name).0 };
    input.select_region(0, stem.chars().count() as i32);
}

pub fn compress(window: &Rc<Window>, page: &Rc<Page>) {
    let files = page.selected_files();
    let Some(dir) = files.first().and_then(|f| f.parent()) else { return };
    let base = match &page.selected()[..] {
        // « projet.v2 » n'a une extension que si c'est un fichier.
        [one] if one.is_dir() => one.name.clone(),
        [one] => names::split_extension(&one.name).0.to_owned(),
        _ => ops::display_name(&dir),
    };
    let labels: Vec<String> =
        archive::FORMATS.iter().map(|f| format!("{}  ({})", f.extension, f.label)).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let format = gtk::DropDown::from_strings(&labels);
    let (window, taken) = (Rc::clone(window), page.names());
    glib::spawn_future_local(async move {
        let choice = format.clone();
        let full_name = move |text: &str| {
            format!("{text}{}", archive::FORMATS[choice.selected() as usize].extension)
        };
        let extra = Some(format.upcast_ref::<gtk::Widget>());
        let name =
            ask(&window.widget, "Créer une archive", "Créer", &base, taken, extra, full_name).await;
        if let Some(name) = name {
            jobs::compress(&window, files, dir, name);
        }
    });
}
