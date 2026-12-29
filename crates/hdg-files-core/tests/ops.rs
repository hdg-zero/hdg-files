//! Scénarios complets sur de vrais dossiers : opération, annulation, rétablissement.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Once;

use gio::prelude::*;
use hdg_files_core::ops::{self, Answer, Conflict, Mode, Observer, Progress, Resolution, Step};
use hdg_files_core::{archive, trash};

/// Répond toujours la même chose et garde la trace des questions.
struct Fixed {
    answer: Answer,
    asked: RefCell<Vec<Conflict>>,
    last: RefCell<Progress>,
}

impl Fixed {
    fn new(resolution: Resolution, apply_to_all: bool) -> Self {
        Self {
            answer: Answer { resolution, apply_to_all },
            asked: RefCell::default(),
            last: RefCell::default(),
        }
    }
}

impl Observer for Fixed {
    fn progress(&self, progress: &Progress) {
        *self.last.borrow_mut() = progress.clone();
    }

    fn conflict(&self, conflict: &Conflict) -> Answer {
        self.asked.borrow_mut().push(conflict.clone());
        self.answer.clone()
    }
}

fn skip() -> Fixed {
    Fixed::new(Resolution::Skip, false)
}

/// Dossier de test. La corbeille personnelle est redirigée, sur le même volume.
fn sandbox() -> tempfile::TempDir {
    static HOME: Once = Once::new();
    HOME.call_once(|| {
        let home = std::env::temp_dir().join(format!("hdg-files-test-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        // SAFETY: appelé une seule fois, avant toute lecture par GLib, et chaque test commence ici.
        unsafe { std::env::set_var("XDG_DATA_HOME", &home) };
        glib::user_data_dir();
    });
    tempfile::tempdir().unwrap()
}

/// Second volume pour les déplacements entre systèmes de fichiers, s'il existe.
fn other_volume(than: &Path) -> Option<tempfile::TempDir> {
    let dir = tempfile::tempdir_in("/dev/shm").ok()?;
    (dir.path().metadata().ok()?.dev() != than.metadata().ok()?.dev()).then_some(dir)
}

fn file(path: impl AsRef<Path>) -> gio::File {
    gio::File::for_path(path)
}

fn write(path: PathBuf, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// Contenu complet d'une arborescence, pour comparer deux états.
fn snapshot(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let key = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                out.insert(key, "<dossier>".into());
                walk(root, &path, out);
            } else if kind.is_symlink() {
                out.insert(key, format!("-> {}", fs::read_link(&path).unwrap().display()));
            } else {
                out.insert(key, String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn revert(steps: &[Step]) -> Vec<Step> {
    let outcome = ops::revert(steps, &skip(), &gio::Cancellable::new());
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    outcome.journal
}

/// Vérifie qu'un journal s'annule, se rétablit, puis s'annule encore.
fn assert_reversible(root: &Path, before: &BTreeMap<String, String>, journal: &[Step]) {
    let after = snapshot(root);
    let redo = revert(journal);
    assert_eq!(&snapshot(root), before, "annuler");
    let undo = revert(&redo);
    assert_eq!(snapshot(root), after, "rétablir");
    revert(&undo);
    assert_eq!(&snapshot(root), before, "annuler de nouveau");
}

fn no_temporary_left(root: &Path) {
    assert!(snapshot(root).keys().all(|k| !k.contains(".part")), "{:?}", snapshot(root).keys());
}

#[test]
fn copy_tree_keeps_links_times_and_modes() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("src/a/b.txt"), "contenu");
    symlink("b.txt", p.join("src/a/lien")).unwrap();
    symlink("absent", p.join("src/cassé")).unwrap();
    fs::set_permissions(p.join("src/a/b.txt"), PermissionsExt::from_mode(0o640)).unwrap();
    fs::set_permissions(p.join("src/a"), PermissionsExt::from_mode(0o555)).unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    fs::File::open(p.join("src/a/b.txt")).unwrap().set_modified(old).unwrap();
    fs::create_dir(p.join("dst")).unwrap();
    let before = snapshot(p);

    let observer = skip();
    let out = ops::transfer(
        &[file(p.join("src"))],
        &file(p.join("dst")),
        Mode::Copy,
        &observer,
        &gio::Cancellable::new(),
    );
    assert!(out.failures.is_empty(), "{:?}", out.failures);
    assert_eq!(snapshot(&p.join("src")), snapshot(&p.join("dst/src")));
    let copy = p.join("dst/src/a/b.txt").metadata().unwrap();
    assert_eq!((copy.mode() & 0o777, copy.modified().unwrap()), (0o640, old));
    assert_eq!(p.join("dst/src/a").metadata().unwrap().mode() & 0o777, 0o555);
    assert_eq!(out.journal.len(), 1, "une seule étape pour toute l'arborescence");
    let progress = observer.last.borrow();
    assert_eq!((progress.done_items, progress.done_bytes), (progress.total_items, 7));
    assert_reversible(p, &before, &out.journal);
}

#[test]
fn copy_in_place_makes_a_named_copy() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("a.tar.gz"), "x");
    for expected in ["a (copie).tar.gz", "a (copie 2).tar.gz"] {
        let out = ops::transfer(
            &[file(p.join("a.tar.gz"))],
            &file(p),
            Mode::Copy,
            &skip(),
            &gio::Cancellable::new(),
        );
        assert_eq!(out.results()[0].path().unwrap(), p.join(expected));
    }
}

#[test]
fn replacing_a_file_is_undoable() {
    for mode in [Mode::Copy, Mode::Move] {
        let tmp = sandbox();
        let p = tmp.path();
        write(p.join("a.txt"), "nouveau");
        write(p.join("d/a.txt"), "ancien");
        let before = snapshot(p);
        let observer = Fixed::new(Resolution::Replace, false);
        let out = ops::transfer(
            &[file(p.join("a.txt"))],
            &file(p.join("d")),
            mode,
            &observer,
            &gio::Cancellable::new(),
        );
        assert!(out.failures.is_empty());
        assert_eq!(fs::read_to_string(p.join("d/a.txt")).unwrap(), "nouveau");
        assert_eq!(p.join("a.txt").exists(), mode == Mode::Copy);
        no_temporary_left(p);
        assert_reversible(p, &before, &out.journal);
    }
}

#[test]
fn conflicts_skip_keep_both_and_rename() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("a.txt"), "1");
    write(p.join("d/a.txt"), "2");
    let copy = |resolution| {
        let observer = Fixed::new(resolution, false);
        ops::transfer(
            &[file(p.join("a.txt"))],
            &file(p.join("d")),
            Mode::Copy,
            &observer,
            &gio::Cancellable::new(),
        )
    };
    assert!(copy(Resolution::Skip).journal.is_empty());
    copy(Resolution::KeepBoth);
    copy(Resolution::Rename("b.txt".into()));
    assert!(copy(Resolution::Cancel).cancelled);
    let names: Vec<_> = snapshot(&p.join("d")).into_keys().collect();
    assert_eq!(names, ["a (2).txt", "a.txt", "b.txt"]);
    assert_eq!(fs::read_to_string(p.join("d/a.txt")).unwrap(), "2");
}

#[test]
fn moving_merges_folders_and_can_be_undone() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("photos/1.jpg"), "un");
    write(p.join("photos/été/2.jpg"), "deux");
    write(p.join("d/photos/0.jpg"), "zéro");
    write(p.join("d/photos/été/3.jpg"), "trois");
    let before = snapshot(p);
    let observer = Fixed::new(Resolution::Replace, true);
    let out = ops::transfer(
        &[file(p.join("photos"))],
        &file(p.join("d")),
        Mode::Move,
        &observer,
        &gio::Cancellable::new(),
    );
    assert!(out.failures.is_empty());
    assert_eq!(observer.asked.borrow().len(), 1, "« tout appliquer » ne redemande pas");
    assert!(!p.join("photos").exists());
    assert_eq!(snapshot(&p.join("d/photos")).len(), 5);
    assert_reversible(p, &before, &out.journal);
}

#[test]
fn skipped_item_keeps_the_source_folder() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("s/x/a"), "1");
    write(p.join("s/x/b"), "1");
    write(p.join("d/x/a"), "2");
    struct MergeThenSkip;
    impl Observer for MergeThenSkip {
        fn progress(&self, _: &Progress) {}
        fn conflict(&self, c: &Conflict) -> Answer {
            let resolution = if c.source_is_dir { Resolution::Replace } else { Resolution::Skip };
            Answer { resolution, apply_to_all: false }
        }
    }
    ops::transfer(
        &[file(p.join("s/x"))],
        &file(p.join("d")),
        Mode::Move,
        &MergeThenSkip,
        &gio::Cancellable::new(),
    );
    assert_eq!(fs::read_to_string(p.join("s/x/a")).unwrap(), "1");
    assert_eq!(fs::read_to_string(p.join("d/x/a")).unwrap(), "2");
    assert!(p.join("d/x/b").exists() && !p.join("s/x/b").exists());
}

#[test]
fn refuses_to_swallow_itself() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("a/b/a/f"), "x");
    let before = snapshot(p);
    for mode in [Mode::Copy, Mode::Move] {
        let into_child = ops::transfer(
            &[file(p.join("a"))],
            &file(p.join("a/b")),
            mode,
            &skip(),
            &gio::Cancellable::new(),
        );
        assert_eq!(into_child.failures.len(), 1);
        // a/b/a déposé à la racine rencontre « a », qui le contient.
        let observer = Fixed::new(Resolution::Replace, true);
        let over_parent = ops::transfer(
            &[file(p.join("a/b/a"))],
            &file(p),
            mode,
            &observer,
            &gio::Cancellable::new(),
        );
        assert_eq!(over_parent.failures.len(), 1);
    }
    assert_eq!(snapshot(p), before);
}

#[test]
fn move_between_volumes_is_complete_or_nothing() {
    let tmp = sandbox();
    let p = tmp.path();
    let Some(other) = other_volume(p) else { return };
    write(p.join("x/a"), "contenu");
    write(p.join("x/b/c"), "autre");
    write(p.join("seul"), "nouveau");
    write(other.path().join("seul"), "ancien");
    let before = (snapshot(p), snapshot(other.path()));
    let observer = Fixed::new(Resolution::Replace, false);
    let out = ops::transfer(
        &[file(p.join("x")), file(p.join("seul"))],
        &file(other.path()),
        Mode::Move,
        &observer,
        &gio::Cancellable::new(),
    );
    assert!(out.failures.is_empty(), "{:?}", out.failures);
    assert!(snapshot(p).is_empty());
    assert_eq!(fs::read_to_string(other.path().join("x/b/c")).unwrap(), "autre");
    assert_eq!(fs::read_to_string(other.path().join("seul")).unwrap(), "nouveau");
    revert(&out.journal);
    assert_eq!(snapshot(p), before.0);
    let mut restored = snapshot(other.path());
    // Selon les droits, la corbeille du volume peut avoir été créée à sa racine.
    restored.retain(|k, _| !k.starts_with(".Trash"));
    assert_eq!(restored, before.1);
}

#[test]
fn move_between_volumes_keeps_attributes_and_owner() {
    let tmp = sandbox();
    let p = tmp.path();
    let Some(other) = other_volume(p) else { return };
    write(p.join("x/a"), "contenu");
    let source = p.join("x/a");
    // Changer de groupe demande d'en avoir un second, ou d'être root.
    let owned = std::os::unix::fs::chown(&source, None, Some(1234)).is_ok();
    let tagged =
        rustix::fs::setxattr(&source, "user.note", b"garder", rustix::fs::XattrFlags::empty())
            .is_ok();
    let out = ops::transfer(
        &[file(p.join("x"))],
        &file(other.path()),
        Mode::Move,
        &skip(),
        &gio::Cancellable::new(),
    );
    assert!(out.failures.is_empty(), "{:?}", out.failures);
    let moved = other.path().join("x/a");
    if owned {
        assert_eq!(moved.metadata().unwrap().gid(), 1234);
    }
    let mut value = [0u8; 16];
    // Le volume d'arrivée peut ne pas connaître les attributs étendus.
    if tagged
        && rustix::fs::setxattr(&moved, "user.t", b"", rustix::fs::XattrFlags::empty()).is_ok()
    {
        let n = rustix::fs::getxattr(&moved, "user.note", &mut value[..]).unwrap();
        assert_eq!(&value[..n], b"garder");
    }
}

#[test]
fn unreadable_content_keeps_the_original_when_moving() {
    let tmp = sandbox();
    let p = tmp.path();
    let Some(other) = other_volume(p) else { return };
    write(p.join("x/bon"), "1");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        p.join("x/tube"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    let out = ops::transfer(
        &[file(p.join("x"))],
        &file(other.path()),
        Mode::Move,
        &skip(),
        &gio::Cancellable::new(),
    );
    assert_eq!(out.failures.len(), 1);
    assert!(p.join("x/bon").exists(), "la source reste entière");
    assert!(other.path().join("x/bon").exists());
}

#[test]
fn cancelled_copy_leaves_no_partial_file() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("gros"), &"x".repeat(1_000_000));
    fs::create_dir(p.join("d")).unwrap();
    struct CancelOnProgress(gio::Cancellable);
    impl Observer for CancelOnProgress {
        fn progress(&self, p: &Progress) {
            if p.done_bytes > 0 {
                self.0.cancel();
            }
        }
        fn conflict(&self, _: &Conflict) -> Answer {
            unreachable!()
        }
    }
    let cancel = gio::Cancellable::new();
    cancel.cancel();
    let out = ops::transfer(
        &[file(p.join("gros"))],
        &file(p.join("d")),
        Mode::Copy,
        &CancelOnProgress(cancel.clone()),
        &cancel,
    );
    assert!(out.cancelled && out.journal.is_empty());
    assert!(snapshot(&p.join("d")).is_empty());
}

#[test]
fn trash_and_undo_after_name_reuse() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("a"), "1");
    let out = ops::trash(&[file(p.join("a"))], &skip(), &gio::Cancellable::new());
    write(p.join("a"), "2");
    revert(&out.journal);
    assert_eq!(fs::read_to_string(p.join("a")).unwrap(), "2");
    assert_eq!(fs::read_to_string(p.join("a (2)")).unwrap(), "1");
}

#[test]
fn undoing_a_creation_keeps_later_edits_in_trash() {
    let tmp = sandbox();
    let p = tmp.path();
    let step = ops::create_file(&file(p), "note.md", None).unwrap();
    fs::write(p.join("note.md"), "travail").unwrap();
    let redo = revert(&[step]);
    let [Step::Trash(item)] = &redo[..] else { panic!("{redo:?}") };
    assert_eq!(fs::read_to_string(&item.stored).unwrap(), "travail");
    assert!(ops::create_dir(&file(p), "a/b").is_err());
}

#[test]
fn rename_can_swap_names() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("a"), "1");
    write(p.join("b"), "2");
    let before = snapshot(p);
    let out = ops::rename(
        &[(file(p.join("a")), "b".into()), (file(p.join("b")), "a".into())],
        &skip(),
        &gio::Cancellable::new(),
    );
    assert!(out.failures.is_empty(), "{:?}", out.failures);
    assert_eq!(fs::read_to_string(p.join("a")).unwrap(), "2");
    no_temporary_left(p);
    // Seuls les noms définitifs seront sélectionnés, pas les noms temporaires.
    let results: Vec<_> = out.results().iter().filter_map(|f| f.basename()).collect();
    assert_eq!(results, [PathBuf::from("b"), PathBuf::from("a")]);
    // L'annulation d'un échange rencontre elle aussi des noms occupés.
    let undo = ops::revert(&out.journal, &skip(), &gio::Cancellable::new());
    assert!(undo.failures.is_empty(), "{:?}", undo.failures);
    assert_eq!(snapshot(p), before);
}

#[test]
fn rename_never_overwrites() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("a"), "1");
    write(p.join("b"), "2");
    let out = ops::rename(&[(file(p.join("a")), "b".into())], &skip(), &gio::Cancellable::new());
    assert_eq!(out.failures.len(), 1);
    assert_eq!(snapshot(p).len(), 2);
}

#[test]
fn recursive_chmod_is_reversible() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("d/script"), "");
    write(p.join("d/texte"), "");
    fs::set_permissions(p.join("d/script"), PermissionsExt::from_mode(0o700)).unwrap();
    fs::set_permissions(p.join("d/texte"), PermissionsExt::from_mode(0o600)).unwrap();
    let mode = |n: &str| p.join(n).metadata().unwrap().mode() & 0o777;
    let old_dir = mode("d");
    let out =
        ops::chmod(&[file(p.join("d"))], 0o777, 0o755, true, &skip(), &gio::Cancellable::new());
    assert_eq!((mode("d"), mode("d/script"), mode("d/texte")), (0o755, 0o755, 0o644));
    revert(&out.journal);
    assert_eq!((mode("d"), mode("d/script"), mode("d/texte")), (old_dir, 0o700, 0o600));
}

#[test]
fn delete_and_purge() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("d/e/f"), "x");
    write(p.join("g"), "x");
    let out = ops::delete(&[file(p.join("d"))], &skip(), &gio::Cancellable::new());
    assert!(out.journal.is_empty() && !p.join("d").exists());
    let out = ops::trash(&[file(p.join("g"))], &skip(), &gio::Cancellable::new());
    let [Step::Trash(item)] = &out.journal[..] else { panic!() };
    assert!(trash::list().contains(item));
    ops::purge(std::slice::from_ref(item), &skip(), &gio::Cancellable::new());
    assert!(!item.stored.exists());
}

#[test]
fn archives_round_trip_in_every_format() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("src/@liste"), "arobase");
    write(p.join("src/-x"), "tiret");
    write(p.join("src/dossier/é.txt"), "accent");
    let sources: Vec<_> =
        ["@liste", "-x", "dossier"].iter().map(|n| file(p.join("src").join(n))).collect();
    for format in archive::FORMATS {
        let dest = p.join(&format.extension[1..]);
        fs::create_dir(&dest).unwrap();
        let name = format!("lot{}", format.extension);
        let out =
            archive::compress(&sources, &file(&dest), &name, &skip(), &gio::Cancellable::new());
        assert!(out.failures.is_empty(), "{:?}", out.failures);
        let out = archive::extract(
            &[file(dest.join(&name))],
            &file(&dest),
            &skip(),
            &gio::Cancellable::new(),
        );
        assert!(out.failures.is_empty(), "{:?}", out.failures);
        assert_eq!(snapshot(&dest.join("lot")), snapshot(&p.join("src")), "{name}");
        no_temporary_left(&dest);
    }
}

/// `journal.gz` n'est pas une archive : le fichier d'origine en sort sous son nom.
#[test]
fn single_streams_give_back_their_file() {
    // « bonjour », compressé par gzip.
    const GZ: &[u8] = &[
        31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 75, 202, 207, 203, 202, 47, 45, 226, 2, 0, 225, 250,
        205, 167, 8, 0, 0, 0,
    ];
    let tmp = sandbox();
    let p = tmp.path();
    for name in ["journal.txt.gz", "JOURNAL.GZ"] {
        fs::write(p.join(name), GZ).unwrap();
        let cancel = gio::Cancellable::new();
        let out = archive::extract(&[file(p.join(name))], &file(p), &skip(), &cancel);
        assert!(out.failures.is_empty(), "{:?}", out.failures);
        assert_eq!(fs::read_to_string(p.join(&name[..name.len() - 3])).unwrap(), "bonjour\n");
        assert!(p.join(name).exists(), "l'archive reste");
    }
    // Un fichier coupé ne laisse rien.
    fs::write(p.join("coupé.gz"), &GZ[..14]).unwrap();
    let cancel = gio::Cancellable::new();
    let out = archive::extract(&[file(p.join("coupé.gz"))], &file(p), &skip(), &cancel);
    assert_eq!(out.failures.len(), 1);
    assert!(!p.join("coupé").exists());
    no_temporary_left(p);
}

#[test]
fn extraction_failures_leave_nothing() {
    let tmp = sandbox();
    let p = tmp.path();
    write(p.join("faux.zip"), "pas une archive");
    let out =
        archive::extract(&[file(p.join("faux.zip"))], &file(p), &skip(), &gio::Cancellable::new());
    assert_eq!(out.failures.len(), 1);
    assert_eq!(snapshot(p).len(), 1);
}
