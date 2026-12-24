//! Opérations sur les fichiers : copie, déplacement, corbeille, suppression, annulation.
//!
//! Garanties, pour les fichiers locaux :
//!
//! - **Pas de fichier tronqué** : une copie s'écrit sous un nom temporaire caché, puis prend son
//!   nom définitif d'un seul coup.
//! - **Pas d'écrasement silencieux** : le nom définitif est posé avec `RENAME_NOREPLACE`, et un
//!   fichier remplacé sur demande part à la corbeille.
//! - **Pas de perte au déplacement entre volumes** : la source n'est supprimée qu'une fois la
//!   copie complète et synchronisée sur le disque.
//! - **Tout est annulable**, sauf la suppression définitive : chaque opération rend un journal
//!   de [`Step`] que [`revert`] sait inverser, et l'inverse d'un journal est un journal.

mod transfer;

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gio::prelude::*;

use crate::error::{Error, Result, check};
use crate::trash::{self, TrashedItem};
use crate::{fsutil, names};

/// Délai minimal entre deux notifications de progression.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Copy,
    Move,
    /// Lien symbolique vers la source.
    Link,
}

/// Une modification élémentaire du système de fichiers, réversible.
#[derive(Debug, Clone)]
pub enum Step {
    Create(gio::File),
    Trash(TrashedItem),
    Move {
        from: gio::File,
        to: gio::File,
    },
    /// Dossier vidé par une fusion, puis retiré.
    RemoveDir(gio::File),
    /// Inverse de [`Step::RemoveDir`].
    MakeDir(gio::File),
    Chmod {
        file: gio::File,
        old: u32,
        new: u32,
    },
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_items: u64,
    pub total_items: u64,
    /// Nom de l'élément en cours.
    pub current: String,
}

impl Progress {
    /// Avancement entre 0 et 1, ou `None` tant que le total est inconnu.
    pub fn fraction(&self) -> Option<f64> {
        let ratio = |done: u64, total: u64| (done as f64 / total as f64).min(1.0);
        if self.total_bytes > 0 {
            Some(ratio(self.done_bytes, self.total_bytes))
        } else if self.total_items > 0 {
            Some(ratio(self.done_items, self.total_items))
        } else {
            None
        }
    }
}

/// Un élément porte déjà le nom voulu.
#[derive(Debug, Clone)]
pub struct Conflict {
    pub source: gio::File,
    pub target: gio::File,
    pub source_is_dir: bool,
    pub target_is_dir: bool,
    /// Nom libre proposé pour garder les deux.
    pub suggested: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Remplace un fichier (l'ancien va à la corbeille) ou fusionne deux dossiers.
    Replace,
    Skip,
    Rename(String),
    /// Garde les deux, sous un nom libre.
    KeepBoth,
    Cancel,
}

#[derive(Debug, Clone)]
pub struct Answer {
    pub resolution: Resolution,
    pub apply_to_all: bool,
}

/// Lien entre une opération, dans son thread, et l'interface.
pub trait Observer {
    fn progress(&self, progress: &Progress);
    /// Bloque jusqu'à la réponse de l'utilisateur.
    fn conflict(&self, conflict: &Conflict) -> Answer;
}

/// Un élément n'a pas pu être traité ; l'opération a continué avec les autres.
#[derive(Debug, Clone)]
pub struct Failure {
    pub name: String,
    pub error: Error,
}

#[derive(Debug, Default)]
pub struct Outcome {
    /// Ce qui a réellement changé, y compris après une annulation ou une erreur.
    pub journal: Vec<Step>,
    pub failures: Vec<Failure>,
    pub cancelled: bool,
}

impl Outcome {
    /// Éléments à sélectionner une fois l'opération finie.
    pub fn results(&self) -> Vec<gio::File> {
        // Un échange de noms passe par des noms temporaires : seul le dernier compte. En
        // remontant le journal, un nom quitté plus tard est déjà connu.
        let mut left = HashSet::new();
        let mut files = Vec::new();
        for step in self.journal.iter().rev() {
            let (Step::Create(file) | Step::Move { to: file, .. }) = step else { continue };
            if !left.contains(&file.uri()) {
                files.push(file.clone());
            }
            if let Step::Move { from, .. } = step {
                left.insert(from.uri());
            }
        }
        files.reverse();
        files
    }
}

pub(crate) struct Context<'a> {
    observer: &'a dyn Observer,
    cancel: &'a gio::Cancellable,
    progress: Progress,
    notified: Instant,
    outcome: Outcome,
    /// Réponse retenue pour les conflits suivants, séparément pour fichiers et dossiers.
    file_policy: Option<Resolution>,
    dir_policy: Option<Resolution>,
}

impl<'a> Context<'a> {
    fn new(observer: &'a dyn Observer, cancel: &'a gio::Cancellable) -> Self {
        Self {
            observer,
            cancel,
            progress: Progress::default(),
            notified: Instant::now(),
            outcome: Outcome::default(),
            file_policy: None,
            dir_policy: None,
        }
    }

    fn start(&mut self, file: &gio::File) {
        self.progress.current = display_name(file);
        self.tick();
    }

    fn tick(&mut self) {
        if self.notified.elapsed() >= PROGRESS_INTERVAL {
            self.observer.progress(&self.progress);
            self.notified = Instant::now();
        }
    }

    fn item_done(&mut self) {
        self.progress.done_items += 1;
        self.tick();
    }

    /// Relève un échec ; renvoie `Err` s'il doit arrêter toute l'opération.
    fn fail(&mut self, file: &gio::File, error: Error) -> Result<()> {
        if error.is_cancelled() {
            return Err(error);
        }
        let fatal = error.is_fatal();
        self.outcome.failures.push(Failure { name: display_name(file), error: error.clone() });
        if fatal { Err(error) } else { Ok(()) }
    }

    fn finish(mut self, result: Result<()>) -> Outcome {
        self.outcome.cancelled = matches!(result, Err(Error::Cancelled));
        self.observer.progress(&self.progress);
        self.outcome
    }

    /// Applique `action` à chaque élément, en relevant les échecs.
    fn each(
        &mut self,
        files: &[gio::File],
        mut action: impl FnMut(&mut Self, &gio::File) -> Result<()>,
    ) -> Result<()> {
        for file in files {
            check(self.cancel)?;
            self.start(file);
            if let Err(error) = action(self, file) {
                self.fail(file, error)?;
            }
        }
        Ok(())
    }
}

pub fn display_name(file: &gio::File) -> String {
    file.basename()
        .map_or_else(|| file.uri().to_string(), |name| name.to_string_lossy().into_owned())
}

/// Chemin d'un fichier réellement local ; un montage gvfs a un chemin FUSE, mais n'est pas local.
pub fn native_path(file: &gio::File) -> Option<PathBuf> {
    if file.is_native() { file.path() } else { None }
}

pub(crate) fn exists(file: &gio::File) -> bool {
    match native_path(file) {
        // Un lien cassé occupe son nom : on ne suit pas le lien.
        Some(path) => path.symlink_metadata().is_ok(),
        None => file.query_exists(gio::Cancellable::NONE),
    }
}

/// Copie, déplace ou lie `sources` dans le dossier `dest`.
pub fn transfer(
    sources: &[gio::File],
    dest: &gio::File,
    mode: Mode,
    observer: &dyn Observer,
    cancel: &gio::Cancellable,
) -> Outcome {
    let mut ctx = Context::new(observer, cancel);
    let result = transfer::run(&mut ctx, sources, dest, mode);
    ctx.finish(result)
}

/// Met à la corbeille. Les éléments d'un volume sans corbeille échouent avec
/// [`Error::TrashUnavailable`], pour que l'interface propose la suppression définitive.
pub fn trash(files: &[gio::File], observer: &dyn Observer, cancel: &gio::Cancellable) -> Outcome {
    let mut ctx = Context::new(observer, cancel);
    ctx.progress.total_items = files.len() as u64;
    let result = ctx.each(files, |ctx, file| {
        match native_path(file) {
            Some(path) => {
                let item = trash::put(&path)?;
                ctx.outcome.journal.push(Step::Trash(item));
            }
            None => file.trash(Some(ctx.cancel)).map_err(|error| {
                if error.matches(gio::IOErrorEnum::NotSupported) {
                    Error::TrashUnavailable(file.uri().as_str().into())
                } else {
                    error.into()
                }
            })?,
        }
        ctx.item_done();
        Ok(())
    });
    ctx.finish(result)
}

/// Supprime définitivement. Aucune annulation possible.
pub fn delete(files: &[gio::File], observer: &dyn Observer, cancel: &gio::Cancellable) -> Outcome {
    let mut ctx = Context::new(observer, cancel);
    let result = transfer::count(&mut ctx, files, false)
        .and_then(|()| ctx.each(files, |ctx, file| transfer::delete_tree(ctx, file)));
    ctx.finish(result)
}

/// Supprime définitivement des éléments de la corbeille.
pub fn purge(items: &[TrashedItem], observer: &dyn Observer, cancel: &gio::Cancellable) -> Outcome {
    let mut ctx = Context::new(observer, cancel);
    let files: Vec<_> = items.iter().map(|i| gio::File::for_path(&i.stored)).collect();
    let result = transfer::count(&mut ctx, &files, false).and_then(|()| {
        for (item, file) in items.iter().zip(&files) {
            check(cancel)?;
            ctx.start(file);
            let purged = trash::purge(item, &mut || {
                ctx.item_done();
                !cancel.is_cancelled()
            });
            if let Err(error) = purged {
                check(cancel)?;
                ctx.fail(file, error)?;
            }
        }
        Ok(())
    });
    ctx.finish(result)
}

/// Restaure des éléments de la corbeille à leur emplacement d'origine.
pub fn restore(
    items: &[TrashedItem],
    observer: &dyn Observer,
    cancel: &gio::Cancellable,
) -> Outcome {
    let steps: Vec<_> = items.iter().cloned().map(Step::Trash).collect();
    revert(&steps, observer, cancel)
}

/// Renomme plusieurs éléments d'un coup.
///
/// Les noms peuvent se chevaucher (échanger `a` et `b`) : si un nom voulu est encore occupé par
/// un élément du lot, tout passe d'abord par des noms temporaires.
pub fn rename(
    renames: &[(gio::File, String)],
    observer: &dyn Observer,
    cancel: &gio::Cancellable,
) -> Outcome {
    let mut ctx = Context::new(observer, cancel);
    ctx.progress.total_items = renames.len() as u64;
    let plan: Vec<_> = renames
        .iter()
        .filter_map(|(file, name)| {
            let target = file.parent()?.child(name);
            (!target.equal(file)).then(|| (file.clone(), target))
        })
        .collect();
    let sources: HashSet<_> = plan.iter().map(|(source, _)| source.uri()).collect();
    let overlap = plan.iter().any(|(_, target)| sources.contains(&target.uri()));

    let result = (|| {
        for (_, name) in renames {
            if let Some(problem) = names::problem(name) {
                return Err(Error::msg(problem));
            }
        }
        check(cancel)?;
        // Une erreur qui arrête tout ne doit pas laisser de noms temporaires : le reste du lot
        // retrouve alors son nom d'origine. Pour la même raison, un lot commencé va à son terme.
        let mut fatal = None;
        let mut staged = Vec::new();
        for (file, target) in &plan {
            let mut from = file.clone();
            if overlap {
                let Some(parent) = file.parent() else { continue };
                let temp = parent.child(fsutil::temp_name(""));
                match transfer::rename_file(file, &temp, cancel) {
                    Ok(()) => {
                        let step = Step::Move { from: file.clone(), to: temp.clone() };
                        ctx.outcome.journal.push(step);
                        from = temp;
                    }
                    Err(error) => {
                        fatal = ctx.fail(file, error).err();
                        if fatal.is_some() {
                            break;
                        }
                        continue;
                    }
                }
            }
            staged.push((file.clone(), from, target.clone()));
        }
        for (file, from, target) in staged {
            ctx.start(&file);
            let target = match fatal {
                Some(_) if overlap => file.clone(),
                Some(_) => break,
                None => target,
            };
            match transfer::rename_file(&from, &target, &gio::Cancellable::new()) {
                Ok(()) => ctx.outcome.journal.push(Step::Move { from, to: target }),
                Err(error) => {
                    if overlap
                        && transfer::rename_file(&from, &file, &gio::Cancellable::new()).is_ok()
                    {
                        ctx.outcome.journal.push(Step::Move { from, to: file.clone() });
                    }
                    fatal = ctx.fail(&file, error).err().or(fatal);
                }
            }
            ctx.item_done();
        }
        fatal.map_or(Ok(()), Err)
    })();
    if let Err(error @ (Error::Failed(_) | Error::NoSpace(_))) = &result
        && ctx.outcome.failures.is_empty()
    {
        ctx.outcome.failures.push(Failure { name: String::new(), error: error.clone() });
    }
    ctx.finish(result)
}

/// Crée un dossier. Échoue si le nom est pris.
pub fn create_dir(parent: &gio::File, name: &str) -> Result<Step> {
    let file = named_child(parent, name)?;
    file.make_directory(gio::Cancellable::NONE)?;
    Ok(Step::Create(file))
}

/// Crée un fichier vide, ou une copie du modèle `template`.
pub fn create_file(parent: &gio::File, name: &str, template: Option<&gio::File>) -> Result<Step> {
    let file = named_child(parent, name)?;
    match template {
        Some(template) => template.copy(
            &file,
            gio::FileCopyFlags::TARGET_DEFAULT_PERMS,
            gio::Cancellable::NONE,
            None,
        )?,
        None => {
            file.create(gio::FileCreateFlags::NONE, gio::Cancellable::NONE)?
                .close(gio::Cancellable::NONE)?;
        }
    }
    Ok(Step::Create(file))
}

fn named_child(parent: &gio::File, name: &str) -> Result<gio::File> {
    match names::problem(name) {
        Some(problem) => Err(Error::msg(problem)),
        None => Ok(parent.child(name)),
    }
}

/// Change les permissions de `files`, et de leur contenu si `recursive`.
///
/// `mask` désigne les bits à modifier et `bits` leur valeur. En récursif, le droit d'exécution
/// n'est ajouté qu'aux dossiers et aux fichiers déjà exécutables.
pub fn chmod(
    files: &[gio::File],
    mask: u32,
    bits: u32,
    recursive: bool,
    observer: &dyn Observer,
    cancel: &gio::Cancellable,
) -> Outcome {
    let mut ctx = Context::new(observer, cancel);
    let result =
        ctx.each(files, |ctx, file| transfer::chmod_tree(ctx, file, mask, bits, recursive, true));
    ctx.finish(result)
}

/// Inverse un journal, du dernier changement au premier.
///
/// Le journal obtenu, inversé à son tour, rétablit l'opération d'origine.
pub fn revert(steps: &[Step], observer: &dyn Observer, cancel: &gio::Cancellable) -> Outcome {
    let mut ctx = Context::new(observer, cancel);
    ctx.progress.total_items = steps.len() as u64;
    let result = (|| {
        for step in steps.iter().rev() {
            check(cancel)?;
            let (subject, inverse) = revert_step(&mut ctx, step);
            match inverse {
                Ok(step) => ctx.outcome.journal.push(step),
                Err(error) => ctx.fail(&subject, error)?,
            }
            ctx.item_done();
        }
        Ok(())
    })();
    ctx.finish(result)
}

fn revert_step(ctx: &mut Context<'_>, step: &Step) -> (gio::File, Result<Step>) {
    match step {
        // Un élément créé puis modifié ne doit pas disparaître : il part à la corbeille.
        Step::Create(file) => {
            ctx.start(file);
            let inverse = native_path(file)
                .ok_or_else(|| Error::TrashUnavailable(file.uri().as_str().into()))
                .and_then(|path| trash::put(&path))
                .map(Step::Trash);
            (file.clone(), inverse)
        }
        Step::Trash(item) => {
            let file = gio::File::for_path(&item.original);
            ctx.start(&file);
            let inverse = trash::restore(item).map(|p| Step::Create(gio::File::for_path(p)));
            (file, inverse)
        }
        Step::Move { from, to } => {
            ctx.start(to);
            let inverse = transfer::relocate(ctx, to, from)
                .map(|()| Step::Move { from: to.clone(), to: from.clone() });
            (to.clone(), inverse)
        }
        Step::RemoveDir(file) => {
            ctx.start(file);
            let made = if exists(file) {
                Ok(())
            } else {
                file.make_directory_with_parents(Some(ctx.cancel)).map_err(Error::from)
            };
            (file.clone(), made.map(|()| Step::MakeDir(file.clone())))
        }
        Step::MakeDir(file) => {
            ctx.start(file);
            let removed = transfer::remove_empty_dir(file, ctx.cancel);
            (file.clone(), removed.map(|()| Step::RemoveDir(file.clone())))
        }
        Step::Chmod { file, old, new } => {
            ctx.start(file);
            let inverse = transfer::set_mode(file, *old).map(|()| Step::Chmod {
                file: file.clone(),
                old: *new,
                new: *old,
            });
            (file.clone(), inverse)
        }
    }
}
