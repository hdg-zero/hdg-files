//! Copie et déplacement d'arborescences, suppression et permissions récursives.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;

use gio::prelude::*;

use super::{Answer, Conflict, Context, Mode, Resolution, Step, display_name, exists, native_path};
use crate::error::{Error, Result, check};
use crate::{fsutil, names, trash};

const NOFOLLOW: gio::FileQueryInfoFlags = gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS;

/// Soin apporté à une copie.
#[derive(Clone, Copy)]
struct Care {
    /// Garde propriétaire et groupe : un élément déplacé reste le même.
    owner: bool,
    /// Attend l'écriture sur le disque de chaque fichier.
    sync: bool,
}

const COPY: Care = Care { owner: false, sync: false };
const MOVE_FILE: Care = Care { owner: true, sync: true };
/// Le volume entier est synchronisé une seule fois, à la fin.
const MOVE_TREE: Care = Care { owner: true, sync: false };

struct Meta {
    file_type: gio::FileType,
    size: u64,
}

impl Meta {
    fn is_dir(&self) -> bool {
        self.file_type == gio::FileType::Directory
    }
}

fn meta(file: &gio::File, cancel: &gio::Cancellable) -> Result<Meta> {
    if let Some(path) = native_path(file) {
        let meta = path.symlink_metadata()?;
        let kind = meta.file_type();
        return Ok(Meta {
            file_type: if kind.is_dir() {
                gio::FileType::Directory
            } else if kind.is_symlink() {
                gio::FileType::SymbolicLink
            } else if kind.is_file() {
                gio::FileType::Regular
            } else {
                gio::FileType::Special
            },
            size: if kind.is_file() { meta.len() } else { 0 },
        });
    }
    let info = file.query_info("standard::type,standard::size", NOFOLLOW, Some(cancel))?;
    Ok(Meta { file_type: info.file_type(), size: info.size().max(0) as u64 })
}

fn children(dir: &gio::File, cancel: &gio::Cancellable) -> Result<Vec<gio::File>> {
    if let Some(path) = native_path(dir) {
        return Ok(fs::read_dir(path)?
            .map(|entry| entry.map(|e| gio::File::for_path(e.path())))
            .collect::<io::Result<_>>()?);
    }
    let entries = dir.enumerate_children("standard::name", NOFOLLOW, Some(cancel))?;
    let mut files = Vec::new();
    while let Some(info) = entries.next_file(Some(cancel))? {
        files.push(dir.child(info.name()));
    }
    Ok(files)
}

fn device(file: &gio::File) -> Option<u64> {
    Some(native_path(file)?.symlink_metadata().ok()?.dev())
}

/// Totalise éléments et octets pour la barre de progression.
pub(super) fn count(ctx: &mut Context<'_>, files: &[gio::File], bytes: bool) -> Result<()> {
    let mut stack = files.to_vec();
    while let Some(file) = stack.pop() {
        check(ctx.cancel)?;
        // Un élément illisible sera signalé au moment de le traiter.
        let Ok(meta) = meta(&file, ctx.cancel) else {
            continue;
        };
        ctx.progress.total_items += 1;
        if bytes {
            ctx.progress.total_bytes += meta.size;
        }
        if meta.is_dir() {
            stack.extend(children(&file, ctx.cancel).unwrap_or_default());
        }
        ctx.tick();
    }
    Ok(())
}

pub(super) fn run(
    ctx: &mut Context<'_>,
    sources: &[gio::File],
    dest: &gio::File,
    mode: Mode,
) -> Result<()> {
    if let Some(path) = native_path(dest)
        && !path.is_dir()
    {
        return ctx.fail(dest, Error::msg("La destination n'est pas un dossier"));
    }

    // Un renommage sur le même volume est immédiat : inutile de parcourir l'arborescence.
    let dest_device = native_path(dest).and_then(|p| Some(p.metadata().ok()?.dev()));
    let heavy: Vec<_> = sources
        .iter()
        .filter(|s| match mode {
            Mode::Copy => true,
            Mode::Move => dest_device.is_none() || device(s) != dest_device,
            Mode::Link => false,
        })
        .cloned()
        .collect();
    count(ctx, &heavy, true)?;
    ctx.progress.total_items += (sources.len() - heavy.len()) as u64;
    check_space(ctx, &heavy, dest, dest_device)?;

    for source in sources {
        check(ctx.cancel)?;
        if let Err(error) = place(ctx, source, dest, mode, true) {
            ctx.fail(source, error)?;
        }
    }
    Ok(())
}

/// Refuse d'emblée une copie qui ne tiendra pas. Sur le même volume, un reflink ne coûte rien :
/// on ne préjuge pas.
fn check_space(
    ctx: &mut Context<'_>,
    sources: &[gio::File],
    dest: &gio::File,
    dest_device: Option<u64>,
) -> Result<()> {
    let other_volume = sources.iter().any(|s| device(s) != dest_device);
    let free = native_path(dest).and_then(|p| fsutil::free_space(&p));
    match free {
        Some(free) if other_volume && ctx.progress.total_bytes > free => {
            let error = Error::NoSpace(format!(
                "Espace insuffisant : {} nécessaires, {} libres",
                crate::format::size(ctx.progress.total_bytes),
                crate::format::size(free)
            ));
            ctx.fail(dest, error)
        }
        _ => Ok(()),
    }
}

/// Place `source` dans `dir`. `journal` est faux à l'intérieur d'un dossier nouvellement créé :
/// l'annuler suffit à annuler son contenu.
///
/// Renvoie `false` si l'élément, ou une partie de son contenu, a été ignoré.
fn place(
    ctx: &mut Context<'_>,
    source: &gio::File,
    dir: &gio::File,
    mode: Mode,
    journal: bool,
) -> Result<bool> {
    ctx.start(source);
    let info = meta(source, ctx.cancel)?;
    let name = source.basename().ok_or_else(|| Error::msg("Cet élément n'a pas de nom"))?;
    if info.is_dir() && mode != Mode::Link && (dir.equal(source) || dir.has_prefix(source)) {
        return Err(Error::msg("Un dossier ne peut pas être placé dans lui-même"));
    }

    let mut target = dir.child(&name);
    let mut replaced = false;
    if target.equal(source) {
        match mode {
            Mode::Move => {
                ctx.item_done();
                return Ok(true);
            }
            Mode::Copy | Mode::Link => {
                let name = names::copy_name(&display_name(source), info.is_dir(), |n| {
                    exists(&dir.child(n))
                });
                target = dir.child(name);
            }
        }
    }
    while exists(&target) {
        let target_is_dir = meta(&target, ctx.cancel)?.is_dir();
        let suggested =
            names::free_name(&display_name(&target), info.is_dir(), |n| exists(&dir.child(n)));
        let resolution = ask(
            ctx,
            Conflict {
                source: source.clone(),
                target: target.clone(),
                source_is_dir: info.is_dir(),
                target_is_dir,
                suggested: suggested.clone(),
            },
        );
        match resolution {
            Resolution::Cancel => return Err(Error::Cancelled),
            Resolution::Skip => {
                skip(ctx, source);
                return Ok(false);
            }
            Resolution::KeepBoth => target = dir.child(suggested),
            Resolution::Rename(name) => match names::problem(&name) {
                Some(problem) => return Err(Error::msg(problem)),
                None => target = dir.child(name),
            },
            Resolution::Replace if source.has_prefix(&target) => {
                return Err(Error::msg("Un dossier ne peut pas remplacer celui qui le contient"));
            }
            Resolution::Replace if info.is_dir() && target_is_dir && mode != Mode::Link => {
                return merge(ctx, source, &target, mode);
            }
            Resolution::Replace => {
                replaced = true;
                break;
            }
        }
    }

    match mode {
        Mode::Link => {
            let path = source
                .path()
                .ok_or_else(|| Error::msg("Lien impossible vers un emplacement distant"))?;
            if replaced {
                set_aside(ctx, &target, journal)?;
            }
            target.make_symbolic_link(path, Some(ctx.cancel))?;
            ctx.item_done();
            record(ctx, journal, Step::Create(target));
            Ok(true)
        }
        Mode::Copy => {
            if !info.is_dir() {
                copy_file(ctx, source, &target, &info, COPY, replaced.then_some(journal))?;
                record(ctx, journal, Step::Create(target));
                return Ok(true);
            }
            if replaced {
                set_aside(ctx, &target, journal)?;
            }
            copy_dir(ctx, source, &target, COPY, journal)
        }
        Mode::Move => {
            // L'ancien fichier n'est écarté que si le déplacement peut aboutir.
            let same_volume = native_path(source).is_some() && device(source) == dir_device(dir);
            if replaced && (same_volume || info.is_dir()) {
                set_aside(ctx, &target, journal)?;
                replaced = false;
            }
            if !replaced && try_rename(source, &target, ctx.cancel)? {
                ctx.item_done();
                record(ctx, journal, Step::Move { from: source.clone(), to: target });
                return Ok(true);
            }
            move_across(ctx, source, &target, &info, replaced.then_some(journal), journal)
        }
    }
}

fn dir_device(dir: &gio::File) -> Option<u64> {
    Some(native_path(dir)?.metadata().ok()?.dev())
}

fn record(ctx: &mut Context<'_>, journal: bool, step: Step) {
    if journal {
        ctx.outcome.journal.push(step);
    }
}

/// Fait avancer la progression de tout ce que contient un élément ignoré.
fn skip(ctx: &mut Context<'_>, source: &gio::File) {
    let mut stack = vec![source.clone()];
    while let Some(file) = stack.pop() {
        if ctx.cancel.is_cancelled() {
            return;
        }
        if let Ok(meta) = meta(&file, ctx.cancel) {
            ctx.progress.done_items += 1;
            ctx.progress.done_bytes += meta.size;
            if meta.is_dir() && ctx.progress.total_bytes > 0 {
                stack.extend(children(&file, ctx.cancel).unwrap_or_default());
            }
        }
    }
    ctx.tick();
}

fn ask(ctx: &mut Context<'_>, conflict: Conflict) -> Resolution {
    let both_dirs = conflict.source_is_dir && conflict.target_is_dir;
    let policy = if both_dirs { &ctx.dir_policy } else { &ctx.file_policy };
    if let Some(policy) = policy {
        return policy.clone();
    }
    ctx.observer.progress(&ctx.progress);
    let Answer { resolution, apply_to_all } = ctx.observer.conflict(&conflict);
    if apply_to_all && !matches!(resolution, Resolution::Rename(_) | Resolution::Cancel) {
        let policy = if both_dirs { &mut ctx.dir_policy } else { &mut ctx.file_policy };
        *policy = Some(resolution.clone());
    }
    resolution
}

/// Fusionne `source` dans le dossier existant `target`. Chaque enfant est journalisé.
fn merge(
    ctx: &mut Context<'_>,
    source: &gio::File,
    target: &gio::File,
    mode: Mode,
) -> Result<bool> {
    let mut complete = true;
    for child in children(source, ctx.cancel)? {
        check(ctx.cancel)?;
        match place(ctx, &child, target, mode, true) {
            Ok(done) => complete &= done,
            Err(error) => {
                complete = false;
                ctx.fail(&child, error)?;
            }
        }
    }
    if mode == Mode::Move && complete {
        // Échoue sans conséquence si un fichier est apparu entre-temps.
        if remove_empty_dir(source, ctx.cancel).is_ok() {
            record(ctx, true, Step::RemoveDir(source.clone()));
        }
    }
    ctx.item_done();
    Ok(complete)
}

pub(super) fn remove_empty_dir(dir: &gio::File, cancel: &gio::Cancellable) -> Result<()> {
    match native_path(dir) {
        Some(path) => Ok(fs::remove_dir(path)?),
        // GIO refuse lui aussi de supprimer un dossier qui n'est pas vide.
        None => Ok(dir.delete(Some(cancel))?),
    }
}

/// Libère le nom de `target`, que l'utilisateur a accepté de remplacer.
fn set_aside(ctx: &mut Context<'_>, target: &gio::File, journal: bool) -> Result<()> {
    if let Some(path) = native_path(target) {
        match trash::put(&path) {
            Ok(item) => {
                record(ctx, journal, Step::Trash(item));
                return Ok(());
            }
            Err(Error::TrashUnavailable(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let cancel = ctx.cancel;
    remove_quietly(target, cancel)
}

fn remove_quietly(target: &gio::File, cancel: &gio::Cancellable) -> Result<()> {
    if let Some(path) = native_path(target) {
        return Ok(fsutil::remove_tree(&path, &mut || true)?);
    }
    if meta(target, cancel)?.is_dir() {
        for child in children(target, cancel)? {
            remove_quietly(&child, cancel)?;
        }
    }
    Ok(target.delete(Some(cancel))?)
}

/// Copie un élément qui n'est pas un dossier. `replace` vaut `Some(journal)` si la cible existe
/// et doit être remplacée : elle n'est écartée qu'une fois la copie complète.
fn copy_file(
    ctx: &mut Context<'_>,
    source: &gio::File,
    target: &gio::File,
    info: &Meta,
    care: Care,
    replace: Option<bool>,
) -> Result<()> {
    if info.file_type == gio::FileType::Special {
        return Err(Error::msg("Les tubes, sockets et périphériques ne sont pas copiés"));
    }
    let (Some(from), Some(to)) = (native_path(source), native_path(target)) else {
        if let Some(journal) = replace {
            set_aside(ctx, target, journal)?;
        }
        return copy_remote(ctx, source, target);
    };

    let parent = to.parent().ok_or_else(|| Error::msg("Destination invalide"))?;
    let temp = parent.join(fsutil::temp_name(""));
    let result = (|| {
        if info.file_type == gio::FileType::SymbolicLink {
            std::os::unix::fs::symlink(fs::read_link(&from)?, &temp)?;
        } else {
            copy_regular(ctx, &from, &temp, care)?;
        }
        if let Some(journal) = replace {
            set_aside(ctx, target, journal)?;
        }
        fsutil::rename_noreplace(&temp, &to)?;
        // La source va disparaître : le nom définitif doit survivre à une coupure.
        if care.sync {
            fsutil::sync_dir(parent)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    } else {
        ctx.item_done();
    }
    result
}

fn copy_regular(ctx: &mut Context<'_>, from: &Path, temp: &Path, care: Care) -> Result<()> {
    let input = fsutil::open_regular(from)?;
    let output = fs::File::create_new(temp)?;
    let cancel = ctx.cancel;
    let copied = fsutil::copy_data(&input, &output, &mut |n| {
        ctx.progress.done_bytes += n;
        ctx.tick();
        !cancel.is_cancelled()
    });
    if copied.is_err() {
        check(cancel)?;
    }
    copied?;
    fsutil::copy_metadata(&input, &output, care.owner)?;
    if care.sync {
        output.sync_all()?;
    }
    Ok(())
}

fn copy_remote(ctx: &mut Context<'_>, source: &gio::File, target: &gio::File) -> Result<()> {
    let base = ctx.progress.done_bytes;
    let cancel = ctx.cancel;
    let copied = {
        let mut on_progress = |done: i64, _total: i64| {
            ctx.progress.done_bytes = base + done.max(0) as u64;
            ctx.tick();
        };
        source.copy(
            target,
            gio::FileCopyFlags::NOFOLLOW_SYMLINKS,
            Some(cancel),
            Some(&mut on_progress),
        )
    };
    if let Err(error) = copied {
        // Un fichier partiel ne doit pas passer pour une copie réussie. Un fichier déjà présent
        // n'est pas le nôtre.
        if !error.matches(gio::IOErrorEnum::Exists) {
            let _ = target.delete(gio::Cancellable::NONE);
        }
        return Err(error.into());
    }
    ctx.item_done();
    Ok(())
}

/// Copie un dossier vers un nom libre. Renvoie `false` si une partie du contenu manque.
fn copy_dir(
    ctx: &mut Context<'_>,
    source: &gio::File,
    target: &gio::File,
    care: Care,
    journal: bool,
) -> Result<bool> {
    match native_path(target) {
        // Droits complets le temps de la copie ; ceux de la source sont reportés à la fin.
        Some(path) => fs::DirBuilder::new().mode(0o700).create(path)?,
        None => target.make_directory(Some(ctx.cancel))?,
    }
    record(ctx, journal, Step::Create(target.clone()));

    let mut complete = true;
    for child in children(source, ctx.cancel)? {
        check(ctx.cancel)?;
        ctx.start(&child);
        let copied = (|| {
            let info = meta(&child, ctx.cancel)?;
            let name = child.basename().ok_or_else(|| Error::msg("Nom illisible"))?;
            let target = target.child(name);
            if info.is_dir() {
                copy_dir(ctx, &child, &target, care, false)
            } else {
                copy_file(ctx, &child, &target, &info, care, None).map(|()| true)
            }
        })();
        match copied {
            Ok(done) => complete &= done,
            Err(error) => {
                complete = false;
                ctx.fail(&child, error)?;
            }
        }
    }
    if let (Some(from), Some(to)) = (native_path(source), native_path(target)) {
        fsutil::copy_metadata(&fs::File::open(from)?, &fs::File::open(to)?, care.owner)?;
    }
    ctx.item_done();
    Ok(complete)
}

/// Déplacement entre volumes : copie complète, synchronisation, puis suppression de la source.
fn move_across(
    ctx: &mut Context<'_>,
    source: &gio::File,
    target: &gio::File,
    info: &Meta,
    replace: Option<bool>,
    journal: bool,
) -> Result<bool> {
    if info.is_dir() {
        let mark = ctx.outcome.journal.len();
        if !copy_dir(ctx, source, target, MOVE_TREE, journal)? {
            // La source reste intacte ; ce qui a été copié reste annulable.
            return Ok(false);
        }
        if let Some(path) = native_path(target) {
            rustix::fs::syncfs(fs::File::open(path)?)?;
        }
        ctx.outcome.journal.truncate(mark);
    } else {
        copy_file(ctx, source, target, info, MOVE_FILE, replace)?;
    }
    check(ctx.cancel).inspect_err(|_| {
        // Annulé entre copie et suppression : les deux exemplaires existent.
        if journal {
            ctx.outcome.journal.push(Step::Create(target.clone()));
        }
    })?;
    if let Err(error) = remove_quietly(source, ctx.cancel) {
        record(ctx, journal, Step::Create(target.clone()));
        return Err(Error::msg(format!(
            "Copié, mais l'original n'a pas pu être supprimé : {error}"
        )));
    }
    record(ctx, journal, Step::Move { from: source.clone(), to: target.clone() });
    Ok(true)
}

/// Tente un renommage. `Ok(false)` : volumes différents, il faut copier.
fn try_rename(source: &gio::File, target: &gio::File, cancel: &gio::Cancellable) -> Result<bool> {
    if let (Some(from), Some(to)) = (native_path(source), native_path(target)) {
        return match fsutil::rename_noreplace(&from, &to) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => Ok(false),
            Err(e) => Err(e.into()),
        };
    }
    let flags = gio::FileCopyFlags::NO_FALLBACK_FOR_MOVE | gio::FileCopyFlags::NOFOLLOW_SYMLINKS;
    match source.move_(target, flags, Some(cancel), None) {
        Ok(()) => Ok(true),
        Err(e)
            if e.matches(gio::IOErrorEnum::NotSupported)
                || e.matches(gio::IOErrorEnum::WouldRecurse) =>
        {
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

/// Renomme sur place, sans copie de secours.
pub(super) fn rename_file(
    from: &gio::File,
    to: &gio::File,
    cancel: &gio::Cancellable,
) -> Result<()> {
    if native_path(from).is_some() {
        return if try_rename(from, to, cancel)? {
            Ok(())
        } else {
            Err(Error::msg("Renommage impossible entre deux volumes"))
        };
    }
    // Les protocoles distants (MTP, SMB) renomment par nom affiché.
    from.set_display_name(&display_name(to), Some(cancel))?;
    Ok(())
}

/// Déplace `from` vers l'emplacement exact `to`, en recréant ses dossiers parents.
pub(super) fn relocate(ctx: &mut Context<'_>, from: &gio::File, to: &gio::File) -> Result<()> {
    if exists(to) {
        return Err(Error::msg(format!(
            "« {} » existe déjà à son ancien emplacement",
            display_name(to)
        )));
    }
    if let Some(parent) = to.parent()
        && !exists(&parent)
    {
        parent.make_directory_with_parents(Some(ctx.cancel))?;
    }
    if try_rename(from, to, ctx.cancel)? {
        return Ok(());
    }
    let info = meta(from, ctx.cancel)?;
    if move_across(ctx, from, to, &info, None, false)? {
        Ok(())
    } else {
        Err(Error::msg("Déplacement incomplet, l'original est conservé"))
    }
}

pub(super) fn delete_tree(ctx: &mut Context<'_>, file: &gio::File) -> Result<()> {
    let cancel = ctx.cancel;
    if let Some(path) = native_path(file) {
        let removed = fsutil::remove_tree(&path, &mut || {
            ctx.item_done();
            !cancel.is_cancelled()
        });
        if removed.is_err() {
            check(cancel)?;
        }
        return Ok(removed?);
    }
    check(cancel)?;
    if meta(file, cancel)?.is_dir() {
        for child in children(file, cancel)? {
            delete_tree(ctx, &child)?;
        }
    }
    file.delete(Some(cancel))?;
    ctx.item_done();
    Ok(())
}

pub(super) fn set_mode(file: &gio::File, mode: u32) -> Result<()> {
    match native_path(file) {
        Some(path) => Ok(fs::set_permissions(path, fs::Permissions::from_mode(mode))?),
        None => Ok(file.set_attribute_uint32(
            "unix::mode",
            mode,
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )?),
    }
}

pub(super) fn chmod_tree(
    ctx: &mut Context<'_>,
    file: &gio::File,
    mask: u32,
    bits: u32,
    recursive: bool,
    top: bool,
) -> Result<()> {
    check(ctx.cancel)?;
    let path = native_path(file)
        .ok_or_else(|| Error::msg("Permissions non modifiables sur cet emplacement"))?;
    // L'élément choisi peut être un lien ; à l'intérieur, on ne sort jamais de l'arborescence.
    let meta = if top { path.metadata()? } else { path.symlink_metadata()? };
    if meta.is_symlink() {
        return Ok(());
    }
    let old = meta.mode() & 0o7777;
    let mut bits = bits;
    if !top && !meta.is_dir() && old & 0o111 == 0 {
        bits &= !0o111;
    }
    let new = (old & !mask) | (bits & mask);
    // Ajouter des droits avant de descendre, en retirer après : sinon le contenu devient
    // inaccessible en cours de route.
    let before = new & !old != 0;
    let apply = |ctx: &mut Context<'_>| -> Result<()> {
        if new != old {
            set_mode(file, new)?;
            ctx.outcome.journal.push(Step::Chmod { file: file.clone(), old, new });
        }
        Ok(())
    };
    if before {
        apply(ctx)?;
    }
    if recursive && meta.is_dir() {
        for child in children(file, ctx.cancel)? {
            if let Err(error) = chmod_tree(ctx, &child, mask, bits, true, false) {
                ctx.fail(&child, error)?;
            }
        }
    }
    if !before {
        apply(ctx)?;
    }
    ctx.item_done();
    Ok(())
}
