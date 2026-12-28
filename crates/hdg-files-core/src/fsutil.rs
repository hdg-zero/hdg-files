//! Primitives locales : renommage sans écrasement, copie de données, suppression sûre.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, RenameFlags, SeekFrom, Timestamps, XattrFlags};
use rustix::io::Errno;

/// Taille des morceaux copiés : assez grande pour le débit, assez petite pour annuler vite.
const CHUNK: usize = 4 * 1024 * 1024;

/// Nom temporaire caché, dans le même dossier que la destination.
///
/// `suffix` conserve l'extension quand un outil externe s'en sert pour choisir un format.
pub fn temp_name(suffix: &str) -> OsString {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!(".hdg-files-{}-{n}-{nanos:08x}.part{suffix}", std::process::id()).into()
}

/// Renomme sans jamais remplacer une destination existante.
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    match rustix::fs::renameat_with(
        rustix::fs::CWD,
        from,
        rustix::fs::CWD,
        to,
        RenameFlags::NOREPLACE,
    ) {
        // Systèmes de fichiers sans RENAME_NOREPLACE (certains FUSE et NFS).
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {
            if to.symlink_metadata().is_ok() {
                Err(io::ErrorKind::AlreadyExists.into())
            } else {
                std::fs::rename(from, to)
            }
        }
        other => Ok(other?),
    }
}

/// Écrit un petit fichier de façon atomique : jamais de contenu tronqué après une coupure.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    // Un fichier de configuration est souvent un lien vers un dépôt de dotfiles : on le suit.
    let path = &path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(temp_name(""));
    let result = (|| {
        let mut file = File::create_new(&temp)?;
        if let Ok(meta) = path.metadata() {
            file.set_permissions(meta.permissions())?;
        }
        file.write_all(data)?;
        file.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Copie les données de `src` vers `dst`, au plus près du noyau.
///
/// Ordre : reflink (instantané sur btrfs et XFS), `copy_file_range` en sautant les trous des
/// fichiers creux, puis lecture et écriture. `progress` reçoit les octets copiés et renvoie
/// `false` pour annuler (erreur `Interrupted`).
pub fn copy_data(src: &File, dst: &File, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    let len = src.metadata()?.len();
    if len > 0 && rustix::fs::ioctl_ficlone(dst, src).is_ok() {
        progress(len);
        return Ok(());
    }

    let mut buffer = Vec::new();
    let mut offset = 0u64;
    while offset < len {
        // Sans prise en charge de SEEK_DATA, tout le reste du fichier compte comme des données.
        let start = match rustix::fs::seek(src, SeekFrom::Data(offset)) {
            Ok(pos) => pos,
            Err(Errno::NXIO) => len,
            Err(_) => offset,
        }
        .min(len);
        if start > offset && !progress(start - offset) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if start == len {
            break;
        }
        let end = rustix::fs::seek(src, SeekFrom::Hole(start)).unwrap_or(len).clamp(start, len);
        let end = if end == start { len } else { end };
        copy_extent(src, dst, start, end, &mut buffer, progress)?;
        offset = end;
    }
    // Restitue un trou final, et la bonne taille si le fichier a rétréci pendant la copie.
    if len > 0 {
        dst.set_len(len)?;
    } else {
        // /proc et /sys annoncent une taille nulle : seule la lecture dit la vérité.
        copy_stream(src, dst, progress)?;
    }
    Ok(())
}

fn copy_extent(
    src: &File,
    dst: &File,
    start: u64,
    end: u64,
    buffer: &mut Vec<u8>,
    progress: &mut dyn FnMut(u64) -> bool,
) -> io::Result<()> {
    let (mut from, mut to) = (start, start);
    let mut in_kernel = true;
    while from < end {
        let want = usize::try_from(end - from).unwrap_or(CHUNK).min(CHUNK);
        let copied = if in_kernel {
            match rustix::fs::copy_file_range(src, Some(&mut from), dst, Some(&mut to), want) {
                Ok(n) => n,
                Err(Errno::INTR) => continue,
                Err(Errno::NOSPC) => return Err(Errno::NOSPC.into()),
                Err(_) => {
                    in_kernel = false;
                    continue;
                }
            }
        } else {
            buffer.resize(CHUNK, 0);
            let n = match rustix::io::pread(src, &mut buffer[..want], from) {
                Err(Errno::INTR) => continue,
                other => other?,
            };
            let mut written = 0;
            while written < n {
                match rustix::io::pwrite(dst, &buffer[written..n], to + written as u64) {
                    Err(Errno::INTR) => {}
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    other => written += other?,
                }
            }
            from += n as u64;
            to += n as u64;
            n
        };
        if copied == 0 {
            // copy_file_range renvoie 0 sur certains pseudo-fichiers : on vérifie par lecture.
            if in_kernel {
                in_kernel = false;
                continue;
            }
            break;
        }
        if !progress(copied as u64) {
            return Err(io::ErrorKind::Interrupted.into());
        }
    }
    Ok(())
}

fn copy_stream(
    mut src: &File,
    mut dst: &File,
    progress: &mut dyn FnMut(u64) -> bool,
) -> io::Result<()> {
    let mut buffer = vec![0; 128 * 1024];
    loop {
        match src.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                dst.write_all(&buffer[..n])?;
                if !progress(n as u64) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// Reporte attributs étendus, dates et permissions. Les permissions sont la seule étape
/// obligatoire : un volume FAT ne connaît ni propriétaire ni attribut étendu.
pub fn copy_metadata(src: &File, dst: &File, keep_owner: bool) -> io::Result<()> {
    let meta = src.metadata()?;
    copy_xattrs(src, dst);
    let mut mode = meta.mode() & 0o777;
    if keep_owner {
        let owner = (rustix::fs::Uid::from_raw(meta.uid()), rustix::fs::Gid::from_raw(meta.gid()));
        // Les bits setuid et setgid n'ont de sens que si le propriétaire est conservé.
        if rustix::fs::fchown(dst, Some(owner.0), Some(owner.1)).is_ok() {
            mode = meta.mode() & 0o7777;
        }
    }
    if let Err(err) = rustix::fs::fchmod(dst, Mode::from_raw_mode(mode))
        && !matches!(err, Errno::PERM | Errno::NOTSUP | Errno::NOSYS)
    {
        return Err(err.into());
    }
    let _ = rustix::fs::futimens(
        dst,
        &Timestamps {
            last_access: rustix::fs::Timespec {
                tv_sec: meta.atime(),
                tv_nsec: meta.atime_nsec() as _,
            },
            last_modification: rustix::fs::Timespec {
                tv_sec: meta.mtime(),
                tv_nsec: meta.mtime_nsec() as _,
            },
        },
    );
    Ok(())
}

fn copy_xattrs(src: &File, dst: &File) {
    // La plupart des fichiers n'en ont aucun : un petit tampon évite d'en réserver un grand.
    let mut names = [0u8; 1024];
    let mut large = Vec::new();
    let names = match rustix::fs::flistxattr(src, &mut names[..]) {
        Ok(len) => &names[..len],
        Err(Errno::RANGE) => {
            large.resize(64 * 1024, 0);
            match rustix::fs::flistxattr(src, &mut large[..]) {
                Ok(len) => &large[..len],
                Err(_) => return,
            }
        }
        Err(_) => return,
    };
    if names.is_empty() {
        return;
    }
    let mut value = vec![0u8; 64 * 1024];
    for name in names.split(|b| *b == 0) {
        let user = name.starts_with(b"user.") || name.starts_with(b"system.posix_acl_");
        if !user {
            continue;
        }
        let name = OsStr::from_bytes(name);
        if let Ok(n) = rustix::fs::fgetxattr(src, name, &mut value[..]) {
            let _ = rustix::fs::fsetxattr(dst, name, &value[..n], XattrFlags::empty());
        }
    }
}

/// Ouvre un fichier ordinaire en lecture, sans suivre de lien ni bloquer sur un tube.
pub fn open_regular(path: &Path) -> io::Result<File> {
    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let file = File::from(fd);
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::other("Ce n'est pas un fichier ordinaire"))
    }
}

/// Supprime `path` et tout son contenu sans jamais suivre un lien symbolique.
///
/// Le parcours se fait par descripteurs (`openat`, `unlinkat`) : remplacer un dossier par un
/// lien pendant la suppression ne peut pas la faire sortir de l'arborescence.
/// `step` est appelé après chaque élément et renvoie `false` pour annuler.
pub fn remove_tree(path: &Path, step: &mut dyn FnMut() -> bool) -> io::Result<()> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let dir = rustix::fs::open(
        parent,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    remove_at(dir.as_fd(), name, step)
}

fn remove_at(
    parent: BorrowedFd<'_>,
    name: &OsStr,
    step: &mut dyn FnMut() -> bool,
) -> io::Result<()> {
    let stat = rustix::fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        rustix::fs::unlinkat(parent, name, AtFlags::empty())?;
    } else {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        // Un dossier verrouillé dont on est propriétaire reste supprimable, comme à la corbeille.
        if stat.st_mode & 0o700 != 0o700 {
            let _ = rustix::fs::chmodat(
                parent,
                name,
                Mode::from_raw_mode((stat.st_mode & 0o7777) | 0o700),
                AtFlags::empty(),
            );
        }
        let dir = rustix::fs::openat(parent, name, flags, Mode::empty())?;
        let names: Vec<OsString> = rustix::fs::Dir::read_from(&dir)?
            .filter_map(Result::ok)
            .map(|e| OsString::from_vec(e.file_name().to_bytes().to_vec()))
            .filter(|n| n != "." && n != "..")
            .collect();
        for child in names {
            remove_at(dir.as_fd(), &child, step)?;
        }
        rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR)?;
    }
    if step() { Ok(()) } else { Err(io::ErrorKind::Interrupted.into()) }
}

/// Écrit sur le disque les noms contenus dans `dir`. Sans cela, un fichier synchronisé peut
/// retrouver son nom temporaire après une coupure.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    match File::open(dir)?.sync_all() {
        // Certains systèmes de fichiers réseau ne savent pas synchroniser un dossier.
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => Ok(()),
        other => other,
    }
}

/// Octets libres pour l'utilisateur sur le volume de `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    let stat = rustix::fs::statvfs(path).ok()?;
    Some(stat.f_bavail * stat.f_frsize)
}

/// `path` est-il sur un volume que l'on peut interroger sans réveiller un réseau ? Un automontage
/// en attente, un partage ou un système FUSE répond non. Ne touche pas au volume.
pub fn is_on_local_disk(path: &Path) -> bool {
    on_local_disk(&mounts(), path)
}

fn on_local_disk(mounts: &[Mount], path: &Path) -> bool {
    // À chemin égal, le dernier montage recouvre les autres.
    let mount = mounts
        .iter()
        .filter(|m| path.starts_with(&m.path))
        .max_by_key(|m| m.path.as_os_str().len());
    mount.is_some_and(|m| {
        !matches!(m.fs_type.as_str(), "autofs" | "cifs" | "smb3" | "nfs" | "nfs4" | "ceph" | "9p")
            && !m.fs_type.starts_with("fuse")
    })
}

/// Point de montage contenant `path`, d'après `/proc/self/mountinfo`.
pub fn mount_point(path: &Path) -> Option<PathBuf> {
    mounts()
        .into_iter()
        .map(|m| m.path)
        .filter(|m| path.starts_with(m))
        .max_by_key(|m| m.as_os_str().len())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub path: PathBuf,
    pub fs_type: String,
}

pub fn mounts() -> Vec<Mount> {
    std::fs::read("/proc/self/mountinfo").map(|data| parse_mountinfo(&data)).unwrap_or_default()
}

fn parse_mountinfo(data: &[u8]) -> Vec<Mount> {
    data.split(|b| *b == b'\n')
        .filter_map(|line| {
            let mut fields = line.split(|b| *b == b' ');
            let path = unescape_octal(fields.nth(4)?);
            let fs_type = fields.skip_while(|f| *f != b"-").nth(1)?;
            Some(Mount {
                path: PathBuf::from(OsString::from_vec(path)),
                fs_type: String::from_utf8_lossy(fs_type).into_owned(),
            })
        })
        .collect()
}

/// mountinfo code espaces, tabulations et retours en octal : `\040`.
fn unescape_octal(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut i = 0;
    while i < field.len() {
        let code = field.get(i + 1..i + 4).filter(|_| field[i] == b'\\');
        let value = code
            .and_then(|c| std::str::from_utf8(c).ok())
            .and_then(|c| u8::from_str_radix(c, 8).ok());
        if let Some(byte) = value {
            out.push(byte);
            i += 4;
        } else {
            out.push(field[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn network_volumes_are_not_local() {
        let mount = |path: &str, fs: &str| Mount { path: path.into(), fs_type: fs.into() };
        let mounts = [
            mount("/", "btrfs"),
            mount("/mnt/medias", "autofs"),
            mount("/mnt/nas", "autofs"),
            mount("/mnt/nas", "cifs"),
            mount("/mnt/usb", "fuseblk"),
        ];
        let local = |path: &str| on_local_disk(&mounts, Path::new(path));
        assert!(local("/home/a"));
        assert!(local("/mnt/medias2"));
        for path in ["/mnt/medias/films", "/mnt/nas", "/mnt/usb/x"] {
            assert!(!local(path), "{path}");
        }
    }

    #[test]
    fn rename_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let err = rename_noreplace(&a, &b).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b");
    }

    #[test]
    fn copy_keeps_content_and_holes() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let file = File::create(&src).unwrap();
        file.set_len(64 * 1024 * 1024).unwrap();
        rustix::io::pwrite(&file, b"milieu", 32 * 1024 * 1024).unwrap();
        let dst = File::create_new(tmp.path().join("dst")).unwrap();
        let mut total = 0;
        copy_data(&open_regular(&src).unwrap(), &dst, &mut |n| {
            total += n;
            true
        })
        .unwrap();
        let meta = dst.metadata().unwrap();
        assert_eq!((meta.len(), total), (64 * 1024 * 1024, 64 * 1024 * 1024));
        assert!(meta.blocks() * 512 < 1024 * 1024, "les trous sont conservés");
        assert_eq!(std::fs::read(&src).unwrap(), std::fs::read(tmp.path().join("dst")).unwrap());
    }

    #[test]
    fn copy_reads_pseudo_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dst = File::create_new(tmp.path().join("dst")).unwrap();
        let src = open_regular(Path::new("/proc/self/status")).unwrap();
        copy_data(&src, &dst, &mut |_| true).unwrap();
        assert!(dst.metadata().unwrap().len() > 100);
    }

    #[test]
    fn remove_tree_does_not_follow_links() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("dehors");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("précieux"), "x").unwrap();
        let tree = tmp.path().join("arbre");
        std::fs::create_dir_all(tree.join("a/b")).unwrap();
        symlink(&outside, tree.join("a/lien")).unwrap();
        std::fs::set_permissions(tree.join("a/b"), PermissionsExt::from_mode(0o000)).unwrap();
        remove_tree(&tree, &mut || true).unwrap();
        assert!(!tree.exists());
        assert!(outside.join("précieux").exists());
    }

    #[test]
    fn mountinfo_parsing() {
        let data =
            b"36 35 98:0 / /run/media/a\\040b rw,noatime shared:1 - ext4 /dev/sda1 rw\nbad\n";
        assert_eq!(
            parse_mountinfo(data),
            [Mount { path: "/run/media/a b".into(), fs_type: "ext4".into() }]
        );
    }

    #[test]
    fn write_atomic_follows_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("dotfiles.toml");
        std::fs::write(&real, "ancien").unwrap();
        let link = tmp.path().join("config.toml");
        symlink(&real, &link).unwrap();
        write_atomic(&link, b"nouveau").unwrap();
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "nouveau");
    }
}
