//! Emplacements affichables : dossiers réels et vues spéciales.

use std::path::PathBuf;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use hdg_files_core::ops::{display_name, native_path};

#[derive(Debug, Clone)]
pub enum Location {
    Folder(gio::File),
    Trash,
    Recent,
    Starred,
}

impl PartialEq for Location {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Folder(a), Self::Folder(b)) => a.equal(b),
            (Self::Trash, Self::Trash)
            | (Self::Recent, Self::Recent)
            | (Self::Starred, Self::Starred) => true,
            _ => false,
        }
    }
}

impl Location {
    pub fn home() -> Self {
        Self::Folder(gio::File::for_path(glib::home_dir()))
    }

    pub fn for_file(file: gio::File) -> Self {
        match file.uri().trim_end_matches('/') {
            "trash:" => Self::Trash,
            "recent:" => Self::Recent,
            "starred:" => Self::Starred,
            _ => Self::Folder(file),
        }
    }

    /// Interprète une saisie : adresse, chemin absolu, `~/…` ou chemin relatif à `cwd`.
    pub fn parse(text: &str, cwd: &std::path::Path) -> Self {
        let text = text.trim();
        if let Some(rest) = text.strip_prefix('~')
            && (rest.is_empty() || rest.starts_with('/'))
        {
            let path = glib::home_dir().join(rest.trim_start_matches('/'));
            return Self::Folder(gio::File::for_path(path));
        }
        let is_uri = glib::Uri::peek_scheme(text).is_some() && text.contains(":/");
        Self::for_file(if is_uri {
            gio::File::for_uri(text)
        } else {
            gio::File::for_path(cwd.join(text))
        })
    }

    pub fn folder(&self) -> Option<&gio::File> {
        match self {
            Self::Folder(file) => Some(file),
            _ => None,
        }
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.folder().and_then(native_path)
    }

    pub fn uri(&self) -> String {
        match self {
            Self::Folder(file) => file.uri().into(),
            Self::Trash => "trash:///".into(),
            Self::Recent => "recent:///".into(),
            Self::Starred => "starred:///".into(),
        }
    }

    /// Texte de la barre d'adresse : un chemin quand il existe, sinon l'adresse.
    pub fn text(&self) -> String {
        self.path().map_or_else(|| self.uri(), |p| p.to_string_lossy().into_owned())
    }

    pub fn title(&self) -> String {
        match self {
            Self::Trash => "Corbeille".into(),
            Self::Recent => "Récents".into(),
            Self::Starred => "Favoris".into(),
            Self::Folder(file) => folder_title(file),
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Self::Trash => "user-trash-symbolic",
            Self::Recent => "document-open-recent-symbolic",
            Self::Starred => "starred-symbolic",
            Self::Folder(file) => folder_icon(file),
        }
    }

    pub fn parent(&self) -> Option<gio::File> {
        self.folder()?.parent()
    }
}

/// Dossiers personnels standard, avec leur nom français et leur icône.
pub const USER_DIRS: [(glib::UserDirectory, &str, &str); 7] = [
    (glib::UserDirectory::Desktop, "Bureau", "user-desktop-symbolic"),
    (glib::UserDirectory::Documents, "Documents", "folder-documents-symbolic"),
    (glib::UserDirectory::Downloads, "Téléchargements", "folder-download-symbolic"),
    (glib::UserDirectory::Music, "Musique", "folder-music-symbolic"),
    (glib::UserDirectory::Pictures, "Images", "folder-pictures-symbolic"),
    (glib::UserDirectory::Videos, "Vidéos", "folder-videos-symbolic"),
    (glib::UserDirectory::Templates, "Modèles", "folder-templates-symbolic"),
];

fn folder_title(file: &gio::File) -> String {
    match native_path(file) {
        Some(path) if path == glib::home_dir() => "Dossier personnel".into(),
        Some(path) if path.parent().is_none() => "Système de fichiers".into(),
        Some(path) => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        None if file.uri() == "network:///" => "Réseau".into(),
        None if file.parent().is_none() => file
            .find_enclosing_mount(gio::Cancellable::NONE)
            .map_or_else(|_| file.uri().to_string(), |m| m.name().to_string()),
        None => display_name(file),
    }
}

/// Icône symbolique d'un dossier selon son rôle.
pub fn folder_icon(file: &gio::File) -> &'static str {
    let Some(path) = native_path(file) else {
        return if file.uri() == "network:///" {
            "network-workgroup-symbolic"
        } else {
            "folder-remote-symbolic"
        };
    };
    let home = glib::home_dir();
    if path == home {
        return "user-home-symbolic";
    }
    if path.parent().is_none() {
        return "drive-harddisk-symbolic";
    }
    USER_DIRS
        .iter()
        // Un dossier XDG désactivé pointe vers le dossier personnel.
        .find(|(dir, ..)| glib::user_special_dir(*dir).is_some_and(|p| p == path))
        .map_or("folder-symbolic", |(_, _, icon)| icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_user_input() {
        let cwd = std::path::Path::new("/srv");
        let path = |t: &str| Location::parse(t, cwd).path().unwrap();
        assert_eq!(path("/etc"), PathBuf::from("/etc"));
        assert_eq!(path("données"), PathBuf::from("/srv/données"));
        assert_eq!(path("~/x"), glib::home_dir().join("x"));
        assert_eq!(path("a:b"), PathBuf::from("/srv/a:b"));
        assert_eq!(path("file:///tmp/a%20b"), PathBuf::from("/tmp/a b"));
        assert_eq!(Location::parse("trash:///", cwd), Location::Trash);
    }
}
