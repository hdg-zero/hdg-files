//! Glisser-déposer : cibles, et choix entre déplacer et copier.
//!
//! L'interface signale ce que la souris survole et affiche la réponse. Tant qu'un volume n'a pas
//! répondu, elle redemande : un partage qui se monte devient utilisable sur place.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gio::prelude::*;
use hdg_files_core::ops::{Mode, native_path};
use hdg_files_core::probe::{Links, Probe, UI_WAIT, probe_recent};
use hdg_files_core::trash;
use serde_json::json;

use crate::location::Location;
use crate::page::Page;
use crate::protocol::DropPlace;
use crate::window::Window;
use crate::{app, jobs, pathbar, transfer};

/// Le départ d'un glissement n'attend pas plus longtemps le portail des documents.
const TRANSFER_WAIT: Duration = Duration::from_millis(100);

/// Réponse à un survol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Refused,
    Copy,
    Move,
    /// Fichiers glissés pas encore connus, ou volume qui n'a pas répondu : refusé pour l'instant.
    Waiting,
}

impl Choice {
    fn name(self) -> &'static str {
        match self {
            Self::Refused => "none",
            Self::Copy => "copy",
            Self::Move => "move",
            Self::Waiting => "waiting",
        }
    }
}

#[derive(Clone)]
enum Target {
    Folder(gio::File),
    Trash,
}

/// Fichiers du glissement en cours.
pub struct Dragged {
    files: Rc<RefCell<Vec<gio::File>>>,
    /// Faux tant que le portail n'a pas donné les fichiers d'une application isolée.
    known: Rc<Cell<bool>>,
    /// L'origine permet-elle de déplacer ? Sinon elle garde ses fichiers.
    can_move: bool,
    /// Dernier choix fait. Le calculer parcourt les fichiers glissés, qui peuvent être nombreux,
    /// et interroge deux volumes : inutile tant que la souris reste au même endroit.
    decision: RefCell<Option<(gio::File, bool, Choice)>>,
}

impl Dragged {
    pub fn new(uris: &[String], key: String, can_move: bool) -> Self {
        let list = uris.iter().map(|u| gio::File::for_uri(u)).collect();
        let files = Rc::new(RefCell::new(list));
        let known = Rc::new(Cell::new(true));
        // Une application isolée voit d'autres chemins : seuls ceux du portail sont bons.
        if !key.is_empty() {
            known.set(false);
            let (files, known) = (Rc::clone(&files), Rc::clone(&known));
            glib::spawn_future_local(async move {
                let paths = gio::spawn_blocking(move || transfer::retrieve(&key)).await;
                if let Ok(Some(paths)) = paths {
                    files.replace(paths.iter().map(gio::File::for_path).collect());
                }
                known.set(true);
            });
        }
        Self { files, known, can_move, decision: RefCell::default() }
    }

    fn choose(&self, target: &Target, ctrl: bool) -> Choice {
        if !self.known.get() {
            return Choice::Waiting;
        }
        let files = self.files.borrow();
        let dest = match target {
            Target::Trash => return trash_choice(&files, self.can_move),
            Target::Folder(dest) => dest,
        };
        if let Some((known, with, choice)) = &*self.decision.borrow()
            && *with == ctrl
            && known.equal(dest)
        {
            return *choice;
        }
        let choice = transfer_choice(&files, dest, ctrl, self.can_move);
        if choice != Choice::Waiting {
            self.decision.replace(Some((dest.clone(), ctrl, choice)));
        }
        choice
    }
}

/// Déplacer, y compris d'un volume à l'autre ; Ctrl copie.
fn transfer_choice(files: &[gio::File], dest: &gio::File, ctrl: bool, can_move: bool) -> Choice {
    if files.is_empty() || files.iter().any(|f| f.equal(dest) || dest.has_prefix(f)) {
        return Choice::Refused;
    }
    // Un volume qui ne répond pas ne peut rien recevoir, et l'interroger figerait la fenêtre.
    // Un lien compte pour le dossier qu'il vise.
    match native_path(dest).map(|path| probe_recent(&path, Links::Follow, UI_WAIT)) {
        Some(Probe::Waiting) => return Choice::Waiting,
        // Signet dont le dossier a été déplacé ou supprimé : le dépôt échouerait.
        Some(Probe::Missing) => return Choice::Refused,
        Some(Probe::Found(_)) | None => {}
    }
    if ctrl {
        return Choice::Copy;
    }
    // Déposer un élément dans son propre dossier n'a pas d'effet utile.
    if files.iter().all(|f| f.parent().is_some_and(|p| p.equal(dest))) {
        return Choice::Refused;
    }
    // Une origine qui ne permet pas de déplacer garde ses fichiers.
    if can_move { Choice::Move } else { Choice::Copy }
}

/// Mettre à la corbeille, sauf ce qui s'y trouve déjà.
fn trash_choice(files: &[gio::File], can_move: bool) -> Choice {
    let trashed = |f: &gio::File| native_path(f).is_some_and(|path| trash::contains(&path));
    if files.is_empty() || !can_move || files.iter().any(trashed) {
        Choice::Refused
    } else {
        Choice::Move
    }
}

fn target_for(location: &Location) -> Option<Target> {
    match location {
        // La liste des machines du réseau n'est pas un dossier où écrire.
        Location::Folder(file) if file.has_uri_scheme("network") => None,
        Location::Folder(file) => Some(Target::Folder(file.clone())),
        Location::Trash => Some(Target::Trash),
        Location::Recent | Location::Starred => None,
    }
}

/// Cible et choix pour la position survolée. Le dernier champ est le dossier visé dans la vue.
fn decide(
    window: &Window,
    dragged: &Dragged,
    place: DropPlace,
    ctrl: bool,
) -> (Option<Target>, Choice, Option<usize>) {
    let page = window.page();
    let target = match place {
        // Le sélecteur ne déplace rien.
        _ if !window.is_manager() => None,
        DropPlace::View(index) => {
            let Some(page) = page else { return (None, Choice::Refused, None) };
            if let Some(index) = index
                && let Some(folder) = page.folder_at(index)
            {
                let target = Target::Folder(folder);
                let choice = dragged.choose(&target, ctrl);
                if choice != Choice::Refused {
                    return (Some(target), choice, Some(index));
                }
            }
            target_for(&page.location())
        }
        DropPlace::Segment(index) => page
            .and_then(|p| pathbar::segments(&p.location()).into_iter().nth(index))
            .and_then(|segment| target_for(&segment.location)),
        DropPlace::Sidebar(id) => app::state().sidebar.location(id).as_ref().and_then(target_for),
    };
    let choice = target.as_ref().map_or(Choice::Refused, |t| dragged.choose(t, ctrl));
    (target, choice, None)
}

/// Répond à un survol.
pub fn over(window: &Rc<Window>, place: DropPlace, ctrl: bool) {
    let state = app::state();
    let dragged = state.dragged.borrow();
    let Some(dragged) = &*dragged else { return };
    let (_, choice, item) = decide(window, dragged, place, ctrl);
    app::send(&json!({
        "type": "drop-choice", "window": window.id, "action": choice.name(), "item": item,
    }));
}

/// Dépôt : le choix est refait ici, celui affiché par l'interface ne fait pas foi.
pub fn receive(window: &Rc<Window>, place: DropPlace, ctrl: bool) {
    let Some(dragged) = app::state().dragged.take() else { return };
    let (target, choice, _) = decide(window, &dragged, place, ctrl);
    let mode = match choice {
        Choice::Refused => return,
        Choice::Waiting => {
            window.toast("Cet emplacement ne répond pas encore : rien n'a été déposé");
            return;
        }
        Choice::Copy => Mode::Copy,
        Choice::Move => Mode::Move,
    };
    let files = dragged.files.take();
    match target {
        Some(Target::Folder(dest)) => jobs::transfer(window, files, dest, mode),
        Some(Target::Trash) => jobs::trash(window, files),
        None => {}
    }
}

/// Donne à l'interface les adresses à glisser. Le sélecteur n'en donne aucune.
pub fn start(page: &Rc<Page>) {
    if !page.window().is_some_and(|w| w.is_manager()) {
        return;
    }
    let files = page.selected_files();
    if files.is_empty() {
        return;
    }
    let id = page.id;
    glib::spawn_future_local(async move {
        let uris: Vec<String> = files.iter().map(|f| f.uri().into()).collect();
        let shared = gio::spawn_blocking(move || transfer::share(&files));
        let key = glib::future_with_timeout(TRANSFER_WAIT, shared).await;
        let key = key.ok().and_then(Result::ok).flatten();
        app::send(&json!({ "type": "drag", "page": id, "uris": uris, "transfer": key }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| gio::File::for_path(dir.path().join(name));
        let (a, b) = (file("a"), file("b"));
        std::fs::create_dir(a.path().unwrap()).unwrap();
        std::fs::create_dir(b.path().unwrap()).unwrap();
        let source = [b.child("x")];
        std::fs::write(source[0].path().unwrap(), "x").unwrap();
        assert_eq!(transfer_choice(&source, &a, false, true), Choice::Move);
        assert_eq!(transfer_choice(&source, &a, true, true), Choice::Copy);
        // L'origine garde ses fichiers.
        assert_eq!(transfer_choice(&source, &a, false, false), Choice::Copy);
        // Un autre volume ne change rien. /proc en est toujours un.
        let other = gio::File::for_path("/proc");
        assert_eq!(transfer_choice(&source, &other, false, true), Choice::Move);
        assert_eq!(transfer_choice(&source, &other, true, true), Choice::Copy);
        // Son propre dossier, sauf pour y faire une copie.
        assert_eq!(transfer_choice(&source, &b, false, true), Choice::Refused);
        assert_eq!(transfer_choice(&source, &b, true, true), Choice::Copy);
        // Un dossier dans lui-même.
        let sub = b.child("sous");
        assert_eq!(transfer_choice(std::slice::from_ref(&b), &sub, false, true), Choice::Refused);
        assert_eq!(transfer_choice(&source, &file("absent"), false, true), Choice::Refused);
    }
}
