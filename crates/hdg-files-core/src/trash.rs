//! Corbeille FreeDesktop 1.0, sans dépendre de gvfs.
//!
//! Connaître l'emplacement exact de chaque élément jeté rend l'annulation fiable : la
//! restauration vise le fichier `.trashinfo` créé, pas un nom deviné.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode, percent_encode};

use crate::error::{Error, Result};
use crate::probe::{Links, probe};
use crate::{fsutil, names};

const PATH_SET: &AsciiSet =
    &NON_ALPHANUMERIC.remove(b'/').remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// Attente maximale d'un volume. Au-delà, il est injoignable et sa corbeille est ignorée.
const VOLUME_WAIT: Duration = Duration::from_secs(1);

/// Systèmes de fichiers qui n'ont jamais de corbeille, ou dont la lecture peut bloquer.
const SKIPPED_FS: [&str; 18] = [
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "cgroup2",
    "cgroup",
    "securityfs",
    "debugfs",
    "tracefs",
    "bpf",
    "pstore",
    "efivarfs",
    "configfs",
    "mqueue",
    "hugetlbfs",
    "autofs",
    "fuse.portal",
    "fuse.gvfsd-fuse",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashedItem {
    /// Emplacement avant la mise à la corbeille.
    pub original: PathBuf,
    /// Emplacement actuel, dans `files/`.
    pub stored: PathBuf,
    pub info: PathBuf,
    /// Secondes Unix.
    pub deleted_at: i64,
}

/// Un dossier de corbeille, avec la racine à laquelle ses chemins relatifs se rapportent.
#[derive(Debug, Clone)]
pub struct TrashDir {
    root: PathBuf,
    top: Option<PathBuf>,
}

impl TrashDir {
    /// Corbeille personnelle, ou `None` si `$HOME` est inconnu.
    pub fn home() -> Self {
        Self::at(glib::user_data_dir().join("Trash"))
    }

    pub fn at(root: PathBuf) -> Self {
        Self { root, top: None }
    }

    pub fn files_dir(&self) -> PathBuf {
        self.root.join("files")
    }

    fn info_dir(&self) -> PathBuf {
        self.root.join("info")
    }

    fn create(&self) -> std::io::Result<()> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(self.files_dir())?;
        builder.create(self.info_dir())
    }

    /// Corbeilles d'un volume monté : `.Trash/$uid` préparée par l'administrateur, sinon
    /// `.Trash-$uid`.
    fn on_volume(top: &Path) -> Vec<Self> {
        let uid = rustix::process::getuid().as_raw();
        let mut dirs = Vec::new();
        let shared = top.join(".Trash");
        // La norme impose de refuser un `.Trash` sans sticky bit ou qui est un lien.
        if shared.symlink_metadata().is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0) {
            dirs.push(shared.join(uid.to_string()));
        }
        dirs.push(top.join(format!(".Trash-{uid}")));
        dirs.into_iter().map(|root| Self { root, top: Some(top.to_path_buf()) }).collect()
    }

    fn put(&self, path: &Path) -> Result<TrashedItem> {
        // Un volume en lecture seule, ou dont la corbeille appartient à un autre, n'en a pas pour
        // nous. Un échec sur la corbeille personnelle garde sa vraie cause.
        let unusable = |error: std::io::Error| match &self.top {
            Some(_) => Error::TrashUnavailable(path.to_path_buf()),
            None => error.into(),
        };
        self.create().map_err(unusable)?;
        let name = path.file_name().ok_or_else(|| Error::msg("Chemin invalide"))?;
        let recorded = match &self.top {
            Some(top) => path.strip_prefix(top).unwrap_or(path),
            None => path,
        };
        let now = glib::DateTime::now_local().map_err(|e| Error::msg(e.to_string()))?;
        let content = format!(
            "[Trash Info]\nPath={}\nDeletionDate={}\n",
            percent_encode(recorded.as_os_str().as_bytes(), PATH_SET),
            now.format("%Y-%m-%dT%H:%M:%S").map_err(|e| Error::msg(e.to_string()))?
        );

        for candidate in stored_names(name) {
            let mut info_name = candidate.clone();
            info_name.push(".trashinfo");
            let info = self.info_dir().join(info_name);
            // La création exclusive du .trashinfo réserve le nom entre applications.
            let mut file =
                match fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&info) {
                    Ok(file) => file,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(unusable(e)),
                };
            let stored = self.files_dir().join(&candidate);
            let moved = file
                .write_all(content.as_bytes())
                .and_then(|()| fsutil::rename_noreplace(path, &stored));
            match moved {
                Ok(()) => {
                    return Ok(TrashedItem {
                        original: path.to_path_buf(),
                        stored,
                        info,
                        deleted_at: now.to_unix(),
                    });
                }
                Err(e) => {
                    let _ = fs::remove_file(&info);
                    // Un orphelin occupe déjà ce nom dans files/ : on passe au suivant.
                    if e.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(match e.kind() {
                            std::io::ErrorKind::CrossesDevices => {
                                Error::TrashUnavailable(path.to_path_buf())
                            }
                            _ => e.into(),
                        });
                    }
                }
            }
        }
        Err(Error::TrashUnavailable(path.to_path_buf()))
    }

    fn list_into(&self, out: &mut Vec<TrashedItem>) {
        let Ok(entries) = fs::read_dir(self.info_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let info = entry.path();
            if info.extension() != Some(OsStr::new("trashinfo")) {
                continue;
            }
            let Some(stem) = info.file_stem() else { continue };
            let stored = self.files_dir().join(stem);
            if stored.symlink_metadata().is_err() {
                continue;
            }
            let Some((path, deleted_at)) = fs::read(&info).ok().and_then(|d| parse_info(&d)) else {
                continue;
            };
            let original = match &self.top {
                Some(top) => top.join(path),
                None => path,
            };
            out.push(TrashedItem { original, stored, info, deleted_at });
        }
    }
}

/// `nom.txt`, `nom 2.txt`, `nom 3.txt`… Le nom d'origine complet reste dans le `.trashinfo`.
fn stored_names(name: &OsStr) -> impl Iterator<Item = OsString> + '_ {
    let text = name.to_str().filter(|n| n.len() + ".trashinfo".len() + 8 <= 255);
    (1u32..100_000).map(move |n| match text {
        Some(text) if n == 1 => text.into(),
        Some(text) => {
            let (stem, ext) = names::split_extension(text);
            format!("{stem} {n}{ext}").into()
        }
        // Nom trop long ou non UTF-8 : on tronque les octets.
        None => {
            let mut bytes = name.as_bytes()[..name.len().min(200)].to_vec();
            bytes.extend_from_slice(format!(".{n}").as_bytes());
            OsString::from_vec(bytes)
        }
    })
}

fn parse_info(data: &[u8]) -> Option<(PathBuf, i64)> {
    let text = std::str::from_utf8(data).ok()?;
    let value = |key: &str| {
        text.lines().skip_while(|l| l.trim() != "[Trash Info]").find_map(|l| l.strip_prefix(key))
    };
    let path: Vec<u8> = percent_decode(value("Path=")?.as_bytes()).collect();
    let deleted_at = value("DeletionDate=")
        .and_then(|d| glib::DateTime::from_iso8601(d.trim(), Some(&glib::TimeZone::local())).ok())
        .map_or(0, |d| d.to_unix());
    Some((PathBuf::from(OsString::from_vec(path)), deleted_at))
}

/// Met un élément local à la corbeille de son volume.
pub fn put(path: &Path) -> Result<TrashedItem> {
    let device = path.symlink_metadata()?.dev();
    let home = TrashDir::home();
    if home_device(&home).is_some_and(|d| d == device) {
        return home.put(path);
    }
    let parent = path.parent().ok_or_else(|| Error::TrashUnavailable(path.to_path_buf()))?;
    let parent = parent.canonicalize()?;
    let top =
        fsutil::mount_point(&parent).ok_or_else(|| Error::TrashUnavailable(path.to_path_buf()))?;
    let path = parent.join(path.file_name().unwrap_or_default());
    let mut dirs = TrashDir::on_volume(&top);
    // Sous-volume btrfs imbriqué : autre périphérique, mais même point de montage.
    dirs.push(home);
    for dir in dirs {
        match dir.put(&path) {
            Err(Error::TrashUnavailable(_)) => {}
            // Élément protégé, disque plein : proposer une suppression définitive serait trompeur.
            other => return other,
        }
    }
    Err(Error::TrashUnavailable(path))
}

fn home_device(home: &TrashDir) -> Option<u64> {
    home.create().ok()?;
    Some(home.files_dir().metadata().ok()?.dev())
}

/// `path` est-il déjà dans une corbeille ? L'y remettre ferait perdre son emplacement d'origine.
pub fn contains(path: &Path) -> bool {
    path.starts_with(TrashDir::home().files_dir())
        || path.components().any(|part| {
            let name = part.as_os_str().as_bytes();
            name == b".Trash" || name.starts_with(b".Trash-")
        })
}

/// Tous les dossiers de corbeille existants : personnel puis volumes montés qui répondent.
///
/// Peut attendre un volume : à appeler hors du thread de l'interface, comme [`list`] et
/// [`is_empty`].
pub fn dirs() -> Vec<TrashDir> {
    let mut dirs = vec![TrashDir::home()];
    let mut mounts = fsutil::mounts();
    mounts.retain(|mount| !SKIPPED_FS.contains(&mount.fs_type.as_str()));
    // Interrogés ensemble : plusieurs volumes injoignables ne cumulent pas leurs attentes.
    for mount in &mounts {
        probe(&mount.path, Links::Follow, Duration::ZERO);
    }
    for mount in mounts {
        if !probe(&mount.path, Links::Follow, VOLUME_WAIT).is_waiting() {
            dirs.extend(TrashDir::on_volume(&mount.path).into_iter().filter(|d| d.root.is_dir()));
        }
    }
    dirs
}

pub fn list() -> Vec<TrashedItem> {
    let mut items = Vec::new();
    for dir in dirs() {
        dir.list_into(&mut items);
    }
    items
}

pub fn is_empty() -> bool {
    dirs().iter().all(|dir| {
        fs::read_dir(dir.files_dir()).map_or(true, |mut entries| entries.next().is_none())
    })
}

/// Remet un élément à sa place, en recréant les dossiers disparus.
/// Si le nom est repris, un nom libre est choisi : rien n'est écrasé.
pub fn restore(item: &TrashedItem) -> Result<PathBuf> {
    let parent =
        item.original.parent().ok_or_else(|| Error::msg("Emplacement d'origine inconnu"))?;
    fs::create_dir_all(parent)?;
    let is_dir = item.stored.symlink_metadata()?.is_dir();
    let mut target = item.original.clone();
    loop {
        match fsutil::rename_noreplace(&item.stored, &target) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let name = item.original.file_name().unwrap_or_default().to_string_lossy();
                target = parent.join(names::free_name(&name, is_dir, |n| {
                    parent.join(n).symlink_metadata().is_ok()
                }));
            }
            Err(e) => return Err(e.into()),
        }
    }
    let _ = fs::remove_file(&item.info);
    Ok(target)
}

/// Supprime définitivement un élément de la corbeille.
///
/// Le `.trashinfo` disparaît en dernier : une suppression interrompue reste visible.
pub fn purge(item: &TrashedItem, step: &mut dyn FnMut() -> bool) -> Result<()> {
    fsutil::remove_tree(&item.stored, step)?;
    let _ = fs::remove_file(&item.info);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, TrashDir) {
        let tmp = tempfile::tempdir().unwrap();
        let trash = TrashDir::at(tmp.path().join("Trash"));
        (tmp, trash)
    }

    #[test]
    fn round_trip_with_odd_name() {
        let (tmp, trash) = setup();
        let path = tmp.path().join("50 % réduc\n.txt");
        fs::write(&path, "x").unwrap();
        let item = trash.put(&path).unwrap();
        assert!(!path.exists());

        let mut listed = Vec::new();
        trash.list_into(&mut listed);
        assert_eq!(listed, std::slice::from_ref(&item));

        assert_eq!(restore(&item).unwrap(), path);
        assert_eq!(fs::read_to_string(&path).unwrap(), "x");
        assert!(!item.info.exists());
    }

    #[test]
    fn same_name_twice_then_restore_without_overwrite() {
        let (tmp, trash) = setup();
        let path = tmp.path().join("a.txt");
        fs::write(&path, "1").unwrap();
        let first = trash.put(&path).unwrap();
        fs::write(&path, "2").unwrap();
        let second = trash.put(&path).unwrap();
        assert_ne!(first.stored, second.stored);

        assert_eq!(restore(&second).unwrap(), path);
        assert_eq!(restore(&first).unwrap(), tmp.path().join("a (2).txt"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "2");
    }

    #[test]
    fn restore_recreates_parent() {
        let (tmp, trash) = setup();
        let dir = tmp.path().join("parent");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("a"), "").unwrap();
        let item = trash.put(&dir.join("a")).unwrap();
        fs::remove_dir(&dir).unwrap();
        restore(&item).unwrap();
        assert!(dir.join("a").exists());
    }

    #[test]
    fn long_and_non_utf8_names() {
        let (tmp, trash) = setup();
        for name in [OsString::from("n".repeat(255)), OsString::from_vec(vec![b'a', 0xff])] {
            let path = tmp.path().join(&name);
            fs::write(&path, "").unwrap();
            let item = trash.put(&path).unwrap();
            assert_eq!(restore(&item).unwrap(), path);
        }
    }

    #[test]
    fn recognizes_trashed_items() {
        assert!(contains(&TrashDir::home().files_dir().join("a.txt")));
        assert!(contains(Path::new("/mnt/cle/.Trash-1000/files/a.txt")));
        assert!(!contains(Path::new("/mnt/cle/Trash/a.txt")));
    }

    #[test]
    fn shared_trash_requires_sticky_bit() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join(".Trash")).unwrap();
        assert_eq!(TrashDir::on_volume(tmp.path()).len(), 1);
    }

    #[test]
    fn purge_removes_both_files() {
        let (tmp, trash) = setup();
        let dir = tmp.path().join("d");
        fs::create_dir_all(dir.join("e")).unwrap();
        let item = trash.put(&dir).unwrap();
        purge(&item, &mut || true).unwrap();
        assert!(!item.stored.exists() && !item.info.exists());
    }
}
