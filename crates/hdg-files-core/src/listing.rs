//! Lecture d'un dossier par lots, pour afficher les premiers éléments sans attendre la fin.

use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use gio::prelude::*;

use crate::entry::{Details, Entry, Kind};
use crate::error::{Result, check};
use crate::ops::native_path;
use crate::trash::TrashedItem;
use crate::{fsutil, names};

/// Le type vient du nom (`fast-content-type`) : lire le contenu de chaque fichier rendrait
/// l'ouverture d'un gros dossier très lente. Les fichiers sans extension sont examinés à part.
const ATTRIBUTES: &str = "standard::name,standard::display-name,standard::type,standard::size,\
standard::fast-content-type,standard::is-hidden,standard::is-backup,standard::is-symlink,\
standard::symlink-target,standard::target-uri,time::modified,access::can-write";
const DETAILS: &str = "time::access,time::created,unix::mode,owner::user,owner::group";

const FIRST_BATCH: usize = 200;
const BATCH: usize = 4000;
const BATCH_DELAY: Duration = Duration::from_millis(120);
/// Nombre maximal de fichiers sans extension dont on lit le début.
const MAX_SNIFFED: usize = 4000;
const SNIFF_LEN: usize = 4096;

/// Lit `dir` et passe les éléments à `emit` par lots. `emit` renvoie `false` pour arrêter.
pub fn read_dir(
    dir: &gio::File,
    cancel: &gio::Cancellable,
    mut emit: impl FnMut(Vec<Entry>) -> bool,
) -> Result<()> {
    let entries =
        dir.enumerate_children(ATTRIBUTES, gio::FileQueryInfoFlags::NONE, Some(cancel))?;
    let mut batch = Vec::with_capacity(FIRST_BATCH);
    let mut limit = FIRST_BATCH;
    let mut last = Instant::now();
    let mut sniffed = 0;
    while let Some(info) = entries.next_file(Some(cancel))? {
        let file = dir.child(info.name());
        batch.push(entry(file, &info, &mut sniffed));
        if batch.len() >= limit || last.elapsed() >= BATCH_DELAY {
            if !emit(std::mem::take(&mut batch)) {
                return Ok(());
            }
            limit = BATCH;
            last = Instant::now();
        }
    }
    if !batch.is_empty() {
        emit(batch);
    }
    Ok(())
}

/// Relit un seul élément, après une notification de changement.
pub fn read_one(file: &gio::File, cancel: &gio::Cancellable) -> Result<Entry> {
    check(cancel)?;
    let info = file.query_info(ATTRIBUTES, gio::FileQueryInfoFlags::NONE, Some(cancel))?;
    Ok(entry(file.clone(), &info, &mut 0))
}

/// Relit un élément avec ses dates, son propriétaire et ses permissions.
pub fn read_details(file: &gio::File, cancel: &gio::Cancellable) -> Result<Entry> {
    let mut entry = read_one(file, cancel)?;
    let info = file.query_info(DETAILS, gio::FileQueryInfoFlags::NONE, Some(cancel))?;
    let text =
        |attribute: &str| info.attribute_string(attribute).map(String::from).unwrap_or_default();
    entry.details = Some(Box::new(Details {
        accessed: info.attribute_uint64("time::access") as i64,
        created: info.attribute_uint64("time::created") as i64,
        mode: info.attribute_uint32("unix::mode"),
        owner: text("owner::user"),
        group: text("owner::group"),
    }));
    Ok(entry)
}

/// Éléments de la corbeille, présentés sous leur nom d'origine.
pub fn read_trash(items: Vec<TrashedItem>, cancel: &gio::Cancellable) -> Vec<Entry> {
    items
        .into_iter()
        .filter_map(|item| {
            let mut entry = read_one(&gio::File::for_path(&item.stored), cancel).ok()?;
            entry.name = item.original.file_name()?.to_string_lossy().into_owned();
            entry.sort_key = sort_key(&entry.name);
            entry.hidden = false;
            entry.trash = Some(item);
            Some(entry)
        })
        .collect()
}

/// Clé de tri naturel, comparée octet par octet : sans casse ni accents, et les nombres par
/// valeur. Elle est calculée une seule fois par élément, dans le thread de lecture.
pub fn sort_key(name: &str) -> Vec<u8> {
    let folded = crate::search::fold(name);
    let bytes = folded.as_bytes();
    let mut key = Vec::with_capacity(bytes.len() + name.len() + 4);
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            key.push(bytes[i]);
            i += 1;
            continue;
        }
        let end =
            bytes[i..].iter().position(|b| !b.is_ascii_digit()).map_or(bytes.len(), |n| i + n);
        let digits = &bytes[i..end];
        let digits = &digits[digits.iter().take_while(|b| **b == b'0').count()..];
        // Le nombre de chiffres d'abord : 10 dépasse 9, et un nombre garde sa place parmi les lettres.
        key.extend_from_slice(&[b'0', digits.len().min(255) as u8]);
        key.extend_from_slice(digits);
        i = end;
    }
    key.push(0);
    key.extend_from_slice(name.as_bytes());
    key
}

fn entry(file: gio::File, info: &gio::FileInfo, sniffed: &mut usize) -> Entry {
    let is_symlink = info.is_symlink();
    let kind = match info.file_type() {
        gio::FileType::Directory => Kind::Directory,
        gio::FileType::SymbolicLink => Kind::BrokenLink,
        gio::FileType::Special => Kind::Special,
        gio::FileType::Mountable | gio::FileType::Shortcut => Kind::Mountable,
        _ => Kind::File,
    };
    let name = info.display_name().to_string();
    let size = if kind == Kind::File { info.size().max(0) as u64 } else { 0 };
    let mut content_type = info
        .attribute_string("standard::fast-content-type")
        .map_or_else(|| "application/octet-stream".to_owned(), String::from);
    if kind == Kind::File
        && content_type == "application/octet-stream"
        && *sniffed < MAX_SNIFFED
        && names::split_extension(&name).1.is_empty()
        && let Some(path) = native_path(&file)
    {
        *sniffed += 1;
        if let Some(found) = sniff(&path, &name) {
            content_type = found;
        }
    }
    Entry {
        sort_key: sort_key(&name),
        kind,
        content_type,
        size,
        modified: info.attribute_uint64("time::modified") as i64,
        hidden: info.is_hidden() || info.is_backup(),
        symlink_target: is_symlink.then(|| info.symlink_target()).flatten(),
        is_symlink,
        // Sans information (certains protocoles), on laisse l'opération échouer d'elle-même.
        can_write: !info.has_attribute("access::can-write") || info.boolean("access::can-write"),
        target_uri: info.attribute_string("standard::target-uri").map(String::from),
        trash: None,
        details: None,
        name,
        file,
    }
}

/// Type d'après le début du contenu.
pub fn sniff(path: &Path, name: &str) -> Option<String> {
    let mut data = Vec::with_capacity(SNIFF_LEN);
    // Suit le lien : c'est la cible qui sera ouverte.
    let path = path.canonicalize().ok()?;
    fsutil::open_regular(&path).ok()?.take(SNIFF_LEN as u64).read_to_end(&mut data).ok()?;
    let (guess, _) = gio::content_type_guess(Some(name), Some(&data[..]));
    Some(guess.into())
}

/// Nombre d'éléments d'un dossier local, hors fichiers cachés sauf si `hidden`.
pub fn count_children(path: &Path, hidden: bool) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let count = std::fs::read_dir(path)
        .ok()?
        .flatten()
        .filter(|e| hidden || !e.file_name().as_bytes().starts_with(b"."))
        .count();
    Some(count as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn reads_kinds_and_types() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        std::fs::create_dir(p.join("dossier")).unwrap();
        std::fs::write(p.join("a.txt"), "bonjour").unwrap();
        std::fs::write(p.join("script"), "#!/bin/sh\necho\n").unwrap();
        std::fs::write(p.join(".caché"), "").unwrap();
        symlink("absent", p.join("cassé")).unwrap();
        symlink("dossier", p.join("lien")).unwrap();

        let mut all = Vec::new();
        read_dir(&gio::File::for_path(p), &gio::Cancellable::new(), |b| {
            all.extend(b);
            true
        })
        .unwrap();
        let get = |n: &str| all.iter().find(|e| e.name == n).unwrap();
        assert_eq!(all.len(), 6);
        assert_eq!(get("dossier").kind, Kind::Directory);
        assert_eq!(get("a.txt").size, 7);
        // Le nom exact dépend de la version de shared-mime-info.
        let script = &get("script").content_type;
        assert!(gio::content_type_equals(script, "application/x-shellscript"), "{script}");
        assert!(get(".caché").hidden);
        assert_eq!(get("cassé").kind, Kind::BrokenLink);
        assert!(get("lien").is_dir() && get("lien").is_symlink);
        assert_eq!(count_children(p, false), Some(5));
    }

    #[test]
    fn natural_order() {
        let mut names =
            ["zoo", "photo2", "Photo 10", "Été", "élan", "Abc", "10.txt", "02.txt", "1.txt"];
        names.sort_by_key(|n| sort_key(n));
        assert_eq!(
            names,
            ["1.txt", "02.txt", "10.txt", "Abc", "élan", "Été", "Photo 10", "photo2", "zoo"]
        );
    }

    #[test]
    fn details_are_read_on_demand() {
        let dir = tempfile::tempdir().unwrap();
        let file = gio::File::for_path(dir.path().join("a"));
        std::fs::write(file.path().unwrap(), "x").unwrap();
        let cancel = gio::Cancellable::new();
        assert!(read_one(&file, &cancel).unwrap().details.is_none());
        let details = read_details(&file, &cancel).unwrap().details.unwrap();
        assert_ne!(details.mode & 0o400, 0);
        assert!(details.accessed > 0);
    }
}
