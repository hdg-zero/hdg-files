//! Archives, par `bsdtar` (libarchive) : présent sur toute installation d'Arch, dont pacman dépend.
//!
//! bsdtar refuse par défaut les chemins absolus, les `..` et l'écriture à travers un lien. On
//! extrait en plus dans un dossier temporaire, qui n'apparaît qu'une fois l'extraction réussie.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use gio::prelude::*;

use crate::entry::is_one_of;
use crate::error::{Error, Result, check};
use crate::ops::{Failure, Observer, Outcome, Progress, Step, native_path};
use crate::{fsutil, names};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub extension: &'static str,
    pub label: &'static str,
}

pub const FORMATS: [Format; 4] = [
    Format { extension: ".zip", label: "Lisible partout" },
    Format { extension: ".tar.zst", label: "Rapide, pour Linux" },
    Format { extension: ".tar.xz", label: "Compact, pour Linux" },
    Format { extension: ".7z", label: "Compact, multiplateforme" },
];

const ARCHIVE_TYPES: [&str; 33] = [
    "application/zip",
    "application/x-7z-compressed",
    "application/vnd.rar",
    "application/x-rar",
    "application/x-tar",
    "application/gzip",
    "application/x-compressed-tar",
    "application/x-xz-compressed-tar",
    "application/x-bzip-compressed-tar",
    "application/x-bzip2-compressed-tar",
    "application/x-zstd-compressed-tar",
    "application/x-lzma-compressed-tar",
    "application/x-lzip-compressed-tar",
    "application/x-lz4-compressed-tar",
    "application/x-tarz",
    "application/x-bzip",
    "application/x-bzip2",
    "application/bzip2",
    "application/x-xz",
    "application/zstd",
    "application/x-lz4",
    "application/x-lzma",
    "application/x-lzip",
    "application/x-compress",
    "application/x-cpio",
    "application/x-xar",
    "application/x-lha",
    "application/x-archive",
    "application/vnd.debian.binary-package",
    "application/x-rpm",
    "application/x-cd-image",
    "application/vnd.efi.iso",
    "application/vnd.ms-cab-compressed",
];

pub fn is_archive(content_type: &str) -> bool {
    is_one_of(content_type, &ARCHIVE_TYPES)
}

/// Paquets et images de disque : on peut les extraire, mais les ouvrir veut dire autre chose.
const OTHER_USES: [&str; 6] = [
    "application/vnd.debian.binary-package",
    "application/x-rpm",
    "application/x-cd-image",
    "application/vnd.efi.iso",
    "application/x-archive",
    "application/x-cpio",
];

/// Ouvrir ce fichier veut-il dire l'extraire ?
pub fn opens_by_extracting(content_type: &str) -> bool {
    is_archive(content_type) && !is_one_of(content_type, &OTHER_USES)
}

/// Un flux compressé seul (`journal.gz`) n'est pas une archive : bsdtar le refuse, `bsdcat` le lit.
fn is_single_stream(name: &str) -> bool {
    let (_, ext) = names::split_extension(name);
    matches!(
        ext.to_ascii_lowercase().as_str(),
        ".gz" | ".xz" | ".zst" | ".bz2" | ".lz4" | ".lzma" | ".lz" | ".z"
    )
}

/// Crée `dir/name` à partir de `files`, qui doivent être dans le même dossier.
pub fn compress(
    files: &[gio::File],
    dir: &gio::File,
    name: &str,
    observer: &dyn Observer,
    cancel: &gio::Cancellable,
) -> Outcome {
    outcome(name, compress_inner(files, dir, name, observer, cancel))
}

fn compress_inner(
    files: &[gio::File],
    dir: &gio::File,
    name: &str,
    observer: &dyn Observer,
    cancel: &gio::Cancellable,
) -> Result<Step> {
    if let Some(problem) = names::problem(name) {
        return Err(Error::msg(problem));
    }
    let paths: Vec<PathBuf> = files.iter().filter_map(native_path).collect();
    let dest = native_path(dir).ok_or_else(remote)?;
    let base = paths.first().and_then(|p| p.parent()).ok_or_else(remote)?.to_path_buf();
    if paths.len() != files.len() || paths.iter().any(|p| p.parent() != Some(&*base)) {
        return Err(Error::msg(
            "Les éléments à compresser doivent être locaux et dans le même dossier",
        ));
    }

    let totals = crate::stats::measure(files, cancel, |_| {})?;
    let mut progress = Progress { total_items: totals.files + totals.dirs, ..Default::default() };
    let format = FORMATS
        .iter()
        .find(|f| name.ends_with(f.extension))
        .ok_or_else(|| Error::msg("Format d'archive inconnu"))?;
    let temp = dest.join(fsutil::temp_name(format.extension));
    let _guard = Cleanup(&temp);

    let mut command = bsdtar();
    // Les noms passent par l'entrée standard, séparés par des octets nuls : ni « -x » ni
    // « @archive » ne peuvent être pris pour des options.
    command
        .args(["-c", "-v", "-a", "-f"])
        .arg(&temp)
        .arg("-C")
        .arg(&base)
        .args(["--null", "-T", "-"]);
    command.stdin(Stdio::piped());
    let mut input = Vec::new();
    for path in &paths {
        input.extend_from_slice(path.file_name().unwrap_or_default().as_bytes());
        input.push(0);
    }
    run(command, input, cancel, |line| {
        progress.done_items += 1;
        progress.current = line.trim_start_matches("a ").to_owned();
        observer.progress(&progress);
    })?;

    std::fs::File::open(&temp)?.sync_all()?;
    let mut target = dest.join(name);
    while let Err(error) = fsutil::rename_noreplace(&temp, &target) {
        if error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(error.into());
        }
        target =
            dest.join(names::free_name(name, false, |n| dest.join(n).symlink_metadata().is_ok()));
    }
    Ok(Step::Create(gio::File::for_path(target)))
}

/// Extrait chaque archive dans `dir`. Une archive à racine unique garde ce nom ; sinon le contenu
/// est rangé dans un dossier du nom de l'archive.
pub fn extract(
    archives: &[gio::File],
    dir: &gio::File,
    observer: &dyn Observer,
    cancel: &gio::Cancellable,
) -> Outcome {
    let mut total = Outcome::default();
    for archive in archives {
        let name = crate::ops::display_name(archive);
        let one = outcome(&name, extract_inner(archive, dir, observer, cancel));
        total.journal.extend(one.journal);
        total.failures.extend(one.failures);
        if one.cancelled {
            total.cancelled = true;
            break;
        }
    }
    total
}

fn extract_inner(
    archive: &gio::File,
    dir: &gio::File,
    observer: &dyn Observer,
    cancel: &gio::Cancellable,
) -> Result<Step> {
    let source = native_path(archive).ok_or_else(remote)?;
    let dest = native_path(dir).ok_or_else(remote)?;
    let name = crate::ops::display_name(archive);
    let (stem, _) = names::split_extension(&name);
    let temp = dest.join(fsutil::temp_name(""));
    std::fs::create_dir(&temp)?;
    let _guard = Cleanup(&temp);

    let mut progress = Progress { current: name.clone(), ..Default::default() };
    observer.progress(&progress);
    if is_single_stream(&name) {
        decompress_stream(&source, &temp.join(stem), cancel)?;
    } else {
        let mut command = bsdtar();
        command
            .args(["-x", "-v", "--no-same-owner", "--no-same-permissions", "-f"])
            .arg(&source)
            .arg("-C")
            .arg(&temp)
            .stdin(Stdio::null());
        run(command, Vec::new(), cancel, |line| {
            progress.done_items += 1;
            progress.current = line.trim_start_matches("x ").to_owned();
            observer.progress(&progress);
        })?;
    }

    let mut roots = std::fs::read_dir(&temp)?.flatten();
    let first = roots.next().ok_or_else(|| Error::msg("L'archive est vide"))?;
    let (from, wanted, is_dir) = if roots.next().is_none() {
        let is_dir = first.file_type()?.is_dir();
        if is_dir {
            // Renommer un dossier exige d'y écrire : une archive peut l'avoir mis en lecture seule.
            use std::os::unix::fs::PermissionsExt;
            let mode = first.metadata()?.permissions().mode() | 0o700;
            std::fs::set_permissions(first.path(), std::fs::Permissions::from_mode(mode))?;
        }
        (first.path(), first.file_name().to_string_lossy().into_owned(), is_dir)
    } else {
        (temp.clone(), stem.to_owned(), true)
    };
    let mut target =
        dest.join(if from == temp { OsStr::new(&wanted).into() } else { first.file_name() });
    while let Err(error) = fsutil::rename_noreplace(&from, &target) {
        if error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(error.into());
        }
        target = dest
            .join(names::free_name(&wanted, is_dir, |n| dest.join(n).symlink_metadata().is_ok()));
    }
    Ok(Step::Create(gio::File::for_path(target)))
}

fn decompress_stream(source: &Path, target: &Path, cancel: &gio::Cancellable) -> Result<()> {
    let output = std::fs::File::create_new(target)?;
    let mut command = libarchive("bsdcat");
    command.arg(source).stdin(Stdio::null()).stdout(output);
    run(command, Vec::new(), cancel, |_| {})
}

fn bsdtar() -> Command {
    libarchive("bsdtar")
}

fn libarchive(program: &str) -> Command {
    let mut command = Command::new(program);
    // Noms accentués corrects et messages stables, quelle que soit la langue de la session.
    command.env("LC_ALL", "C.UTF-8").stdout(Stdio::null()).stderr(Stdio::piped());
    command
}

fn remote() -> Error {
    Error::msg("Les archives ne sont gérées que sur les disques locaux")
}

fn outcome(name: &str, result: Result<Step>) -> Outcome {
    let mut outcome = Outcome::default();
    match result {
        Ok(step) => outcome.journal.push(step),
        Err(Error::Cancelled) => outcome.cancelled = true,
        Err(error) => outcome.failures.push(Failure { name: name.to_owned(), error }),
    }
    outcome
}

/// Supprime le fichier ou dossier temporaire, sauf s'il a pris son nom définitif.
struct Cleanup<'a>(&'a Path);

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        if self.0.symlink_metadata().is_ok() {
            let _ = fsutil::remove_tree(self.0, &mut || true);
        }
    }
}

/// Lance `command`, transmet son entrée et chaque ligne de `stderr`, et la tue si on annule.
fn run(
    mut command: Command,
    input: Vec<u8>,
    cancel: &gio::Cancellable,
    mut on_line: impl FnMut(&str),
) -> Result<()> {
    check(cancel)?;
    let mut child = command.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::msg("bsdtar ou bsdcat est introuvable : installez le paquet libarchive")
        } else {
            e.into()
        }
    })?;
    let stdin = child.stdin.take();
    let stderr = child.stderr.take();
    let child = Arc::new(Mutex::new(child));
    let killer = cancel.connect_cancelled({
        let child = Arc::clone(&child);
        move |_| {
            let mut child: std::sync::MutexGuard<'_, Child> =
                child.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = child.kill();
        }
    });
    // L'entrée est écrite à part : sinon chacun pourrait attendre l'autre, tuyaux pleins.
    let writer = stdin.map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        })
    });
    let mut last = String::new();
    if let Some(stderr) = stderr {
        for line in BufReader::new(stderr).split(b'\n').map_while(std::result::Result::ok) {
            last = String::from_utf8_lossy(&line).into_owned();
            on_line(&last);
        }
    }
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    // stderr fermé, le processus se termine : l'attente sous verrou est brève.
    let status = child.lock().unwrap_or_else(std::sync::PoisonError::into_inner).wait();
    if let Some(killer) = killer {
        cancel.disconnect_cancelled(killer);
    }
    check(cancel)?;
    if status?.success() {
        return Ok(());
    }
    let detail = last.trim_start_matches("bsdtar: ").trim_start_matches("bsdcat: ").trim();
    if detail.to_ascii_lowercase().contains("passphrase") {
        return Err(Error::msg(
            "Les archives protégées par mot de passe ne sont pas prises en charge",
        ));
    }
    if detail.contains("No space left") {
        return Err(Error::NoSpace("Espace disque insuffisant".into()));
    }
    Err(Error::msg(format!("Échec de l'extraction ou de la compression : {detail}")))
}
