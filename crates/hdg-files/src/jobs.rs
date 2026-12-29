//! Opérations en arrière-plan : un thread par opération, le dialogue avec l'utilisateur ici.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gio::prelude::*;
use hdg_files_core::ops::{
    self, Answer, Conflict, Mode, Observer, Outcome, Progress, Resolution, Step,
};
use hdg_files_core::trash::TrashedItem;
use hdg_files_core::{Error, archive, format};
use serde_json::json;

use crate::app::{self, Event, Undoable};
use crate::dialogs;
use crate::window::Window;

pub struct Job {
    pub id: u64,
    title: String,
    pub cancel: gio::Cancellable,
    progress: RefCell<Progress>,
    /// Débit lissé, en octets par seconde.
    speed: Cell<f64>,
    sample: Cell<(Instant, u64)>,
    /// Garde l'application en vie si la fenêtre se ferme avant la fin.
    _hold: Option<gio::ApplicationHoldGuard>,
}

impl Job {
    fn update(&self, progress: Progress) {
        let (time, bytes) = self.sample.get();
        let elapsed = time.elapsed().as_secs_f64();
        if elapsed >= 0.5 {
            let now = progress.done_bytes.saturating_sub(bytes) as f64 / elapsed;
            let old = self.speed.get();
            self.speed.set(if old == 0.0 { now } else { old * 0.7 + now * 0.3 });
            self.sample.set((Instant::now(), progress.done_bytes));
        }
        self.progress.replace(progress);
    }

    /// « 1,2 Gio sur 4,0 Gio, 350 Mio/s, 9 s restantes ».
    fn detail(&self) -> String {
        let p = self.progress.borrow();
        if p.total_bytes == 0 {
            return if p.total_items > 1 {
                format!("{} sur {}", format::grouped(p.done_items), format::grouped(p.total_items))
            } else {
                p.current.clone()
            };
        }
        let mut text =
            format!("{} sur {}", format::size(p.done_bytes), format::size(p.total_bytes));
        let speed = self.speed.get();
        if speed > 1.0 {
            let left = p.total_bytes.saturating_sub(p.done_bytes) as f64 / speed;
            text.push_str(&format!(
                ", {}/s, reste {}",
                format::size(speed as u64),
                format::duration(left as u64)
            ));
        }
        text
    }
}

/// Une ligne par opération en cours.
pub fn publish() {
    let state = app::state();
    let jobs = state.jobs.borrow();
    let list: Vec<_> = jobs
        .iter()
        .map(|job| {
            json!({
                "id": job.id,
                "title": job.title,
                "detail": job.detail(),
                "fraction": job.progress.borrow().fraction(),
            })
        })
        .collect();
    app::send(&json!({ "type": "jobs", "list": list }));
}

enum Message {
    Progress(Progress),
    Conflict(Box<Conflict>, mpsc::Sender<Answer>),
    Done(Outcome),
}

/// Observateur côté thread de travail.
struct Bridge(async_channel::Sender<Message>);

impl Observer for Bridge {
    fn progress(&self, progress: &Progress) {
        let _ = self.0.send_blocking(Message::Progress(progress.clone()));
    }

    fn conflict(&self, conflict: &Conflict) -> Answer {
        let (sender, receiver) = mpsc::channel();
        let _ = self.0.send_blocking(Message::Conflict(Box::new(conflict.clone()), sender));
        // Sans interface pour répondre, ne rien toucher.
        receiver.recv().unwrap_or(Answer { resolution: Resolution::Cancel, apply_to_all: true })
    }
}

/// Où ranger le journal d'une opération terminée.
#[derive(Clone, Copy, PartialEq, Eq)]
enum History {
    New,
    Undone,
    Redone,
}

pub struct Spec {
    /// Affiché pendant l'opération : « Copie de 3 éléments ».
    pub title: String,
    /// Complète « Annuler : … ».
    pub label: String,
    /// Message de fin, ou rien.
    pub done: Option<String>,
    /// Sélectionner les éléments créés ou déplacés.
    pub select: bool,
}

fn spawn(
    window: &Rc<Window>,
    spec: Spec,
    history: History,
    work: impl FnOnce(&dyn Observer, &gio::Cancellable) -> Outcome + Send + 'static,
) {
    let state = app::state();
    let job = Rc::new(Job {
        id: app::new_id(),
        title: spec.title.clone(),
        cancel: gio::Cancellable::new(),
        progress: RefCell::default(),
        speed: Cell::new(0.0),
        sample: Cell::new((Instant::now(), 0)),
        _hold: state.app.as_ref().map(|app| app.hold()),
    });
    let (sender, receiver) = async_channel::unbounded();
    let cancel = job.cancel.clone();
    std::thread::spawn(move || {
        let bridge = Bridge(sender.clone());
        // Une panique ne doit pas laisser une opération fantôme à l'écran.
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&bridge, &cancel)));
        let outcome = result.unwrap_or_else(|_| {
            let mut outcome = Outcome::default();
            outcome.failures.push(ops::Failure {
                name: String::new(),
                error: Error::msg("Erreur interne pendant l'opération"),
            });
            outcome
        });
        let _ = sender.send_blocking(Message::Done(outcome));
    });

    // Une opération brève se termine sans que l'indicateur ne clignote.
    let visible = Rc::new(Cell::new(true));
    glib::timeout_add_local_once(Duration::from_millis(350), {
        let (job, visible) = (Rc::clone(&job), Rc::clone(&visible));
        move || {
            if visible.get() {
                app::state().jobs.borrow_mut().push(job);
                app::emit(&Event::Jobs);
            }
        }
    });

    let window = Rc::downgrade(window);
    glib::spawn_future_local(async move {
        while let Ok(message) = receiver.recv().await {
            match message {
                Message::Progress(progress) => {
                    job.update(progress);
                    // Pas encore affichée : rien à redessiner.
                    if app::state().jobs.borrow().iter().any(|j| j.id == job.id) {
                        publish();
                    }
                }
                Message::Conflict(conflict, reply) => {
                    let parent = window.upgrade().or_else(|| app::state().active_window());
                    let answer = match parent {
                        Some(parent) => dialogs::conflict(&parent, &conflict).await,
                        None => Answer { resolution: Resolution::Cancel, apply_to_all: true },
                    };
                    let _ = reply.send(answer);
                }
                Message::Done(outcome) => {
                    visible.set(false);
                    app::state().jobs.borrow_mut().retain(|j| j.id != job.id);
                    app::emit(&Event::Jobs);
                    let window = window.upgrade().or_else(|| app::state().active_window());
                    finish(window.as_ref(), spec, history, outcome);
                    break;
                }
            }
        }
    });
}

fn finish(window: Option<&Rc<Window>>, spec: Spec, history: History, outcome: Outcome) {
    let state = app::state();
    state.follow_moves(&outcome.journal);
    let select = if spec.select { outcome.results() } else { Vec::new() };
    let changed = touched(&outcome.journal);
    let undoable = !outcome.journal.is_empty();
    let entry = Undoable { label: spec.label, steps: outcome.journal };
    match history {
        History::New => {
            if undoable {
                state.redo.borrow_mut().clear();
            }
            state.push_undo(entry);
        }
        History::Undone if undoable => state.redo.borrow_mut().push(entry),
        History::Redone => state.push_undo(entry),
        History::Undone => {}
    }
    app::emit(&Event::Undo);
    app::emit(&Event::Files { changed, select });
    // Le contenu de la corbeille a pu changer, y compris sur un volume non surveillé.
    app::emit(&Event::Places);

    let Some(window) = window else { return };
    let (no_trash, failures): (Vec<_>, Vec<_>) = outcome
        .failures
        .into_iter()
        .partition(|f| matches!(f.error, Error::TrashUnavailable(_)) && history == History::New);
    if !no_trash.is_empty() {
        let files: Vec<gio::File> = no_trash
            .iter()
            .filter_map(|f| match &f.error {
                Error::TrashUnavailable(path) => Some(file_from_text(path)),
                _ => None,
            })
            .collect();
        dialogs::confirm_delete(window, files, true);
    }
    if failures.is_empty() {
        if let Some(done) = spec.done.filter(|_| undoable && !outcome.cancelled) {
            window.toast_undo(&done, history == History::New);
        }
    } else {
        dialogs::failures(window, &spec.title, &failures);
    }
}

/// Une adresse distante est transportée telle quelle dans [`Error::TrashUnavailable`].
fn file_from_text(path: &PathBuf) -> gio::File {
    let text = path.to_string_lossy();
    if path.is_absolute() { gio::File::for_path(path) } else { gio::File::for_uri(&text) }
}

fn touched(steps: &[Step]) -> Vec<gio::File> {
    let mut files = Vec::new();
    for step in steps {
        match step {
            Step::Create(file) | Step::RemoveDir(file) | Step::MakeDir(file) => {
                files.push(file.clone());
            }
            Step::Trash(item) => files.push(gio::File::for_path(&item.original)),
            Step::Move { from, to } => files.extend([from.clone(), to.clone()]),
            Step::Chmod { file, .. } => files.push(file.clone()),
        }
    }
    files
}

/// « « note.txt » » ou « 12 éléments ».
pub fn describe(files: &[gio::File]) -> String {
    match files {
        [one] => format!("« {} »", ops::display_name(one)),
        _ => format::count(files.len() as u64, "élément", "éléments"),
    }
}

pub fn transfer(window: &Rc<Window>, sources: Vec<gio::File>, dest: gio::File, mode: Mode) {
    if sources.is_empty() {
        return;
    }
    let what = describe(&sources);
    let (title, label) = match mode {
        Mode::Copy => (format!("Copie de {what}"), format!("copie de {what}")),
        Mode::Move => (format!("Déplacement de {what}"), format!("déplacement de {what}")),
        Mode::Link => (format!("Création du lien vers {what}"), format!("lien vers {what}")),
    };
    let spec = Spec { title, label, done: None, select: true };
    spawn(window, spec, History::New, move |observer, cancel| {
        ops::transfer(&sources, &dest, mode, observer, cancel)
    });
}

pub fn trash(window: &Rc<Window>, files: Vec<gio::File>) {
    if files.is_empty() {
        return;
    }
    let what = describe(&files);
    let done = format!("{what} mis à la corbeille");
    let spec = Spec {
        title: format!("Mise à la corbeille de {what}"),
        label: format!("mise à la corbeille de {what}"),
        done: Some(done),
        select: false,
    };
    spawn(window, spec, History::New, move |observer, cancel| ops::trash(&files, observer, cancel));
}

/// Suppression définitive, déjà confirmée.
pub fn delete(window: &Rc<Window>, files: Vec<gio::File>) {
    let spec = Spec {
        title: format!("Suppression de {}", describe(&files)),
        label: String::new(),
        done: None,
        select: false,
    };
    let changed = files.clone();
    spawn(window, spec, History::New, move |observer, cancel| {
        ops::delete(&files, observer, cancel)
    });
    refresh_later(changed);
}

/// Une suppression ne laisse pas de journal : la surveillance des dossiers locaux suffit, mais
/// les emplacements distants n'en ont pas toujours.
fn refresh_later(files: Vec<gio::File>) {
    if files.iter().any(|f| !f.is_native()) {
        glib::timeout_add_local_once(Duration::from_millis(800), move || {
            app::emit(&Event::Files { changed: files, select: Vec::new() });
        });
    }
}

pub fn purge(window: &Rc<Window>, items: Vec<TrashedItem>) {
    let spec = Spec {
        title: "Vidage de la corbeille".into(),
        label: String::new(),
        done: None,
        select: false,
    };
    spawn(window, spec, History::New, move |observer, cancel| ops::purge(&items, observer, cancel));
}

pub fn restore(window: &Rc<Window>, items: Vec<TrashedItem>) {
    let what = format::count(items.len() as u64, "élément", "éléments");
    let spec = Spec {
        title: format!("Restauration de {what}"),
        label: format!("restauration de {what}"),
        done: Some(format!("{what} restauré{}", if items.len() > 1 { "s" } else { "" })),
        select: false,
    };
    spawn(window, spec, History::New, move |observer, cancel| {
        ops::restore(&items, observer, cancel)
    });
}

pub fn rename(window: &Rc<Window>, renames: Vec<(gio::File, String)>) {
    let label = match &renames[..] {
        [(file, _)] => format!("renommage de « {} »", ops::display_name(file)),
        _ => format!("renommage de {} éléments", renames.len()),
    };
    let spec = Spec { title: "Renommage".into(), label, done: None, select: true };
    spawn(window, spec, History::New, move |observer, cancel| {
        ops::rename(&renames, observer, cancel)
    });
}

pub fn chmod(window: &Rc<Window>, files: Vec<gio::File>, mask: u32, bits: u32, recursive: bool) {
    let what = describe(&files);
    let spec = Spec {
        title: format!("Permissions de {what}"),
        label: format!("permissions de {what}"),
        done: None,
        select: false,
    };
    spawn(window, spec, History::New, move |observer, cancel| {
        ops::chmod(&files, mask, bits, recursive, observer, cancel)
    });
}

pub fn compress(window: &Rc<Window>, files: Vec<gio::File>, dir: gio::File, name: String) {
    let spec = Spec {
        title: format!("Création de « {name} »"),
        label: format!("création de « {name} »"),
        done: None,
        select: true,
    };
    spawn(window, spec, History::New, move |observer, cancel| {
        archive::compress(&files, &dir, &name, observer, cancel)
    });
}

pub fn extract(window: &Rc<Window>, archives: Vec<gio::File>, dir: gio::File) {
    let what = describe(&archives);
    let spec = Spec {
        title: format!("Extraction de {what}"),
        label: format!("extraction de {what}"),
        done: None,
        select: true,
    };
    spawn(window, spec, History::New, move |observer, cancel| {
        archive::extract(&archives, &dir, observer, cancel)
    });
}

/// Crée un élément et le sélectionne. `work` renvoie l'étape à journaliser.
pub fn create(
    window: &Rc<Window>,
    label: String,
    work: impl FnOnce() -> hdg_files_core::Result<Step> + Send + 'static,
) {
    let spec = Spec { title: "Création".into(), label, done: None, select: true };
    spawn(window, spec, History::New, move |_, _| {
        let mut outcome = Outcome::default();
        match work() {
            Ok(step) => outcome.journal.push(step),
            Err(error) => outcome.failures.push(ops::Failure { name: String::new(), error }),
        }
        outcome
    });
}

pub fn undo(window: &Rc<Window>) {
    let Some(entry) = app::state().undo.borrow_mut().pop() else { return };
    revert(window, entry, History::Undone);
}

pub fn redo(window: &Rc<Window>) {
    let Some(entry) = app::state().redo.borrow_mut().pop() else { return };
    revert(window, entry, History::Redone);
}

fn revert(window: &Rc<Window>, entry: Undoable, history: History) {
    app::emit(&Event::Undo);
    let word = if history == History::Undone { "Annulé" } else { "Rétabli" };
    let spec = Spec {
        title: format!("{word} : {}", entry.label),
        done: Some(format!("{word} : {}", entry.label)),
        label: entry.label,
        select: true,
    };
    spawn(window, spec, history, move |observer, cancel| {
        ops::revert(&entry.steps, observer, cancel)
    });
}
