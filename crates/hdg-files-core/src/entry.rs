//! Un élément de dossier, sous forme de données simples transmissibles entre threads.

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Directory,
    File,
    /// Lien symbolique dont la cible n'existe pas.
    BrokenLink,
    /// Tube, socket ou périphérique : jamais ouvert ni copié.
    Special,
    /// Partage réseau ou volume à monter avant de l'ouvrir.
    Mountable,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub file: gio::File,
    /// Nom affichable (UTF-8 valide).
    pub name: String,
    /// Clé de tri naturel : « photo2 » précède « photo10 ».
    pub sort_key: Vec<u8>,
    pub kind: Kind,
    pub content_type: String,
    pub size: u64,
    /// Secondes Unix, 0 si inconnu.
    pub modified: i64,
    pub hidden: bool,
    pub symlink_target: Option<PathBuf>,
    pub is_symlink: bool,
    pub can_write: bool,
    /// Adresse réelle d'un raccourci réseau.
    pub target_uri: Option<String>,
    /// Emplacement d'origine d'un élément de la corbeille.
    pub trash: Option<crate::trash::TrashedItem>,
    /// Renseigné par [`crate::listing::read_details`] seulement : un dossier n'en a pas l'usage.
    pub details: Option<Box<Details>>,
}

/// Ce que montre la fenêtre de propriétés.
#[derive(Debug, Clone, Default)]
pub struct Details {
    /// Secondes Unix, 0 si inconnu.
    pub accessed: i64,
    pub created: i64,
    pub mode: u32,
    pub owner: String,
    pub group: String,
}

/// `content_type` est-il l'un de `known` ?
///
/// Un même format change de nom d'une version de shared-mime-info à l'autre, l'ancien devenant un
/// alias : la comparaison exacte ne sert que de raccourci.
pub(crate) fn is_one_of(content_type: &str, known: &[&str]) -> bool {
    known.contains(&content_type)
        || known.iter().any(|known| gio::content_type_equals(content_type, known))
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Directory
    }
}
