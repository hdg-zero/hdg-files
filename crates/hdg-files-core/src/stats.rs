//! Taille d'une sélection, calculée en tâche de fond pour les propriétés.

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, Instant};

use gio::prelude::*;

use crate::error::{Result, check};
use crate::ops::native_path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub files: u64,
    pub dirs: u64,
    /// Taille apparente.
    pub bytes: u64,
    /// Place réellement occupée sur le disque, liens durs comptés une fois.
    pub disk_bytes: u64,
    pub unreadable: u64,
}

/// Parcourt `files` et appelle `update` plusieurs fois par seconde. Les racines sont comptées.
pub fn measure(
    files: &[gio::File],
    cancel: &gio::Cancellable,
    mut update: impl FnMut(Totals),
) -> Result<Totals> {
    let mut totals = Totals::default();
    let mut last = Instant::now();
    let mut links = HashSet::new();
    for file in files {
        let mut stack = Vec::new();
        if let Some(path) = native_path(file) {
            stack.push(path);
        } else {
            measure_remote(file, cancel, &mut totals)?;
        }
        while let Some(path) = stack.pop() {
            check(cancel)?;
            let Ok(meta) = path.symlink_metadata() else {
                totals.unreadable += 1;
                continue;
            };
            if meta.is_dir() {
                totals.dirs += 1;
                match std::fs::read_dir(&path) {
                    Ok(entries) => stack.extend(entries.flatten().map(|e| e.path())),
                    Err(_) => totals.unreadable += 1,
                }
            } else {
                totals.files += 1;
                totals.bytes += meta.len();
            }
            if meta.is_dir() || meta.nlink() == 1 || links.insert((meta.dev(), meta.ino())) {
                totals.disk_bytes += meta.blocks() * 512;
            }
            if last.elapsed() >= Duration::from_millis(150) {
                update(totals);
                last = Instant::now();
            }
        }
    }
    update(totals);
    Ok(totals)
}

fn measure_remote(file: &gio::File, cancel: &gio::Cancellable, totals: &mut Totals) -> Result<()> {
    let flags = gio::FileMeasureFlags::REPORT_ANY_ERROR;
    match file.measure_disk_usage(flags, Some(cancel), None) {
        Ok((bytes, dirs, files)) => {
            totals.bytes += bytes;
            totals.disk_bytes += bytes;
            totals.dirs += dirs;
            totals.files += files;
        }
        Err(_) => {
            check(cancel)?;
            totals.unreadable += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_links_count_once_on_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        std::fs::write(&a, vec![1; 100_000]).unwrap();
        let cancel = gio::Cancellable::new();
        let root = [gio::File::for_path(tmp.path())];
        let one = measure(&root, &cancel, |_| {}).unwrap();
        std::fs::hard_link(&a, tmp.path().join("b")).unwrap();
        let two = measure(&root, &cancel, |_| {}).unwrap();
        assert_eq!((two.files, two.dirs, two.bytes), (2, 1, 200_000));
        assert_eq!(one.disk_bytes, two.disk_bytes);
    }
}
