//! Dialogues : saisie de noms, confirmations, conflits et préférences.

mod batch;
mod form;
mod mount;
mod names;
mod settings;

use std::rc::Rc;

use gio::prelude::*;
use hdg_files_core::chooser::{Method, Request};
use hdg_files_core::ops::{Answer, Conflict, Failure, Resolution, display_name};
use hdg_files_core::trash::TrashedItem;
use hdg_files_core::{format, listing};

use crate::location::Location;
use crate::portal::Picker;
use crate::window::Window;
use crate::{jobs, launch};

pub use form::{CANCEL, Dialog, Form, Group, Row, answer, set_field, window_closed};
use form::{Item, Kind, Style};
pub use mount::mount_operation;
pub use names::{ask_bookmark_name, ask_folder_name, compress, new_document, new_folder, rename};
pub use settings::{about, preferences, shortcuts};

/// Demande quoi faire d'un nom déjà pris.
pub async fn conflict(window: &Rc<Window>, conflict: &Conflict) -> Answer {
    let merge = conflict.source_is_dir && conflict.target_is_dir;
    let name = display_name(&conflict.target);
    let (title, body, replace, style) = if merge {
        (
            format!("Fusionner le dossier « {name} » ?"),
            "Un dossier du même nom existe déjà. Ses fichiers sont gardés, et chaque doublon vous \
             sera signalé.",
            "Fusionner",
            Style::Suggested,
        )
    } else {
        (
            format!("Remplacer « {name} » ?"),
            "Un élément du même nom existe déjà. L'ancien ira à la corbeille.",
            "Remplacer",
            Style::Destructive,
        )
    };
    let mut form = Form::new(title, body);
    if !merge {
        let existing = Row::info("existing", "Existant", summary(&conflict.target).await);
        let new = Row::info("new", "Nouveau", summary(&conflict.source).await);
        form = form.rows([existing, new]);
    }
    let mut form = form
        .rows([
            Row::text("name", "Nouveau nom", &conflict.suggested),
            Row::check("all", "Appliquer à tous les conflits suivants"),
        ])
        .cancel("Annuler")
        .button("skip", "Ignorer", Style::Plain)
        .button("rename", "Garder les deux", Style::Plain)
        .button("replace", replace, style);
    form.default = Some("rename");
    let dialog = Dialog::with_changes(window, form, |dialog, _| {
        dialog.update(|form| {
            let problem = hdg_files_core::names::problem(&form.text("name"));
            // Un nom choisi à la main ne vaut que pour cet élément.
            let all = form.value("all").on();
            form.enable("rename", all || problem.is_none());
            if let Some(row) = form.row("name") {
                row.enabled = !all;
                row.error = problem.filter(|_| !all).map(Into::into);
            }
        });
    });
    let response = dialog.answer().await;
    let form = dialog.form.borrow();
    let (apply_to_all, name) = (form.value("all").on(), form.text("name"));
    let resolution = match response.as_str() {
        "replace" => Resolution::Replace,
        "skip" => Resolution::Skip,
        "rename" if apply_to_all || name == conflict.suggested => Resolution::KeepBoth,
        "rename" => Resolution::Rename(name),
        _ => Resolution::Cancel,
    };
    Answer { resolution, apply_to_all }
}

async fn summary(file: &gio::File) -> String {
    let target = file.clone();
    let entry =
        gio::spawn_blocking(move || listing::read_one(&target, &gio::Cancellable::new())).await;
    match entry {
        Ok(Ok(e)) => format!("{}, modifié : {}", format::size(e.size), format::date(e.modified)),
        _ => String::new(),
    }
}

/// Question dont la réponse prudente est « Annuler ».
async fn confirm(window: &Window, title: &str, body: &str, accept: &str, style: Style) -> bool {
    let form = Form::new(title, body).cancel("Annuler").button("accept", accept, style);
    Dialog::open(window, form).answer().await == "accept"
}

/// Demande avant de rendre à une application l'adresse d'un fichier existant.
pub async fn confirm_overwrite(window: &Window, name: &str) -> bool {
    confirm(
        window,
        &format!("Remplacer « {name} » ?"),
        "Ce fichier existe déjà. L'application écrira à sa place, sans passer par la corbeille.",
        "Remplacer",
        Style::Destructive,
    )
    .await
}

/// Demande avant d'ouvrir beaucoup d'éléments à la fois.
pub async fn confirm_open(window: &Rc<Window>, count: usize) -> bool {
    confirm(
        window,
        &format!("Ouvrir {} ?", format::count(count as u64, "élément", "éléments")),
        "Chaque dossier prendra un onglet, et chaque fichier s'ouvrira dans son application.",
        "Tout ouvrir",
        Style::Suggested,
    )
    .await
}

pub fn confirm_delete(window: &Rc<Window>, files: Vec<gio::File>, no_trash: bool) {
    if files.is_empty() {
        return;
    }
    let title = format!("Supprimer définitivement {} ?", jobs::describe(&files));
    let body = if no_trash {
        "Ce volume n'a pas de corbeille. La suppression est immédiate et irréversible."
    } else {
        "Cette action est irréversible."
    };
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        if confirm(&window, &title, body, "Supprimer", Style::Destructive).await {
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
    let title = format!("Supprimer définitivement {what} ?");
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        let body = "Le contenu quittera la corbeille sans retour possible.";
        if confirm(&window, &title, body, "Supprimer", Style::Destructive).await {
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
    let text: Vec<String> = failures.iter().take(500).map(line).collect();
    let form = Form::new(
        format::count(failures.len() as u64, "élément en échec", "éléments en échec"),
        format!("{title}. Les autres éléments ont été traités."),
    );
    Dialog::open(window, form.rows([Row::note(text.join("\n"))]).cancel("Fermer"));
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
    let options = glib::VariantDict::new(None);
    options.insert("directory", true);
    options.insert("accept_label", accept);
    let request = Request::parse(Method::OpenFile, "", accept, &options.end());
    let start = files[0].parent().map_or_else(Location::home, Location::Folder);
    let owner = Rc::downgrade(window);
    Picker::choose_folder(window, request, start, move |dest| {
        if let Some(window) = owner.upgrade() {
            then(&window, files, dest);
        }
    });
}

/// Choix d'une application, avec la possibilité d'en faire celle par défaut.
pub fn open_with(window: &Rc<Window>, files: Vec<gio::File>, content_type: &str) {
    let recommended = gio::AppInfo::recommended_for_type(content_type);
    let mut apps = recommended.clone();
    let mut others: Vec<_> = gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show() && (a.supports_uris() || a.supports_files()))
        .filter(|a| !recommended.iter().any(|r| r.equal(a)))
        .collect();
    others.sort_by_key(|a| a.name().to_lowercase());
    apps.extend(others);
    let count = recommended.len();
    let list = move |apps: &[gio::AppInfo], wanted: &str| -> (Vec<Item>, Vec<usize>) {
        let wanted = hdg_files_core::search::fold(wanted);
        let matches = |a: &gio::AppInfo| hdg_files_core::search::fold(&a.name()).contains(&wanted);
        let found = apps.iter().enumerate().filter(|(_, a)| matches(a));
        found
            .map(|(index, app)| {
                let detail = if index < count { "Recommandée" } else { "" };
                let item = Item {
                    title: app.name().into(),
                    detail: detail.into(),
                    themed: app_icons(app),
                    error: None,
                };
                (item, index)
            })
            .unzip()
    };
    let (items, _) = list(&apps, "");
    let mut form = Form::new("Ouvrir avec", "")
        .rows([
            Row::text("search", "", "").placeholder("Rechercher une application"),
            Row::list(Kind::List, "app", items),
            Row::check("default", "Toujours utiliser pour ce type de fichier"),
        ])
        .cancel("Annuler")
        .focus("search");
    form.panel = true;
    let (weak, content_type) = (Rc::downgrade(window), content_type.to_owned());
    Dialog::with_changes(window, form, move |dialog, key| {
        let (wanted, chosen, default) = {
            let form = dialog.form.borrow();
            (form.text("search"), form.value("app"), form.value("default").on())
        };
        let (items, indexes) = list(&apps, &wanted);
        match key {
            "search" => dialog.update(|form| {
                if let Some(row) = form.row("app") {
                    row.items = items;
                }
            }),
            "app" => {
                let app = indexes.get(chosen.number()).and_then(|i| apps.get(*i));
                let (Some(window), Some(app)) = (weak.upgrade(), app) else { return };
                if default && let Err(error) = app.set_as_default_for_type(&content_type) {
                    window.toast(&format!("Choix non enregistré : {}", error.message()));
                }
                launch::with(&window, app, &files);
                dialog.close();
            }
            _ => {}
        }
    });
}

/// Icône d'une application : noms du thème, ou chemin d'un fichier.
fn app_icons(app: &gio::AppInfo) -> Vec<String> {
    let Some(icon) = app.icon() else { return Vec::new() };
    if let Some(themed) = icon.downcast_ref::<gio::ThemedIcon>() {
        return themed.names().iter().map(ToString::to_string).collect();
    }
    let file = icon.downcast_ref::<gio::FileIcon>().and_then(|i| i.file().path());
    file.map(|p| p.to_string_lossy().into_owned()).into_iter().collect()
}

pub fn connect_server(window: &Rc<Window>) {
    let schemes = gio::Vfs::default().supported_uri_schemes();
    let body = if schemes.iter().any(|s| s == "sftp" || s == "smb") {
        "Exemples : smb://serveur/partage, sftp://utilisateur@serveur/dossier, dav://serveur."
    } else {
        "Le paquet gvfs n'est pas installé : il apporte SFTP, WebDAV et FTP, et gvfs-smb les \
         partages Windows."
    };
    let mut form = Form::new("Se connecter à un serveur", body)
        .rows([Row::text("address", "Adresse du serveur", "")])
        .cancel("Annuler")
        .accept("connect", "Se connecter")
        .focus("address");
    form.enable("connect", false);
    let dialog = Dialog::with_changes(window, form, move |dialog, _| {
        dialog.update(|form| {
            let text = form.text("address");
            let scheme = glib::Uri::peek_scheme(text.trim());
            form.enable("connect", scheme.is_some_and(|s| schemes.contains(&s)));
        });
    });
    let window = Rc::clone(window);
    glib::spawn_future_local(async move {
        if dialog.answer().await != CANCEL {
            let address = dialog.form.borrow().text("address");
            window.go(Location::parse(&address, std::path::Path::new("/")));
        }
    });
}
