//! Signets partagés avec GTK et Nautilus (`~/.config/gtk-3.0/bookmarks`), et favoris.

use std::io;
use std::path::PathBuf;

use gio::prelude::*;

use crate::fsutil;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub uri: String,
    pub label: Option<String>,
}

impl Bookmark {
    pub fn name(&self) -> String {
        self.label
            .clone()
            .unwrap_or_else(|| crate::ops::display_name(&gio::File::for_uri(&self.uri)))
    }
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
    fn follows_renamed_parent() {
        let from = gio::File::for_path("/a/b");
        let to = gio::File::for_path("/a/c");
        assert_eq!(follow_move("file:///a/b/d", &from, &to).unwrap(), "file:///a/c/d");
        assert_eq!(follow_move("file:///a/bb", &from, &to), None);
    }
}
