//! Dialogues : saisie de noms, confirmations, conflits et préférences.

mod batch;
mod names;
mod settings;

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::ops::{Answer, Conflict, Failure, Resolution, display_name};
use hdg_files_core::trash::TrashedItem;
use hdg_files_core::{format, listing};

use crate::app;
use crate::location::Location;
use crate::window::Window;
use crate::{jobs, launch};

pub use names::{ask_bookmark_name, ask_folder_name, compress, new_document, new_folder, rename};
pub use settings::{about, preferences, shortcuts};

const DESTRUCTIVE: adw::ResponseAppearance = adw::ResponseAppearance::Destructive;
const SUGGESTED: adw::ResponseAppearance = adw::ResponseAppearance::Suggested;

fn alert(title: &str, body: &str, responses: &[(&str, &str)]) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(title), Some(body));
    dialog.add_responses(responses);
    if let Some((first, _)) = responses.first() {
        dialog.set_close_response(first);
    }
    dialog
}

/// Demande quoi faire d'un nom déjà pris.
pub async fn conflict(window: &Rc<Window>, conflict: &Conflict) -> Answer {
    let merge = conflict.source_is_dir && conflict.target_is_dir;
    let name = display_name(&conflict.target);
    let (title, body, replace) = if merge {
        (
            format!("Fusionner le dossier « {name} » ?"),
            "Un dossier du même nom existe déjà. Ses fichiers sont gardés, et chaque doublon vous \
             sera signalé.",
            "Fusionner",
        )
    } else {
        (
            format!("Remplacer « {name} » ?"),
            "Un élément du même nom existe déjà. L'ancien ira à la corbeille.",
            "Remplacer",
        )
    };
    let dialog = alert(
        &title,
        body,
        &[
            ("cancel", "Annuler"),
            ("skip", "Ignorer"),
            ("rename", "Garder les deux"),
            ("replace", replace),
        ],
    );
    dialog.set_response_appearance("replace", if merge { SUGGESTED } else { DESTRUCTIVE });
    dialog.set_default_response(Some("rename"));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    if !merge {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        for (label, file) in [("Existant", &conflict.target), ("Nouveau", &conflict.source)] {
            list.append(&summary_row(label, file).await);
        }
        content.append(&list);
    }
    let entry = adw::EntryRow::builder().title("Nouveau nom").text(&conflict.suggested).build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    list.append(&entry);
    content.append(&list);
    let all = gtk::CheckButton::with_label("Appliquer à tous les conflits suivants");
    content.append(&all);
    dialog.set_extra_child(Some(&content));
    entry.connect_changed(glib::clone!(
        #[weak]
        dialog,
        move |entry| {
            let valid = hdg_files_core::names::problem(&entry.text()).is_none();
            dialog.set_response_enabled("rename", valid);
        }
    ));
    // Un nom choisi à la main ne vaut que pour cet élément.
    all.connect_toggled(glib::clone!(
        #[weak]
        entry,
        move |all| entry.set_sensitive(!all.is_active())
    ));

    let response = dialog.choose_future(Some(&window.widget)).await;
    let apply_to_all = all.is_active();
    let resolution = match response.as_str() {
        "replace" => Resolution::Replace,
        "skip" => Resolution::Skip,
        "rename" if apply_to_all || entry.text() == conflict.suggested => Resolution::KeepBoth,
        "rename" => Resolution::Rename(entry.text().into()),
        _ => Resolution::Cancel,
    };
    Answer { resolution, apply_to_all }
}

async fn summary_row(label: &str, file: &gio::File) -> adw::ActionRow {
    let target = file.clone();
    let entry =
        gio::spawn_blocking(move || listing::read_one(&target, &gio::Cancellable::new())).await;
    let detail = match entry {
        Ok(Ok(e)) => format!("{}, modifié : {}", format::size(e.size), format::date(e.modified)),
        _ => String::new(),
    };
    adw::ActionRow::builder().title(label).subtitle(detail).build()
}

/// Demande avant de rendre à une application l'adresse d'un fichier existant.
pub async fn confirm_overwrite(parent: &impl IsA<gtk::Widget>, name: &str) -> bool {
    let dialog = alert(
        &format!("Remplacer « {name} » ?"),
        "Ce fichier existe déjà. L'application écrira à sa place, sans passer par la corbeille.",
        &[("cancel", "Annuler"), ("replace", "Remplacer")],
    );
    dialog.set_response_appearance("replace", DESTRUCTIVE);
    dialog.set_default_response(Some("cancel"));
    dialog.choose_future(Some(parent)).await == "replace"
}

/// Demande avant d'ouvrir beaucoup d'éléments à la fois.
pub async fn confirm_open(window: &Rc<Window>, count: usize) -> bool {
    let dialog = alert(
        &format!("Ouvrir {} ?", format::count(count as u64, "élément", "éléments")),
        "Chaque dossier prendra un onglet, et chaque fichier s'ouvrira dans son application.",
        &[("cancel", "Annuler"), ("open", "Tout ouvrir")],
    );
    dialog.set_response_appearance("open", SUGGESTED);
    dialog.choose_future(Some(&window.widget)).await == "open"
}

pub fn confirm_delete(window: &Rc<Window>, files: Vec<gio::File>, no_trash: bool) {
    if files.is_empty() {
        return;
    }
    let what = jobs::describe(&files);
    let body = if no_trash {
        "Ce volume n'a pas de corbeille. La suppression est immédiate et irréversible."
    } else {
        "Cette action est irréversible."
    };
    let dialog = alert(
        &format!("Supprimer définitivement {what} ?"),
        body,
        &[("cancel", "Annuler"), ("delete", "Supprimer")],
    );
    dialog.set_response_appearance("delete", DESTRUCTIVE);
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&window.widget)).await == "delete" {
            jobs::delete(&window, files);
        }
    });
}

pub fn confirm_purge(window: &Rc<Window>, items: Vec<TrashedItem>) {
    if items.is_empty() {
        window.toast("La corbeille est vide");
        return;
    }
    let what = format::count(items.len() as u64, "élément", "éléments");
    let dialog = alert(
        &format!("Supprimer définitivement {what} ?"),
        "Le contenu quittera la corbeille sans retour possible.",
        &[("cancel", "Annuler"), ("delete", "Supprimer")],
    );
    dialog.set_response_appearance("delete", DESTRUCTIVE);
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&window.widget)).await == "delete" {
            jobs::purge(&window, items);
        }
    });
}

/// Montre ce qui n'a pas pu être traité. Un seul échec tient dans un message passager.
pub fn failures(window: &Rc<Window>, title: &str, failures: &[Failure]) {
    let line = |f: &Failure| {
        if f.name.is_empty() { f.error.to_string() } else { format!("{} : {}", f.name, f.error) }
    };
    if let [one] = failures {
        window.toast(&line(one));
        return;
    }
    let dialog = alert(
        &format::count(failures.len() as u64, "élément en échec", "éléments en échec"),
        &format!("{title}. Les autres éléments ont été traités."),
        &[("close", "Fermer")],
    );
    let text: Vec<String> = failures.iter().take(500).map(line).collect();
    let label = gtk::Label::builder()
        .label(text.join("\n"))
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(true)
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .child(&label)
        .propagate_natural_height(true)
        .max_content_height(260)
        .build();
    dialog.set_extra_child(Some(&scroll));
    dialog.present(Some(&window.widget));
}

/// Fait choisir un dossier, puis appelle `then` avec les fichiers et la destination.
pub fn choose_folder(
    window: &Rc<Window>,
    files: Vec<gio::File>,
    accept: &str,
    then: impl FnOnce(&Rc<Window>, Vec<gio::File>, gio::File) + 'static,
) {
    if files.is_empty() {
        return;
    }
    let start = files[0].parent();
    let dialog = gtk::FileDialog::builder().title(accept).accept_label(accept).modal(true).build();
    dialog.set_initial_folder(start.as_ref());
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        if let Ok(dest) = dialog.select_folder_future(Some(&window.widget)).await {
            then(&window, files, dest);
        }
    });
}

/// Choix d'une application, avec la possibilité d'en faire celle par défaut.
pub fn open_with(window: &Rc<Window>, files: Vec<gio::File>, content_type: &str) {
    let dialog =
        adw::Dialog::builder().title("Ouvrir avec").content_width(400).content_height(480).build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .css_classes(["boxed-list"])
        .valign(gtk::Align::Start)
        .build();
    let recommended = gio::AppInfo::recommended_for_type(content_type);
    let mut apps = recommended.clone();
    let mut others: Vec<_> = gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show() && a.supports_uris() || a.supports_files())
        .filter(|a| a.should_show() && !recommended.iter().any(|r| r.equal(a)))
        .collect();
    others.sort_by_key(|a| a.name().to_lowercase());
    apps.extend(others);
    for (index, app) in apps.iter().enumerate() {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&app.name()))
            .activatable(true)
            .build();
        if index < recommended.len() {
            row.set_subtitle("Recommandée");
        }
        let icon = gtk::Image::builder().pixel_size(32).build();
        icon.set_from_gicon(
            &app.icon()
                .unwrap_or_else(|| gio::ThemedIcon::new("application-x-executable").upcast()),
        );
        row.add_prefix(&icon);
        list.append(&row);
    }

    let search = gtk::SearchEntry::builder().placeholder_text("Rechercher une application").build();
    list.set_filter_func(glib::clone!(
        #[weak]
        search,
        #[upgrade_or]
        true,
        move |row| {
            let wanted = hdg_files_core::search::fold(&search.text());
            row.downcast_ref::<adw::ActionRow>()
                .is_none_or(|r| hdg_files_core::search::fold(&r.title()).contains(&wanted))
        }
    ));
    search.connect_search_changed(glib::clone!(
        #[weak]
        list,
        move |_| list.invalidate_filter()
    ));
    // Le champ garde Échap pour lui : sans cela, la touche ne fermerait pas la fenêtre.
    search.connect_stop_search(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));

    let default = gtk::CheckButton::with_label("Toujours utiliser pour ce type de fichier");
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_start(16)
        .margin_end(16)
        .margin_top(4)
        .margin_bottom(16)
        .build();
    let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).build();
    for child in [search.upcast_ref::<gtk::Widget>(), scroll.upcast_ref(), default.upcast_ref()] {
        content.append(child);
    }
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));

    let (weak, content_type) = (Rc::downgrade(window), content_type.to_owned());
    list.connect_row_activated(glib::clone!(
        #[weak]
        dialog,
        move |_, row| {
            let (Some(window), Some(app)) = (weak.upgrade(), apps.get(row.index() as usize)) else {
                return;
            };
            if default.is_active()
                && let Err(error) = app.set_as_default_for_type(&content_type)
            {
                window.toast(&format!("Choix non enregistré : {}", error.message()));
            }
            launch::with(&window, app, &files);
            dialog.close();
        }
    ));
    dialog.present(Some(&window.widget));
}

pub fn connect_server(window: &Rc<Window>) {
    let dialog = alert(
        "Se connecter à un serveur",
        "Exemples : smb://serveur/partage, sftp://utilisateur@serveur/dossier, dav://serveur.",
        &[("cancel", "Annuler"), ("connect", "Se connecter")],
    );
    dialog.set_response_appearance("connect", SUGGESTED);
    dialog.set_default_response(Some("connect"));
    dialog.set_response_enabled("connect", false);
    let entry = gtk::Entry::builder()
        .placeholder_text("Adresse du serveur")
        .input_purpose(gtk::InputPurpose::Url)
        .activates_default(true)
        .build();
    entry.connect_changed(glib::clone!(
        #[weak]
        dialog,
        move |entry| {
            let text = entry.text();
            let supported = glib::Uri::peek_scheme(text.trim()).is_some_and(|scheme| {
                gio::Vfs::default().supported_uri_schemes().contains(&scheme)
            });
            dialog.set_response_enabled("connect", supported);
        }
    ));
    dialog.set_extra_child(Some(&entry));
    dialog.set_focus(Some(&entry));
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&window.widget)).await == "connect" {
            window.go(Location::parse(&entry.text(), std::path::Path::new("/")));
        }
    });
}

/// Groupe d'éléments encadré, partagé par les dialogues.
fn group(title: &str, rows: &[&gtk::Widget]) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(title).build();
    for row in rows {
        group.add(*row);
    }
    group
}

/// Copie des préférences courantes.
fn config() -> hdg_files_core::config::Config {
    app::state().config.borrow().clone()
}
