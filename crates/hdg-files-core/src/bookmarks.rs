//! Signets partagés avec GTK et Nautilus (`~/.config/gtk-3.0/bookmarks`), et favoris.

use std::io;
use std::path::PathBuf;

use gio::prelude::*;

use crate::fsutil;
use crate::probe::{Links, Probe, UI_WAIT, probe};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub uri: String,
    pub label: Option<String>,
}

impl Bookmark {
    pub fn name(&self) -> String {
        self.label.clone().unwrap_or_else(|| self.folder_name())
    }

    /// Nom affiché quand le signet n'a pas de nom choisi.
    pub fn folder_name(&self) -> String {
        crate::ops::display_name(&gio::File::for_uri(&self.uri))
    }

    /// Un nom vide, ou identique à celui du dossier, revient au nom du dossier : le signet le
    /// suivra si le dossier est renommé.
    pub fn rename(&mut self, name: &str) {
        let name = name.trim();
        self.label = (!name.is_empty() && name != self.folder_name()).then(|| name.to_owned());
    }
}

/// Pour chaque dossier, a-t-il disparu ? Les partages ne sont pas interrogés, car cela lancerait
/// leur montage : ils comptent comme présents.
pub fn missing(folders: &[PathBuf]) -> Vec<bool> {
    let mounts = fsutil::mounts();
    let gone = |path: &PathBuf| {
        fsutil::is_on_local_disk(&mounts, path)
            && matches!(probe(path, Links::Follow, UI_WAIT), Probe::Missing)
    };
    folders.iter().map(gone).collect()
}

/// Place le signet `uri` juste avant ou juste après `anchor`. Renvoie `false` si rien ne change.
pub fn reorder(list: &mut Vec<Bookmark>, uri: &str, anchor: &str, after: bool) -> bool {
    let position = |list: &[Bookmark], uri: &str| list.iter().position(|b| b.uri == uri);
    let (Some(from), Some(_)) = (position(list, uri), position(list, anchor)) else {
        return false;
    };
    if uri == anchor {
        return false;
    }
    let moved = list.remove(from);
    let to = position(list, anchor).map_or(from, |i| i + usize::from(after));
    list.insert(to, moved);
    from != to
}

pub fn path() -> PathBuf {
    glib::user_config_dir().join("gtk-3.0/bookmarks")
}

pub fn load() -> Vec<Bookmark> {
    parse(&std::fs::read_to_string(path()).unwrap_or_default())
}

pub fn save(bookmarks: &[Bookmark]) -> io::Result<()> {
    fsutil::write_atomic(&path(), format(bookmarks).as_bytes())
}

fn parse(text: &str) -> Vec<Bookmark> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| match line.split_once(' ') {
            Some((uri, label)) => Bookmark { uri: uri.into(), label: Some(label.trim().into()) },
            None => Bookmark { uri: line.into(), label: None },
        })
        .collect()
}

fn format(bookmarks: &[Bookmark]) -> String {
    let mut out = String::new();
    for bookmark in bookmarks {
        out.push_str(&bookmark.uri);
        if let Some(label) = &bookmark.label {
            out.push(' ');
            // Un retour à la ligne créerait un signet fantôme.
            out.push_str(&label.replace(['\n', '\r'], " "));
        }
        out.push('\n');
    }
    out
}

/// Fichiers favoris, une adresse par ligne dans `~/.local/share/hdg-files/starred`.
pub fn starred_path() -> PathBuf {
    glib::user_data_dir().join("hdg-files/starred")
}

pub fn load_starred() -> Vec<String> {
    std::fs::read_to_string(starred_path())
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(Into::into)
        .collect()
}

pub fn save_starred(uris: &[String]) -> io::Result<()> {
    fsutil::write_atomic(&starred_path(), (uris.join("\n") + "\n").as_bytes())
}

/// Suit un déplacement : un signet ou un favori ne casse pas quand sa cible est renommée.
pub fn follow_move(uri: &str, from: &gio::File, to: &gio::File) -> Option<String> {
    let file = gio::File::for_uri(uri);
    if file.equal(from) {
        return Some(to.uri().into());
    }
    let relative = from.relative_path(&file)?;
    Some(to.resolve_relative_path(relative).uri().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let text = "file:///home/a/Projets\nfile:///mnt/x Disque de travail\n";
        let parsed = parse(text);
        assert_eq!(parsed[0].name(), "Projets");
        assert_eq!(parsed[1].name(), "Disque de travail");
        assert_eq!(format(&parsed), text);
    }

    #[test]
    fn rename_and_back_to_the_folder_name() {
        let mut bookmark = parse("file:///srv/a%20b\n").remove(0);
        bookmark.rename("  Mon dossier / test ");
        assert_eq!(format(&[bookmark.clone()]), "file:///srv/a%20b Mon dossier / test\n");
        for name in ["", "a b"] {
            bookmark.rename("autre");
            bookmark.rename(name);
            assert_eq!(bookmark.label, None);
            assert_eq!(bookmark.name(), "a b");
        }
    }

    #[test]
    fn finds_missing_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let folders = [tmp.path().to_path_buf(), tmp.path().join("perdu")];
        assert_eq!(missing(&folders), [false, true]);
    }

    #[test]
    fn reorder_around_an_anchor() {
        let order = |uri: &str, anchor: &str, after: bool| {
            let mut list = parse("a\nb\nc\nd\n");
            let changed = reorder(&mut list, uri, anchor, after);
            (list.iter().map(|b| b.uri.as_str()).collect::<String>(), changed)
        };
        assert_eq!(order("a", "c", true), ("bcad".into(), true));
        assert_eq!(order("a", "c", false), ("bacd".into(), true));
        assert_eq!(order("d", "a", false), ("dabc".into(), true));
        assert_eq!(order("a", "d", true), ("bcda".into(), true));
        // Déposé à sa place, sur lui-même, ou sur un signet disparu entre-temps.
        assert_eq!(order("b", "a", true), ("abcd".into(), false));
        assert_eq!(order("b", "b", true), ("abcd".into(), false));
        assert_eq!(order("b", "x", true), ("abcd".into(), false));
    }

    #[test]
    fn follows_renamed_parent() {
        let from = gio::File::for_path("/a/b");
        let to = gio::File::for_path("/a/c");
        assert_eq!(follow_move("file:///a/b/d", &from, &to).unwrap(), "file:///a/c/d");
        assert_eq!(follow_move("file:///a/bb", &from, &to), None);
    }
}
