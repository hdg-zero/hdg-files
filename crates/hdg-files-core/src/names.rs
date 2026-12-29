//! Noms de fichiers : validation, extensions et noms libres.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};

/// Longueur maximale d'un nom sur les systèmes de fichiers Linux, en octets.
pub(crate) const NAME_MAX: usize = 255;

const DOUBLE_EXTENSIONS: [&str; 9] = [
    ".tar.gz",
    ".tar.xz",
    ".tar.zst",
    ".tar.bz2",
    ".tar.lz4",
    ".tar.lz",
    ".tar.lzma",
    ".tar.z",
    ".tar.br",
];

/// Renvoie la raison pour laquelle `name` est refusé, ou `None` s'il est utilisable.
pub fn problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("Le nom est vide.")
    } else if name == "." || name == ".." {
        Some("« . » et « .. » sont réservés.")
    } else if name.contains('/') {
        Some("Le nom ne peut pas contenir « / ».")
    } else if name.contains('\0') {
        Some("Le nom contient un caractère nul.")
    } else if name.len() > NAME_MAX {
        Some("Le nom est trop long.")
    } else {
        None
    }
}

/// Sépare le nom et l'extension, point compris : `a.tar.gz` donne `("a", ".tar.gz")`.
pub fn split_extension(name: &str) -> (&str, &str) {
    let lower = name.to_ascii_lowercase();
    for ext in DOUBLE_EXTENSIONS {
        if lower.ends_with(ext) && lower.len() > ext.len() {
            return name.split_at(name.len() - ext.len());
        }
    }
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() && !name[i + 1..].contains(' ') => name.split_at(i),
        _ => (name, ""),
    }
}

/// Assemble un nom en raccourcissant `stem` pour respecter la limite du système de fichiers.
fn assemble(stem: &str, suffix: &str, ext: &str) -> String {
    let room = NAME_MAX.saturating_sub(suffix.len() + ext.len());
    let mut end = stem.len().min(room);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}{ext}", &stem[..end])
}

/// Nom d'une copie dans le même dossier : `a.txt`, `a (copie).txt`, `a (copie 2).txt`…
pub fn copy_name(name: &str, is_dir: bool, taken: impl Fn(&str) -> bool) -> String {
    let (stem, ext) = if is_dir { (name, "") } else { split_extension(name) };
    let stem = strip_copy_suffix(stem);
    (1u32..)
        .map(|n| match n {
            1 => assemble(stem, " (copie)", ext),
            n => assemble(stem, &format!(" (copie {n})"), ext),
        })
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| name.to_owned())
}

/// Premier nom libre : `a.txt`, puis `a (2).txt`, `a (3).txt`…
pub fn free_name(name: &str, is_dir: bool, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_owned();
    }
    let (stem, ext) = if is_dir { (name, "") } else { split_extension(name) };
    (2u32..)
        .map(|n| assemble(stem, &format!(" ({n})"), ext))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| name.to_owned())
}

/// Comme [`free_name`], pour un fichier dont le nom n'est pas forcément en UTF-8.
pub fn free_os_name(name: &OsStr, taken: impl Fn(&OsStr) -> bool) -> OsString {
    if let Some(name) = name.to_str() {
        return free_name(name, false, |n| taken(OsStr::new(n))).into();
    }
    let bytes = name.as_bytes();
    if !taken(name) {
        return name.to_owned();
    }
    let dot = bytes.iter().rposition(|b| *b == b'.').filter(|i| *i > 0).unwrap_or(bytes.len());
    let (stem, ext) = bytes.split_at(dot);
    (2u32..)
        .map(|n| {
            let suffix = format!(" ({n})");
            let room = NAME_MAX.saturating_sub(suffix.len() + ext.len());
            let stem = &stem[..stem.len().min(room)];
            OsString::from_vec([stem, suffix.as_bytes(), ext].concat())
        })
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| name.to_owned())
}

fn strip_copy_suffix(stem: &str) -> &str {
    let Some(start) = stem.rfind(" (copie") else {
        return stem;
    };
    let rest = &stem[start + " (copie".len()..];
    let numbered = rest
        .strip_prefix(' ')
        .and_then(|r| r.strip_suffix(')'))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if start > 0 && (rest == ")" || numbered) { &stem[..start] } else { stem }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unusable_names() {
        for bad in ["", ".", "..", "a/b", "a\0b"] {
            assert!(problem(bad).is_some(), "{bad:?}");
        }
        assert!(problem(&"é".repeat(128)).is_some());
        assert!(problem(".caché").is_none());
    }

    #[test]
    fn splits_extensions() {
        assert_eq!(split_extension("a.txt"), ("a", ".txt"));
        assert_eq!(split_extension("a.tar.zst"), ("a", ".tar.zst"));
        assert_eq!(split_extension(".bashrc"), (".bashrc", ""));
        assert_eq!(split_extension("fin."), ("fin.", ""));
        assert_eq!(split_extension("M. Dupont"), ("M. Dupont", ""));
    }

    #[test]
    fn copy_names_do_not_pile_up() {
        let taken = ["a.txt", "a (copie).txt"];
        assert_eq!(copy_name("a (copie).txt", false, |n| taken.contains(&n)), "a (copie 2).txt");
        assert_eq!(copy_name("v1.2", true, |_| false), "v1.2 (copie)");
    }

    #[test]
    fn free_name_counts_and_fits() {
        let taken = ["a.txt", "a (2).txt"];
        assert_eq!(free_name("a.txt", false, |n| taken.contains(&n)), "a (3).txt");
        let long = format!("{}.txt", "é".repeat(125));
        let free = free_name(&long, false, |n| n == long);
        assert!(free.len() <= NAME_MAX && free.ends_with(" (2).txt"));
    }
}
