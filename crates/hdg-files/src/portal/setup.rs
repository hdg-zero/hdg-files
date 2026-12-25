//! `hdg-files --set-portal` et `--unset-portal` : choisit le sélecteur de fichiers du bureau.
//!
//! Tout s'écrit dans `~/.config/xdg-desktop-portal/`. Aucun service n'est redémarré : la commande
//! est affichée, car elle interrompt un partage d'écran en cours.

use std::path::{Path, PathBuf};

use gtk::glib;
use hdg_files_core::fsutil::write_atomic;
use hdg_files_core::portals_conf as conf;

const FOLDER: &str = "xdg-desktop-portal";
const RESTART: &str =
    "systemctl --user daemon-reload && systemctl --user restart xdg-desktop-portal.service";

pub fn set() -> glib::ExitCode {
    report(enable())
}

pub fn unset() -> glib::ExitCode {
    report(disable())
}

fn report(result: Result<Vec<String>, String>) -> glib::ExitCode {
    match result {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            glib::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Erreur : {error}");
            glib::ExitCode::FAILURE
        }
    }
}

fn enable() -> Result<Vec<String>, String> {
    let desktops = desktops()?;
    if !installed(&format!("portals/{}.portal", conf::BACKEND)) {
        return Err("hdg-files.portal est introuvable : installez hdg-files d'abord".into());
    }
    let folder = glib::user_config_dir().join(FOLDER);
    let (path, text) = match conf::find(&folder, &desktops) {
        Some(path) => (path.clone(), read(&path)?),
        None => {
            let path = folder.join(format!("{}-portals.conf", desktops[0]));
            // Présent mais sans préférence : on garde ses commentaires.
            let kept = std::fs::read_to_string(&path).unwrap_or_default();
            (path, kept + &conf::create(system(&desktops).as_deref(), &desktops))
        }
    };
    let new = conf::enable(&text);
    write_atomic(&path, new.as_bytes()).map_err(|e| format!("{} : {e}", path.display()))?;
    let mut lines = vec![
        format!("✓ hdg-files est le sélecteur de fichiers ({})", path.display()),
        "  Les autres portails, dont la capture d'écran, ne changent pas.".into(),
    ];
    if !conf::has_default(&new) {
        lines.push(format!(
            "! {} n'a pas de ligne « default » : le portail choisit seul les autres services.",
            path.display()
        ));
    }
    lines.push("Pour l'appliquer, hors partage d'écran :".into());
    lines.push(format!("  {RESTART}"));
    Ok(lines)
}

fn disable() -> Result<Vec<String>, String> {
    let desktops = desktops()?;
    let folder = glib::user_config_dir().join(FOLDER);
    let Some(path) = conf::find(&folder, &desktops) else {
        return Ok(vec!["hdg-files n'est pas le sélecteur de fichiers : rien à changer.".into()]);
    };
    let text = read(&path)?;
    let new = conf::disable(&text);
    if new == text {
        return Ok(vec!["hdg-files n'est pas le sélecteur de fichiers : rien à changer.".into()]);
    }
    let failed = |e: std::io::Error| format!("{} : {e}", path.display());
    // Le fichier n'a jamais servi qu'à cela : sans lui, celui du système reprend la main.
    let line = if new == conf::create(system(&desktops).as_deref(), &desktops) {
        std::fs::remove_file(&path).map_err(failed)?;
        format!("✓ {} retiré", path.display())
    } else {
        write_atomic(&path, new.as_bytes()).map_err(failed)?;
        format!("✓ hdg-files retiré de {}", path.display())
    };
    Ok(vec![line, "Pour l'appliquer, hors partage d'écran :".into(), format!("  {RESTART}")])
}

fn desktops() -> Result<Vec<String>, String> {
    let list = conf::desktops(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default());
    if list.is_empty() {
        return Err("XDG_CURRENT_DESKTOP est vide : lancez la commande depuis votre session \
                    graphique"
            .into());
    }
    Ok(list)
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{} : {e}", path.display()))
}

/// Contenu du fichier que le portail utilise sans fichier personnel, dans son ordre de recherche.
fn system(desktops: &[String]) -> Option<String> {
    glib::system_config_dirs()
        .into_iter()
        .chain([PathBuf::from("/etc")])
        .chain(data_dirs())
        .find_map(|dir| conf::find(&dir.join(FOLDER), desktops))
        .and_then(|path| std::fs::read_to_string(path).ok())
}

fn data_dirs() -> impl Iterator<Item = PathBuf> {
    std::iter::once(glib::user_data_dir())
        .chain(glib::system_data_dirs())
        .chain([PathBuf::from("/usr/share")])
}

fn installed(name: &str) -> bool {
    data_dirs().any(|dir| dir.join(FOLDER).join(name).is_file())
}
