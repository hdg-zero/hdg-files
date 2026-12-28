//! Arrivée d'un glissement : cibles, choix entre déplacer et copier, surlignement.

use std::cell::{Cell, RefCell};
use std::os::unix::fs::MetadataExt;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use hdg_files_core::ops::{Mode, native_path};
use hdg_files_core::probe::{Links, Probe, UI_WAIT, probe_recent};
use hdg_files_core::trash;

use super::cells::set_class;
use crate::host::HostRef;
use crate::jobs;
use crate::window::Window;

/// Intervalle entre deux demandes tant qu'une cible survolée n'a pas de réponse.
const POLL_DELAY: Duration = Duration::from_millis(50);

/// Réponse à un survol.
#[derive(Clone, Copy)]
pub enum Choice {
    /// Vide : dépôt refusé.
    Action(gdk::DragAction),
    /// Contenu glissé pas encore lu, ou volume qui n'a pas répondu : refusé pour l'instant.
    Waiting,
}

impl Choice {
    pub const REFUSED: Self = Self::Action(gdk::DragAction::empty());

    pub fn is_accepted(self) -> bool {
        matches!(self, Self::Action(action) if !action.is_empty())
    }
}

/// Interroge `choose` à l'entrée sur la cible, puis à chaque mouvement. Tant que la réponse
/// manque, redemande sans attendre que la souris bouge : un partage qui se monte devient
/// utilisable sur place.
pub fn follow_drag(
    target: &gtk::DropTarget,
    choose: impl Fn(&gtk::DropTarget, f64, f64) -> Choice + 'static,
) {
    let point = Cell::new((0.0, 0.0));
    let polling = Cell::new(false);
    let follow = Rc::new(Follow { choose, point, polling });
    // Un geste rapide peut s'arrêter sur la cible sans autre mouvement que l'entrée.
    target.connect_enter({
        let follow = Rc::clone(&follow);
        move |target, x, y| follow.ask(target, x, y)
    });
    target.connect_motion(move |target, x, y| follow.ask(target, x, y));
}

struct Follow<F> {
    choose: F,
    point: Cell<(f64, f64)>,
    polling: Cell<bool>,
}

impl<F: Fn(&gtk::DropTarget, f64, f64) -> Choice + 'static> Follow<F> {
    fn ask(self: &Rc<Self>, target: &gtk::DropTarget, x: f64, y: f64) -> gdk::DragAction {
        self.point.set((x, y));
        if let Choice::Action(action) = (self.choose)(target, x, y) {
            return action;
        }
        if !self.polling.replace(true) {
            let (follow, target) = (Rc::clone(self), target.downgrade());
            glib::timeout_add_local(POLL_DELAY, move || follow.ask_again(target.upgrade()));
        }
        gdk::DragAction::empty()
    }

    fn ask_again(&self, target: Option<gtk::DropTarget>) -> glib::ControlFlow {
        // Plus de dépôt en cours : la souris est partie ou a lâché.
        if let Some(target) = target
            && let Some(drop) = target.current_drop()
        {
            let (x, y) = self.point.get();
            let Choice::Action(action) = (self.choose)(&target, x, y) else {
                return glib::ControlFlow::Continue;
            };
            let accepted = if action.is_empty() { action } else { target.actions() };
            drop.status(accepted, action);
        }
        self.polling.set(false);
        glib::ControlFlow::Break
    }
}

/// Dernier choix fait par une cible. Le calculer relit la liste des fichiers glissés, qui peut
/// être longue, et interroge deux volumes : inutile tant que la souris reste au même endroit.
#[derive(Default)]
pub struct Decision(RefCell<Option<(gio::File, gdk::ModifierType, gdk::DragAction)>>);

impl Decision {
    pub fn choose(&self, target: &gtk::DropTarget, dest: &gio::File) -> Choice {
        let keys = target.current_event_state()
            & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK);
        if let Some((known, with, action)) = &*self.0.borrow()
            && *with == keys
            && known.equal(dest)
        {
            return Choice::Action(*action);
        }
        let choice = transfer_choice(target, dest, keys);
        if let Choice::Action(action) = choice {
            self.0.replace(Some((dest.clone(), keys, action)));
        }
        choice
    }

    /// À appeler quand la souris quitte la cible : le glissement suivant portera autre chose.
    pub fn reset(&self) {
        self.0.take();
    }
}

pub fn drop_target() -> gtk::DropTarget {
    let target = gtk::DropTarget::new(
        gdk::FileList::static_type(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    // La liste des fichiers est connue dès le survol : l'action affichée est la bonne.
    target.set_preload(true);
    target
}

/// Déplacer sur le même volume, copier ailleurs ; Ctrl force la copie et Maj le déplacement.
fn transfer_choice(target: &gtk::DropTarget, dest: &gio::File, keys: gdk::ModifierType) -> Choice {
    let Some(list) = target.value_as::<gdk::FileList>() else { return Choice::Waiting };
    let files = list.files();
    if files.iter().any(|f| f.equal(dest) || dest.has_prefix(f)) {
        return Choice::REFUSED;
    }
    // Un volume qui ne répond pas ne peut rien recevoir, et l'interroger figerait la fenêtre.
    // Un lien compte pour le dossier qu'il vise.
    let volume = volume_of(dest, Links::Follow);
    match volume {
        Volume::Unreachable => return Choice::Waiting,
        // Signet dont le dossier a été déplacé ou supprimé : le dépôt échouerait.
        Volume::Missing => return Choice::REFUSED,
        Volume::Device(_) | Volume::Remote => {}
    }
    let wanted = if keys.contains(gdk::ModifierType::CONTROL_MASK) {
        gdk::DragAction::COPY
    } else if keys.contains(gdk::ModifierType::SHIFT_MASK) {
        gdk::DragAction::MOVE
    } else {
        // Déposer un élément dans son propre dossier n'a pas d'effet utile.
        if !files.is_empty() && files.iter().all(|f| f.parent().is_some_and(|p| p.equal(dest))) {
            return Choice::REFUSED;
        }
        match files.first().map(|f| volume_of(f, Links::Keep)) {
            Some(Volume::Device(device)) if volume == Volume::Device(device) => {
                gdk::DragAction::MOVE
            }
            _ => gdk::DragAction::COPY,
        }
    };
    Choice::Action(wanted)
}

/// L'origine permet-elle `action` ? À ne demander qu'au dépôt : pendant le survol,
/// `Drop::actions` donne sous Wayland l'action retenue pour la cible précédente, et non celles
/// que l'origine propose. S'y fier refuserait une copie après un survol qui déplaçait.
fn is_offered(target: &gtk::DropTarget, action: gdk::DragAction) -> bool {
    target.current_drop().is_some_and(|drop| {
        // Glissement venu de l'application : l'origine est connue, sans passer par le compositeur.
        drop.drag().map_or(drop.actions(), |drag| drag.actions()).contains(action)
    })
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

/// Mettre à la corbeille, sauf ce qui s'y trouve déjà.
pub fn trash_choice(target: &gtk::DropTarget) -> Choice {
    let Some(list) = target.value_as::<gdk::FileList>() else { return Choice::Waiting };
    let trashed = |f: &gio::File| native_path(f).is_some_and(|path| trash::contains(&path));
    if list.files().iter().any(trashed) {
        return Choice::REFUSED;
    }
    Choice::Action(gdk::DragAction::MOVE)
}

pub fn receive(
    window: &Rc<Window>,
    target: &gtk::DropTarget,
    choice: Choice,
    files: Vec<gio::File>,
    dest: gio::File,
) -> bool {
    let Choice::Action(action) = choice else { return false };
    if action.is_empty() {
        return false;
    }
    // Une origine qui ne permet pas de déplacer garde ses fichiers.
    let moves = action == gdk::DragAction::MOVE && is_offered(target, action);
    let mode = if moves { Mode::Move } else { Mode::Copy };
    jobs::transfer(window, files, dest, mode);
    true
}

pub fn receive_trash(window: &Rc<Window>, target: &gtk::DropTarget, files: Vec<gio::File>) -> bool {
    let accepted = trash_choice(target).is_accepted() && is_offered(target, gdk::DragAction::MOVE);
    if accepted {
        jobs::trash(window, files);
    }
    accepted
}

/// Accepte des fichiers sur un bouton ou une ligne qui représente `folder`. Sans effet dans le
/// sélecteur, qui ne déplace rien.
pub fn accept_drops(widget: &impl IsA<gtk::Widget>, folder: gio::File, host: HostRef) {
    let decision = Rc::new(Decision::default());
    let choose = {
        let (decision, folder) = (Rc::clone(&decision), folder.clone());
        move |target: &gtk::DropTarget| decision.choose(target, &folder)
    };
    let reset = {
        let decision = Rc::clone(&decision);
        move || decision.reset()
    };
    accept(widget, host, choose, reset, move |window, target, files| {
        receive(window, target, decision.choose(target, &folder), files, folder.clone())
    });
}

/// Même chose pour un widget qui représente la corbeille.
pub fn accept_trash(widget: &impl IsA<gtk::Widget>, host: HostRef) {
    accept(widget, host, trash_choice, || {}, receive_trash);
}

/// Le widget entier est la cible, surlignée tant que le dépôt est possible.
fn accept(
    widget: &impl IsA<gtk::Widget>,
    host: HostRef,
    choose: impl Fn(&gtk::DropTarget) -> Choice + 'static,
    leave: impl Fn() + 'static,
    receive: impl Fn(&Rc<Window>, &gtk::DropTarget, Vec<gio::File>) -> bool + 'static,
) {
    if host.manager().is_none() {
        return;
    }
    let highlight = |target: &gtk::DropTarget, on: bool| {
        if let Some(widget) = target.widget() {
            set_class(&widget, "drop-folder", on);
        }
    };
    let target = drop_target();
    follow_drag(&target, move |target, _, _| {
        let choice = choose(target);
        highlight(target, choice.is_accepted());
        choice
    });
    target.connect_leave(move |target| {
        leave();
        highlight(target, false);
    });
    target.connect_drop(move |target, value, _, _| {
        highlight(target, false);
        match (host.manager(), value.get::<gdk::FileList>()) {
            (Some(window), Ok(list)) => receive(&window, target, list.files()),
            _ => false,
        }
    });
    widget.add_controller(target);
}

/// Signale le glissement à la feuille de style par la classe « dragging » de la fenêtre. GTK ne
/// met plus à jour le survol pendant ce temps : la dernière ligne survolée resterait colorée.
pub fn watch_drag(source: &gtk::DragSource, drag: &gdk::Drag) {
    let Some(window) = source.widget().and_then(|w| w.root()).and_downcast::<gtk::Window>() else {
        return;
    };
    set_class(&window, "dragging", true);
    // Portés par le glissement et non par sa source, qui peut disparaître avant la fin.
    let done = {
        let window = window.downgrade();
        move || {
            if let Some(window) = window.upgrade() {
                set_class(&window, "dragging", false);
            }
        }
    };
    drag.connect_dnd_finished({
        let done = done.clone();
        move |_| done()
    });
    drag.connect_cancel(move |_, _| done());
}
