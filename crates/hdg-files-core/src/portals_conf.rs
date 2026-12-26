//! Choix du sélecteur de fichiers dans `portals.conf`, le fichier de xdg-desktop-portal.
//!
//! Le fichier appartient à l'utilisateur : une seule clé est modifiée, le reste est rendu à
//! l'octet près, commentaires compris.

use std::path::{Path, PathBuf};

pub const BACKEND: &str = "hdg-files";
const GROUP: &str = "[preferred]";
const KEY: &str = "org.freedesktop.impl.portal.FileChooser";
/// Posé au-dessus d'une clé absente à l'origine : le retour en arrière la retire alors en entier.
const MARK: &str = "# Ajouté par hdg-files --set-portal ; retiré par --unset-portal.";
const HEADER: &str = "\
# Créé par hdg-files --set-portal ; retiré par --unset-portal.
# Ce fichier remplace celui du système : gardez la ligne « default », dont dépendent la capture
# et le partage d'écran.
";

/// Bureaux de `XDG_CURRENT_DESKTOP`, comme les lit xdg-desktop-portal.
pub fn desktops(variable: &str) -> Vec<String> {
    let valid = |d: &&str| {
        !d.is_empty() && d.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    };
    variable.split(':').filter(valid).map(str::to_ascii_lowercase).collect()
}

/// Fichier que le portail retient dans `folder`. Celui d'un bureau passe avant `portals.conf`, et
/// un fichier sans préférence est ignoré.
pub fn find(folder: &Path, desktops: &[String]) -> Option<PathBuf> {
    desktops
        .iter()
        .map(|d| format!("{d}-portals.conf"))
        .chain(["portals.conf".into()])
        .map(|name| folder.join(name))
        .find(|path| std::fs::read_to_string(path).is_ok_and(|t| !preferences(&t).is_empty()))
}

/// Contenu d'un nouveau fichier personnel, d'après celui qu'il va masquer.
pub fn create(system: Option<&str>, desktops: &[String]) -> String {
    let mut lines = system.map(preferences).unwrap_or_default();
    if lines.is_empty() {
        // Sans fichier du système, « * » garde le comportement du portail : le premier trouvé.
        let hyprland = desktops.iter().any(|d| d == "hyprland");
        lines.push(if hyprland { "default=hyprland;gtk" } else { "default=*" });
    }
    format!("{HEADER}\n{GROUP}\n{}\n", lines.join("\n"))
}

/// Place hdg-files en tête des sélecteurs de fichiers. Les autres restent en repli.
pub fn enable(text: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(Into::into).collect();
    if let Some(index) = key_lines(&lines).pop() {
        let mut backends = vec![BACKEND];
        backends.extend(values(&lines[index]).filter(|b| !matches!(*b, BACKEND | "none")));
        if backends.len() == 1 {
            backends.push("gtk");
        }
        lines[index] = format!("{KEY}={}", backends.join(";"));
        return join(&lines);
    }
    let added = [MARK.to_owned(), format!("{KEY}={BACKEND};gtk")];
    match lines.iter().position(|l| l.trim() == GROUP) {
        Some(group) => {
            let end = lines[group + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map_or(lines.len(), |i| group + 1 + i);
            // Après la dernière ligne du groupe, sans avaler l'espace qui le sépare du suivant.
            let last = (group..end).rev().find(|i| !lines[*i].trim().is_empty()).unwrap_or(group);
            lines.splice(last + 1..last + 1, added);
        }
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(GROUP.into());
            lines.extend(added);
        }
    }
    join(&lines)
}

/// Retire hdg-files, et la clé entière si [`enable`] l'avait ajoutée.
pub fn disable(text: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(Into::into).collect();
    for index in key_lines(&lines).into_iter().rev() {
        let all: Vec<&str> = values(&lines[index]).collect();
        if !all.contains(&BACKEND) {
            continue;
        }
        let marked = index > 0 && lines[index - 1] == MARK;
        let kept: Vec<&str> = all.iter().copied().filter(|b| *b != BACKEND).collect();
        if kept.is_empty() || (marked && kept == ["gtk"]) {
            lines.drain(index - usize::from(marked)..=index);
        } else {
            lines[index] = format!("{KEY}={}", kept.join(";"));
            if marked {
                lines.remove(index - 1);
            }
        }
    }
    join(&lines)
}

/// Vrai si le portail choisirait hdg-files avec ce fichier.
pub fn is_enabled(text: &str) -> bool {
    let lines: Vec<String> = text.lines().map(Into::into).collect();
    key_lines(&lines).pop().is_some_and(|i| values(&lines[i]).next() == Some(BACKEND))
}

/// Vrai si le fichier dit quel service répond aux autres portails.
pub fn has_default(text: &str) -> bool {
    preferences(text).iter().any(|l| l.split('=').next().is_some_and(|k| k.trim() == "default"))
}

fn join(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

fn values(line: &str) -> impl Iterator<Item = &str> {
    line.split_once('=')
        .map_or("", |(_, v)| v)
        .split(';')
        .map(str::trim)
        .filter(|backend| !backend.is_empty())
}

/// Lignes `clé=valeur` du groupe `[preferred]`, avec leur rang.
fn entries<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<(usize, &'a str)> {
    let mut inside = false;
    lines
        .enumerate()
        .filter(|(_, line)| {
            let line = line.trim();
            if line.starts_with('[') {
                inside = line == GROUP;
                return false;
            }
            inside && !line.starts_with('#') && line.contains('=')
        })
        .collect()
}

fn preferences(text: &str) -> Vec<&str> {
    entries(text.lines()).into_iter().map(|(_, line)| line.trim()).collect()
}

fn key_lines(lines: &[String]) -> Vec<usize> {
    entries(lines.iter().map(String::as_str))
        .into_iter()
        .filter(|(_, line)| line.split('=').next().is_some_and(|k| k.trim() == KEY))
        .map(|(index, _)| index)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HYPRLAND: &str = "[preferred]\ndefault=hyprland;gtk\n";

    fn active(text: &str) -> Vec<&str> {
        preferences(text)
    }

    #[test]
    fn new_file_keeps_the_system_default() {
        let desktops = desktops("Hyprland");
        for system in [Some(HYPRLAND), None] {
            let created = create(system, &desktops);
            let text = enable(&created);
            assert_eq!(
                active(&text),
                ["default=hyprland;gtk", "org.freedesktop.impl.portal.FileChooser=hdg-files;gtk"]
            );
            assert!(is_enabled(&text) && has_default(&text));
            // Retour en arrière : le fichier redevient celui que l'on a créé, donc supprimable.
            assert_eq!(disable(&text), created);
        }
        assert_eq!(active(&create(None, &[])), ["default=*"]);
    }

    #[test]
    fn existing_file_only_loses_or_gains_the_key() {
        let text = "# à moi\n[preferred]\ndefault = kde;gtk\norg.freedesktop.impl.portal.Secret=gnome-keyring\n\n[autre]\nclé=1\n";
        let enabled = enable(text);
        assert!(
            enabled.contains(&format!("gnome-keyring\n{MARK}\n{KEY}=hdg-files;gtk\n\n[autre]"))
        );
        assert_eq!(enable(&enabled), enabled);
        assert_eq!(disable(&enabled), text);
        assert_eq!(disable(text), text);
    }

    #[test]
    fn existing_choice_becomes_the_fallback() {
        let text = format!("[preferred]\ndefault=gtk\n{KEY} = kde;gtk;\n");
        let enabled = enable(&text);
        assert!(enabled.contains(&format!("{KEY}=hdg-files;kde;gtk\n")));
        assert!(disable(&enabled).contains(&format!("{KEY}=kde;gtk\n")));
        let off = enable(&format!("[preferred]\n{KEY}=none\n"));
        assert!(off.contains(&format!("{KEY}=hdg-files;gtk\n")) && !has_default(&off));
    }

    #[test]
    fn key_of_another_group_is_left_alone() {
        let text = format!("[autre]\n{KEY}=kde\n");
        let enabled = enable(&text);
        assert!(enabled.starts_with(&text) && is_enabled(&enabled));
        assert!(!is_enabled(&text));
        assert!(is_enabled(&enable("")));
    }

    #[test]
    fn desktop_file_wins_over_the_generic_one() {
        let dir = tempfile::tempdir().unwrap();
        let desktops = desktops("Hyprland:../x:wlroots");
        assert_eq!(desktops, ["hyprland", "wlroots"]);
        assert_eq!(find(dir.path(), &desktops), None);
        std::fs::write(dir.path().join("portals.conf"), HYPRLAND).unwrap();
        std::fs::write(dir.path().join("hyprland-portals.conf"), "[preferred]\n").unwrap();
        assert_eq!(find(dir.path(), &desktops).unwrap(), dir.path().join("portals.conf"));
        std::fs::write(dir.path().join("wlroots-portals.conf"), HYPRLAND).unwrap();
        assert_eq!(find(dir.path(), &desktops).unwrap(), dir.path().join("wlroots-portals.conf"));
    }
}
