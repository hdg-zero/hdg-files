//! Ouverture des fichiers avec les applications du système, et du terminal.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;

use gio::prelude::*;
use hdg_files_core::{Entry, Kind, archive};

use crate::window::Window;
use crate::{app, dialogs, jobs};

/// Ouvre chaque fichier avec son application par défaut, une seule fois par application.
pub fn open(window: &Rc<Window>, entries: &[Entry]) {
    let mut groups: Vec<(gio::AppInfo, Vec<gio::File>)> = Vec::new();
    let mut unknown: Option<(Vec<gio::File>, &str)> = None;
    for entry in entries {
        // Une archive s'extrait à côté d'elle. « Ouvrir avec… » reste possible.
        if extracts(entry) {
            if let Some(parent) = entry.file.parent() {
                jobs::extract(window, vec![entry.file.clone()], parent);
            }
            continue;
        }
        let app = gio::AppInfo::default_for_type(&entry.content_type, false);
        match app {
            Some(app) => match groups.iter_mut().find(|(a, _)| a.equal(&app)) {
                Some((_, files)) => files.push(entry.file.clone()),
                None => groups.push((app, vec![entry.file.clone()])),
            },
            // Une seule question à la fois, pour les fichiers du même type que le premier.
            None => match &mut unknown {
                Some((files, kind)) if *kind == entry.content_type => {
                    files.push(entry.file.clone());
                }
                Some(_) => {}
                None => unknown = Some((vec![entry.file.clone()], &entry.content_type)),
            },
        }
    }
    for (app, files) in groups {
        with(window, &app, &files);
    }
    if let Some((files, content_type)) = unknown {
        dialogs::open_with(window, files, content_type);
    }
}

/// Ouvrir cet élément l'extrait-il ? bsdtar ne lit que les disques locaux.
pub fn extracts(entry: &Entry) -> bool {
    entry.kind == Kind::File
        && entry.file.is_native()
        && archive::opens_by_extracting(&entry.content_type)
}

pub fn with(window: &Rc<Window>, app: &gio::AppInfo, files: &[gio::File]) {
    let uris: Vec<String> = files.iter().map(|f| f.uri().into()).collect();
    let uris: Vec<&str> = uris.iter().map(String::as_str).collect();
    if let Err(error) = app.launch_uris(&uris, gio::AppLaunchContext::NONE) {
        window.toast(&format!("{} ne s'ouvre pas : {}", app.name(), error.message()));
    }
}

/// Terminaux reconnus, du choix explicite de l'utilisateur au plus générique.
const TERMINALS: [&str; 9] = [
    "xdg-terminal-exec",
    "kitty",
    "ghostty",
    "foot",
    "alacritty",
    "wezterm",
    "ptyxis",
    "gnome-terminal",
    "konsole",
];

pub fn terminal(window: &Rc<Window>, dir: &Path) {
    let configured = app::state().config.borrow().terminal.trim().to_owned();
    let configured = if configured.is_empty() {
        std::env::var("TERMINAL").unwrap_or_default()
    } else {
        configured
    };
    let argv = if configured.is_empty() {
        TERMINALS
            .iter()
            .find(|t| glib::find_program_in_path(t).is_some())
            .map(|t| vec![(*t).into()])
    } else {
        glib::shell_parse_argv(&configured).ok()
    };
    let Some(argv) = argv.filter(|a| !a.is_empty()) else {
        window.toast("Aucun terminal trouvé. Indiquez le vôtre dans les préférences.");
        return;
    };
    run(window, Command::new(&argv[0]).args(&argv[1..]).current_dir(dir));
}

/// Dossier à analyser dans hdg-disk, s'il est installé.
pub fn has_hdg_disk() -> bool {
    glib::find_program_in_path("hdg-disk-gui").is_some()
}

pub fn hdg_disk(window: &Rc<Window>, dir: &Path) {
    run(window, Command::new("hdg-disk-gui").arg(dir));
}

/// Envoi vers un téléphone par hdg-share, s'il est installé.
pub fn has_hdg_share() -> bool {
    glib::find_program_in_path("hdg-share").is_some()
}

/// Ouvre la fenêtre d'envoi de hdg-share avec ces éléments : le choix du téléphone s'y fait.
pub fn hdg_share(window: &Rc<Window>, paths: &[PathBuf]) {
    let argv: Vec<&OsStr> = ["hdg-share", "ui"]
        .map(OsStr::new)
        .into_iter()
        .chain(paths.iter().map(AsRef::as_ref))
        .collect();
    let process = match gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE) {
        Ok(process) => process,
        Err(error) => {
            window.toast(&format!("hdg-share ne démarre pas : {}", error.message()));
            return;
        }
    };
    let window = Rc::downgrade(window);
    glib::spawn_future_local(async move {
        // hdg-share refuse une liste trop longue et sort aussitôt, sans ouvrir de fenêtre.
        let ended = process.wait_future().await;
        if ended.is_ok()
            && process.has_exited()
            && process.exit_status() != 0
            && let Some(window) = window.upgrade()
        {
            window.toast(
                "hdg-share ne s'est pas ouvert. Pour une longue sélection, envoyez plutôt son dossier.",
            );
        }
    });
}

fn run(window: &Rc<Window>, command: &mut Command) {
    match command.stdin(Stdio::null()).spawn() {
        // Un thread attend la fin du processus, sinon il resterait « zombie ».
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(error) => {
            let name = command.get_program().to_string_lossy().into_owned();
            window.toast(&format!("{name} ne démarre pas : {error}"));
        }
    }
}
