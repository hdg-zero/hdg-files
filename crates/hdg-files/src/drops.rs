//! Glisser-déposer : cibles, et choix entre déplacer et copier.
//!
//! L'interface signale ce que la souris survole et affiche la réponse. Tant qu'un volume n'a pas
//! répondu, elle redemande : un partage qui se monte devient utilisable sur place.

use std::cell::{Cell, RefCell};
use std::os::unix::fs::MetadataExt;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Keys {
    ctrl: bool,
    shift: bool,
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
    decision: RefCell<Option<(gio::File, Keys, Choice)>>,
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

    fn choose(&self, target: &Target, keys: Keys) -> Choice {
        if !self.known.get() {
            return Choice::Waiting;
        }
        let files = self.files.borrow();
        let dest = match target {
            Target::Trash => return trash_choice(&files, self.can_move),
            Target::Folder(dest) => dest,
        };
        if let Some((known, with, choice)) = &*self.decision.borrow()
            && *with == keys
            && known.equal(dest)
        {
            return *choice;
        }
        let choice = transfer_choice(&files, dest, keys, self.can_move);
        if choice != Choice::Waiting {
            self.decision.replace(Some((dest.clone(), keys, choice)));
        }
        choice
    }
}

/// Déplacer sur le même volume, copier ailleurs ; Ctrl force la copie et Maj le déplacement.
fn transfer_choice(files: &[gio::File], dest: &gio::File, keys: Keys, can_move: bool) -> Choice {
    if files.is_empty() || files.iter().any(|f| f.equal(dest) || dest.has_prefix(f)) {
        return Choice::Refused;
    }
    // Un volume qui ne répond pas ne peut rien recevoir, et l'interroger figerait la fenêtre.
    // Un lien compte pour le dossier qu'il vise.
    let volume = volume_of(dest, Links::Follow);
    match volume {
        Volume::Unreachable => return Choice::Waiting,
        // Signet dont le dossier a été déplacé ou supprimé : le dépôt échouerait.
        Volume::Missing => return Choice::Refused,
        Volume::Device(_) | Volume::Remote => {}
    }
    if keys.ctrl {
        return Choice::Copy;
    }
    // Déposer un élément dans son propre dossier n'a pas d'effet utile.
    if !keys.shift && files.iter().all(|f| f.parent().is_some_and(|p| p.equal(dest))) {
        return Choice::Refused;
    }
    // Une origine qui ne permet pas de déplacer garde ses fichiers.
    if !can_move {
        return Choice::Copy;
    }
    match volume_of(&files[0], Links::Keep) {
        _ if keys.shift => Choice::Move,
        Volume::Device(device) if volume == Volume::Device(device) => Choice::Move,
        _ => Choice::Copy,
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Volume {
    Device(u64),
    /// Emplacement distant, sans numéro de volume.
    Remote,
    Missing,
    /// Pas de réponse à temps : partage hors de portée, disque qui démarre.
    Unreachable,
}

fn volume_of(file: &gio::File, links: Links) -> Volume {
    match native_path(file).map(|path| probe_recent(&path, links, UI_WAIT)) {
        Some(Probe::Found(metadata)) => Volume::Device(metadata.dev()),
        Some(Probe::Waiting) => Volume::Unreachable,
        Some(Probe::Missing) => Volume::Missing,
        None => Volume::Remote,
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
    keys: Keys,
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
                let choice = dragged.choose(&target, keys);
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
    let choice = target.as_ref().map_or(Choice::Refused, |t| dragged.choose(t, keys));
    (target, choice, None)
}

/// Répond à un survol.
pub fn over(window: &Rc<Window>, place: DropPlace, ctrl: bool, shift: bool) {
    let state = app::state();
    let dragged = state.dragged.borrow();
    let Some(dragged) = &*dragged else { return };
    let (_, choice, item) = decide(window, dragged, place, Keys { ctrl, shift });
    app::send(&json!({
        "type": "drop-choice", "window": window.id, "action": choice.name(), "item": item,
    }));
}

/// Dépôt : le choix est refait ici, celui affiché par l'interface ne fait pas foi.
pub fn receive(window: &Rc<Window>, place: DropPlace, ctrl: bool, shift: bool) {
    let Some(dragged) = app::state().dragged.take() else { return };
    let (target, choice, _) = decide(window, &dragged, place, Keys { ctrl, shift });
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
        let none = Keys::default();
        let (ctrl, shift) = (Keys { ctrl: true, ..none }, Keys { shift: true, ..none });
        assert_eq!(transfer_choice(&source, &a, none, true), Choice::Move);
        assert_eq!(transfer_choice(&source, &a, ctrl, true), Choice::Copy);
        // L'origine garde ses fichiers : même Maj ne les déplace pas.
        assert_eq!(transfer_choice(&source, &a, shift, false), Choice::Copy);
        // Son propre dossier, sauf pour y faire une copie.
        assert_eq!(transfer_choice(&source, &b, none, true), Choice::Refused);
        assert_eq!(transfer_choice(&source, &b, ctrl, true), Choice::Copy);
        // Un dossier dans lui-même.
        let sub = b.child("sous");
        assert_eq!(transfer_choice(std::slice::from_ref(&b), &sub, none, true), Choice::Refused);
        assert_eq!(transfer_choice(&source, &file("absent"), none, true), Choice::Refused);
    }
}
