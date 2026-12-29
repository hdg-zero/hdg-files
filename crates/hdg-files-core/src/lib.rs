//! Moteur de hdg-files, indépendant de l'interface.
//!
//! Tout passe par [`gio::File`] : un dossier local, un partage SMB et un téléphone MTP se
//! manipulent de la même façon. Les fichiers locaux suivent des chemins plus rapides et plus
//! sûrs (reflink, `copy_file_range`, `renameat2`), voir [`ops`].
//!
//! Aucune fonction ne connaît l'interface : les appels bloquants se font dans un thread de travail et
//! l'interface est prévenue par des traits ou des fermetures.

#![forbid(unsafe_code)]

pub mod archive;
pub mod batch_rename;
pub mod bookmarks;
pub mod chooser;
pub mod config;
pub mod entry;
pub mod error;
pub mod format;
pub mod fsutil;
pub mod listing;
pub mod names;
pub mod ops;
pub mod pdf;
pub mod portals_conf;
pub mod probe;
pub mod search;
pub mod stats;
pub mod thumbnail;
pub mod trash;

pub use entry::{Entry, Kind};
pub use error::{Error, Result};
