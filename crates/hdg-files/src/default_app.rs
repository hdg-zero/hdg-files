//! `hdg-files --set-default` : devient le gestionnaire de fichiers par défaut de l'utilisateur.
//!
//! Tout se passe dans le dossier personnel, sans droit administrateur et sans toucher aux
//! fichiers de Nautilus.

use gtk::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::fsutil::write_atomic;

use crate::app::APP_ID;

pub fn set_default() -> glib::ExitCode {
    match apply() {
        Ok(lines) => {
            for line in lines {
                println!("✓ {line}");
            }
            glib::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Erreur : {error}");
            glib::ExitCode::FAILURE
        }
    }
}

fn apply() -> Result<Vec<String>, String> {
    let desktop = format!("{APP_ID}.desktop");
    let info = gio::AppInfo::all()
        .into_iter()
        .find(|a| a.id().as_deref() == Some(&*desktop))
        .ok_or_else(|| {
            format!(
                "{desktop} est introuvable : installez hdg-files avant de le définir par défaut"
            )
        })?;
    info.set_as_default_for_type("inode/directory").map_err(|e| e.message().to_owned())?;

    // Un service personnel passe avant ceux de /usr/share, dont celui de Nautilus.
    let binary = std::env::current_exe().map_err(|e| e.to_string())?;
    let service =
        glib::user_data_dir().join("dbus-1/services/org.freedesktop.FileManager1.service");
    let content = format!(
        "[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec={} --gapplication-service\n",
        binary.display()
    );
    write_atomic(&service, content.as_bytes()).map_err(|e| e.to_string())?;
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        let reloaded = bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ReloadConfig",
            None,
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
        );
        if let Err(error) = reloaded {
            tracing::debug!(%error, "bus de session non rechargé");
        }
    }
    Ok(vec![
        "Les dossiers s'ouvrent avec hdg-files (~/.config/mimeapps.list)".into(),
        format!("« Afficher dans le dossier » utilise hdg-files ({})", service.display()),
        "Si Nautilus est ouvert, fermez-le : nautilus -q".into(),
    ])
}
