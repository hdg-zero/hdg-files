//! Chemin affiché, découpé en dossiers, et complétion de la saisie.

use gio::prelude::*;
use hdg_files_core::ops::native_path;

use crate::location::{self, Location};

/// Nombre de dossiers affichés avant de replier le début du chemin.
const MAX_SEGMENTS: usize = 12;

pub struct Segment {
    pub title: String,
    pub icon: Option<&'static str>,
    pub location: Location,
}

/// Le chemin commence au dossier personnel s'il en fait partie, sinon à la racine.
pub fn segments(location: &Location) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut next = location.folder().cloned();
    if next.is_none() {
        segments.push(Segment {
            title: location.title(),
            icon: Some(location.icon()),
            location: location.clone(),
        });
    }
    let home = glib::home_dir();
    while let Some(file) = next.take() {
        let location = Location::Folder(file.clone());
        let is_home = native_path(&file).is_some_and(|p| p == home);
        let parent = if is_home { None } else { file.parent() };
        let is_root = parent.is_none();
        segments.push(Segment {
            title: location.title(),
            icon: is_root.then(|| location::folder_icon(&file)),
            location,
        });
        if segments.len() < MAX_SEGMENTS {
            next = parent;
        }
    }
    segments.reverse();
    segments
}

pub fn complete(text: &str, cwd: &std::path::Path) -> Option<String> {
    let (dir_text, prefix) =
        text.rsplit_once('/').map_or(("", text), |(d, p)| (&text[..=d.len()], p));
    let dir = Location::parse(if dir_text.is_empty() { "." } else { dir_text }, cwd).path()?;
    let wanted = prefix.to_lowercase();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_lowercase().starts_with(&wanted))
        .filter(|n| prefix.starts_with('.') || !n.starts_with('.'))
        .collect();
    names.sort();
    let first = names.first()?;
    if names.len() == 1 {
        return Some(format!("{dir_text}{first}/"));
    }
    // Plusieurs candidats : on avance jusqu'à la première différence.
    let common = names.iter().skip(1).fold(first.as_str(), |common, name| {
        let end = common
            .char_indices()
            .zip(name.chars())
            .find(|((_, a), b)| a != b)
            .map_or(common.len().min(name.len()), |((i, _), _)| i);
        &common[..end]
    });
    (common.len() > prefix.len()).then(|| format!("{dir_text}{common}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_like_a_shell() {
        let root = std::env::temp_dir().join(format!("hdg-files-complete-{}", std::process::id()));
        for dir in ["Documents", "Données", "Images", ".caché"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let base = root.to_string_lossy().into_owned();
        let complete = |t: &str| super::complete(t, &root);
        assert_eq!(complete(&format!("{base}/im")).unwrap(), format!("{base}/Images/"));
        assert_eq!(complete("D").unwrap(), "Do");
        assert_eq!(complete("Do"), None);
        assert_eq!(complete(".c").unwrap(), ".caché/");
        assert_eq!(complete("zzz"), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn path_starts_at_home() {
        let file = gio::File::for_path(glib::home_dir().join("a/b"));
        let titles: Vec<_> =
            segments(&Location::Folder(file)).into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Dossier personnel", "a", "b"]);
        assert_eq!(segments(&Location::Folder(gio::File::for_path("/usr/lib"))).len(), 3);
    }
}
