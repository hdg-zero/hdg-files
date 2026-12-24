//! Mesures du moteur sur des données temporaires : `cargo bench -p hdg-files-core`.
//!
//! Volontairement sans bibliothèque de mesure : on cherche un ordre de grandeur et une régression
//! visible, pas une statistique fine.

use std::fs::{self, File};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hdg_files_core::ops::{self, Answer, Conflict, Mode, Observer, Progress, Resolution};
use hdg_files_core::search::{self, Query};
use hdg_files_core::{Entry, listing};

const FILES: usize = 100_000;
const RUNS: usize = 5;

struct Silent;

impl Observer for Silent {
    fn progress(&self, _: &Progress) {}
    fn conflict(&self, _: &Conflict) -> Answer {
        Answer { resolution: Resolution::Skip, apply_to_all: true }
    }
}

/// Affiche la médiane : le premier passage remplit les caches du noyau.
fn measure(name: &str, mut run: impl FnMut() -> usize) {
    let mut times: Vec<Duration> = Vec::with_capacity(RUNS);
    let mut count = 0;
    for _ in 0..RUNS {
        let start = Instant::now();
        count = black_box(run());
        times.push(start.elapsed());
    }
    times.sort_unstable();
    println!("{name:<44} {:>9.1} ms  ({count})", times[RUNS / 2].as_secs_f64() * 1000.0);
}

fn main() {
    let dir = tempfile::tempdir().unwrap();
    let many = dir.path().join("beaucoup");
    fs::create_dir(&many).unwrap();
    for i in 0..FILES {
        File::create(many.join(format!("Document {i}.txt"))).unwrap();
    }
    let folder = gio::File::for_path(&many);
    let cancel = gio::Cancellable::new();

    measure("Premier lot affichable", || {
        let mut first = 0;
        // S'arrête au premier lot : c'est le délai avant de voir quelque chose.
        let _ = listing::read_dir(&folder, &cancel, |batch| {
            first = batch.len();
            false
        });
        first
    });
    let mut entries: Vec<Entry> = Vec::new();
    measure("Lecture de 100 000 fichiers", || {
        entries.clear();
        listing::read_dir(&folder, &cancel, |batch| {
            entries.extend(batch);
            true
        })
        .unwrap();
        entries.len()
    });
    measure("Clés de tri naturel de 100 000 noms", || {
        let mut keys: Vec<_> = entries.iter().map(|e| listing::sort_key(&e.name)).collect();
        keys.sort_unstable();
        keys.len()
    });
    measure("Recherche par nom dans 100 000 fichiers", || {
        let found = AtomicUsize::new(0);
        let query = Query { text: "99".into(), ..Query::default() };
        search::run(&folder, &query, &cancel, &|batch| {
            found.fetch_add(batch.len(), Ordering::Relaxed);
        })
        .unwrap();
        found.into_inner()
    });

    let big = dir.path().join("gros.bin");
    fs::write(&big, vec![7_u8; 512 << 20]).unwrap();
    let mut run = 0;
    measure("Copie d'un fichier de 512 Mio", || {
        run += 1;
        let dest = dir.path().join(format!("copie-{run}"));
        fs::create_dir(&dest).unwrap();
        let sources = [gio::File::for_path(&big)];
        let outcome =
            ops::transfer(&sources, &gio::File::for_path(&dest), Mode::Copy, &Silent, &cancel);
        assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
        fs::remove_dir_all(dest).unwrap();
        1
    });
}
