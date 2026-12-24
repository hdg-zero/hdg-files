//! Erreur unique du moteur, avec un message français prêt à afficher.

use std::io;
use std::path::PathBuf;

use gio::prelude::*;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// L'utilisateur a annulé : ce n'est pas un échec à signaler.
    Cancelled,
    /// Le volume n'a pas de corbeille utilisable : l'interface propose la suppression définitive.
    TrashUnavailable(PathBuf),
    /// Emplacement distant à monter avant de le lire.
    NotMounted,
    /// Plus de place sur la destination : poursuivre échouerait pour chaque fichier.
    NoSpace(String),
    Failed(String),
}

impl Error {
    pub fn msg(text: impl Into<String>) -> Self {
        Self::Failed(text.into())
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    /// Une erreur fatale arrête toute l'opération, les autres sont relevées par élément.
    pub fn is_fatal(&self) -> bool {
        matches!(self, Self::Cancelled | Self::NoSpace(_))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Opération annulée"),
            Self::NotMounted => f.write_str("Cet emplacement n'est pas monté"),
            Self::TrashUnavailable(path) => {
                write!(f, "Aucune corbeille disponible pour « {} »", path.display())
            }
            Self::NoSpace(text) | Self::Failed(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        use io::ErrorKind as K;
        let text = match err.kind() {
            K::PermissionDenied => "Permission refusée",
            K::NotFound => "Fichier ou dossier introuvable",
            K::AlreadyExists => "Un élément porte déjà ce nom",
            K::ReadOnlyFilesystem => "Système de fichiers en lecture seule",
            K::DirectoryNotEmpty => "Le dossier n'est pas vide",
            K::FileTooLarge => "Fichier trop volumineux pour ce système de fichiers",
            K::ResourceBusy => "Ressource occupée",
            K::InvalidFilename => "Nom trop long ou refusé par le système de fichiers",
            K::NotADirectory => "Ce n'est pas un dossier",
            K::StorageFull => return Self::NoSpace("Espace disque insuffisant".into()),
            K::QuotaExceeded => return Self::NoSpace("Quota de disque dépassé".into()),
            _ => return Self::Failed(err.to_string()),
        };
        Self::Failed(text.into())
    }
}

impl From<rustix::io::Errno> for Error {
    fn from(err: rustix::io::Errno) -> Self {
        io::Error::from(err).into()
    }
}

impl From<glib::Error> for Error {
    fn from(err: glib::Error) -> Self {
        use gio::IOErrorEnum as E;
        match err.kind::<E>() {
            Some(E::Cancelled) => Self::Cancelled,
            Some(E::NoSpace) => Self::NoSpace("Espace disque insuffisant".into()),
            Some(E::NotMounted) => Self::NotMounted,
            Some(E::PermissionDenied) => Self::msg("Permission refusée"),
            Some(E::NotFound) => Self::msg("Fichier ou dossier introuvable"),
            Some(E::Exists) => Self::msg("Un élément porte déjà ce nom"),
            Some(E::ReadOnly) => Self::msg("Système de fichiers en lecture seule"),
            _ => Self::Failed(err.message().to_string()),
        }
    }
}

/// Traduit l'annulation GIO en [`Error::Cancelled`].
pub fn check(cancel: &gio::Cancellable) -> Result<()> {
    if cancel.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
}
