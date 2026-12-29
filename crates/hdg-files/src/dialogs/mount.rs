//! Questions posées pendant un montage : identifiants, clé d'un serveur, volume occupé.

use gio::prelude::*;
use glib::object::ObjectExt;

use super::form::{CANCEL, Dialog, Form, Row, Style};
use crate::app;

/// Boutons d'une question de GIO, dont les libellés sont libres.
const ANSWERS: [&str; 6] = ["choix-0", "choix-1", "choix-2", "choix-3", "choix-4", "choix-5"];

/// Opération de montage dont les questions s'affichent dans `window`.
pub fn mount_operation(window: Option<u64>) -> gio::MountOperation {
    let operation = gio::MountOperation::new();
    operation.connect_ask_password(move |operation, message, user, domain, flags| {
        // Sans cela, la réponse par défaut de GIO refuserait aussitôt.
        operation.stop_signal_emission_by_name("ask-password");
        let form = password_form(message, user, domain, flags);
        let operation = operation.clone();
        glib::spawn_future_local(async move {
            let reply = match window.and_then(|id| app::state().window(id)) {
                Some(window) => ask_password(&window, &operation, form).await,
                None => false,
            };
            operation.reply(if reply {
                gio::MountOperationResult::Handled
            } else {
                gio::MountOperationResult::Aborted
            });
        });
    });
    // gio-rs n'a pas de liaison pour ces deux signaux. Le rang est celui de la liste des choix.
    for (signal, rank) in [("ask-question", 2), ("show-processes", 3)] {
        operation.connect_local(signal, false, move |values| {
            let operation = values[0].get::<gio::MountOperation>().ok()?;
            let message = values[1].get::<Option<String>>().ok()?.unwrap_or_default();
            let choices = values[rank].get::<Vec<String>>().ok()?;
            operation.stop_signal_emission_by_name(signal);
            ask(&operation, window, &message, &choices);
            None
        });
    }
    operation
}

/// Première ligne en titre, le reste en explication.
fn split(message: &str) -> (&str, &str) {
    let (title, body) = message.split_once('\n').unwrap_or((message, ""));
    (title.trim(), body.trim())
}

fn password_form(message: &str, user: &str, domain: &str, flags: gio::AskPasswordFlags) -> Form {
    let needs = |flag| flags.contains(flag);
    let (title, body) = split(message);
    let name = needs(gio::AskPasswordFlags::NEED_USERNAME);
    let secret = needs(gio::AskPasswordFlags::NEED_PASSWORD);
    let mut rows = Vec::new();
    if needs(gio::AskPasswordFlags::ANONYMOUS_SUPPORTED) {
        let options = ["Utilisateur enregistré", "Anonyme"];
        rows.push(Row::choice("mode", "Se connecter en tant que", options, 0));
    }
    if name {
        rows.push(Row::text("user", "Nom d'utilisateur", user));
    }
    if needs(gio::AskPasswordFlags::NEED_DOMAIN) {
        rows.push(Row::text("domain", "Domaine", domain));
    }
    if secret {
        rows.push(Row::password("password", "Mot de passe"));
    }
    if needs(gio::AskPasswordFlags::SAVING_SUPPORTED) {
        let options = ["Ne pas retenir", "Jusqu'à la fin de la session", "Toujours"];
        rows.push(Row::choice("save", "Mot de passe", options, 0));
    }
    let focus = if name && user.is_empty() { "user" } else { "password" };
    Form::new(title, body).rows(rows).cancel("Annuler").accept("ok", "Se connecter").focus(focus)
}

async fn ask_password(
    window: &crate::window::Window,
    operation: &gio::MountOperation,
    form: Form,
) -> bool {
    let dialog = Dialog::with_changes(window, form, |dialog, key| {
        if key == "mode" {
            dialog.update(|form| {
                let anonymous = form.value("mode").number() == 1;
                for key in ["user", "domain", "password", "save"] {
                    if let Some(row) = form.row(key) {
                        row.enabled = !anonymous;
                    }
                }
            });
        }
    });
    if dialog.answer().await == CANCEL {
        return false;
    }
    let form = dialog.form.borrow();
    if form.value("mode").number() == 1 {
        operation.set_anonymous(true);
        return true;
    }
    operation.set_username(Some(&form.text("user")));
    operation.set_domain(Some(&form.text("domain")));
    operation.set_password(Some(&form.text("password")));
    operation.set_password_save(match form.value("save").number() {
        0 => gio::PasswordSave::Never,
        1 => gio::PasswordSave::ForSession,
        _ => gio::PasswordSave::Permanently,
    });
    true
}

fn ask(operation: &gio::MountOperation, window: Option<u64>, message: &str, choices: &[String]) {
    let (title, body) = split(message);
    let mut form = Form::new(title, body);
    for (id, label) in ANSWERS.into_iter().zip(choices) {
        form = form.button(id, label, Style::Plain);
    }
    let operation = operation.clone();
    glib::spawn_future_local(async move {
        let answer = match window.and_then(|id| app::state().window(id)) {
            Some(window) => Dialog::open(&window, form).answer().await,
            None => CANCEL.into(),
        };
        match ANSWERS.iter().position(|id| *id == answer) {
            Some(index) => {
                operation.set_choice(index as i32);
                operation.reply(gio::MountOperationResult::Handled);
            }
            None => operation.reply(gio::MountOperationResult::Aborted),
        }
    });
}
