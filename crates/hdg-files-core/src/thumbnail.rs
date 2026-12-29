//! Vignettes FreeDesktop, partagées avec les autres applications (`~/.cache/thumbnails`).
//!
//! Les images courantes sont décodées en Rust, dans le processus : aucun décodeur C n'est exposé
//! à un fichier piégé. Un PDF est dessiné par [`pdf`], dans un processus à part. Les autres types passent par les programmes de `/usr/share/thumbnailers`,
//! enfermés dans `bwrap` sans réseau ni accès au dossier personnel.

use std::fs;
use std::io::{BufReader, Cursor, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage};
use md5::{Digest, Md5};

use crate::entry::is_one_of;
use crate::error::{Error, Result};
use crate::{fsutil, pdf};

const EXTERNAL_TIMEOUT: Duration = Duration::from_secs(20);
/// Mémoire maximale pour décoder une image : une photo de 100 Mpx passe, une bombe non.
const MAX_ALLOC: u64 = 512 * 1024 * 1024;
const SOFTWARE: &str = "hdg-files";
const NATIVE_TYPES: [&str; 9] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/tiff",
    "image/vnd.microsoft.icon",
    "image/x-icon",
    "image/qoi",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Size {
    Large,
    XLarge,
}

impl Size {
    pub fn pixels(self) -> u32 {
        match self {
            Self::Large => 256,
            Self::XLarge => 512,
        }
    }

    fn dir(self) -> &'static str {
        match self {
            Self::Large => "large",
            Self::XLarge => "x-large",
        }
    }
}

/// Le type a-t-il une chance d'avoir une vignette ?
pub fn supported(content_type: &str) -> bool {
    is_one_of(content_type, &NATIVE_TYPES)
        || pdf::is_pdf(content_type)
        || external_for(content_type).is_some()
}

/// Lit la vignette en cache si elle est à jour, sinon la crée et l'enregistre.
///
/// `cache` est le dossier des vignettes. Une image déjà petite est renvoyée sans être mise en cache.
pub fn load(
    cache: &Path,
    path: &Path,
    uri: &str,
    modified: i64,
    content_type: &str,
    size: Size,
) -> Result<RgbaImage> {
    // Une vignette de vignette remplirait le cache de copies d'elle-même.
    if path.starts_with(cache) {
        return decode(path, size.pixels());
    }
    let name = format!("{}.png", hex(&Md5::digest(uri.as_bytes())));
    let cached = cache.join(size.dir()).join(&name);
    if let Some(image) = read_cached(&cached, modified) {
        return Ok(image);
    }
    let failed = cache.join("fail/hdg-files").join(&name);
    if read_cached(&failed, modified).is_some() {
        return Err(Error::msg("Vignette impossible"));
    }
    let created = if is_one_of(content_type, &NATIVE_TYPES) {
        decode(path, size.pixels())
    } else if pdf::is_pdf(content_type) {
        pdf::Document::open(path).and_then(|mut document| document.thumbnail(size.pixels()))
    } else {
        match external_for(content_type) {
            Some(program) => program.run(path, uri, size.pixels()),
            None => return Err(Error::msg("Type sans vignette")),
        }
    };
    match created {
        Ok(image) => {
            // Le cache est un confort : un disque plein ne doit pas empêcher l'affichage.
            if let Err(error) = write_cached(&cached, &image, uri, modified) {
                tracing::debug!(%error, "vignette non enregistrée");
            }
            Ok(image)
        }
        Err(error) => {
            // Un fichier illisible en ce moment (droits, disparition) pourra l'être plus tard.
            if path.canonicalize().is_ok_and(|p| fsutil::open_regular(&p).is_ok()) {
                let _ = write_cached(&failed, &RgbaImage::new(1, 1), uri, modified);
            }
            Err(error)
        }
    }
}

/// Comme [`load`], mais renvoie un fichier PNG écrit par ce programme, que l'interface peut lire
/// sans exposer son décodeur à une image venue d'ailleurs.
///
/// `spare` reçoit ce que le cache commun ne peut pas prendre : disque plein, dossier en lecture
/// seule, vignette d'une vignette.
pub fn file(
    cache: &Path,
    spare: &Path,
    path: &Path,
    uri: &str,
    modified: i64,
    content_type: &str,
    size: Size,
) -> Result<PathBuf> {
    let name = format!("{}.png", hex(&Md5::digest(uri.as_bytes())));
    let cached = cache.join(size.dir()).join(&name);
    let shared = !path.starts_with(cache);
    if shared && is_ours(&cached, modified) {
        return Ok(cached);
    }
    let image = load(cache, path, uri, modified, content_type, size)?;
    // Une vignette d'une autre application est réécrite par nos soins, avec le même contenu.
    if shared
        && (is_ours(&cached, modified) || write_cached(&cached, &image, uri, modified).is_ok())
    {
        return Ok(cached);
    }
    let spare = spare.join(size.dir()).join(name);
    write_cached(&spare, &image, uri, modified)?;
    Ok(spare)
}

/// La vignette est-elle à jour et écrite par ce programme ? Seul l'en-tête est lu.
fn is_ours(path: &Path, modified: i64) -> bool {
    let Ok(file) = fs::File::open(path) else { return false };
    let Ok(reader) = png::Decoder::new(BufReader::new(file)).read_info() else { return false };
    let info = reader.info();
    let has = |key: &str, value: &str| {
        info.uncompressed_latin1_text.iter().any(|t| t.keyword == key && t.text == value)
    };
    info.width <= 1024
        && info.height <= 1024
        && has("Software", SOFTWARE)
        && has("Thumb::MTime", &modified.to_string())
}

pub fn cache_dir() -> PathBuf {
    glib::user_cache_dir().join("thumbnails")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Décode une image, orientation EXIF comprise, réduite pour tenir dans `max` pixels.
pub fn decode(path: &Path, max: u32) -> Result<RgbaImage> {
    let file = fsutil::open_regular(&path.canonicalize()?)?;
    decode_reader(BufReader::new(file), max)
}

fn decode_reader(reader: impl std::io::BufRead + std::io::Seek, max: u32) -> Result<RgbaImage> {
    let failed = |e: image::ImageError| Error::msg(e.to_string());
    let mut reader = ImageReader::new(reader).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    limits.max_image_width = Some(65_535);
    limits.max_image_height = Some(65_535);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(failed)?;
    let orientation = decoder.orientation().map_err(failed)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(failed)?;
    if image.width() > max || image.height() > max {
        image = image.thumbnail(max, max);
    }
    image.apply_orientation(orientation);
    Ok(image.into_rgba8())
}

/// Lit une vignette dont la date enregistrée correspond au fichier.
fn read_cached(path: &Path, modified: i64) -> Option<RgbaImage> {
    let file = fs::File::open(path).ok()?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    if width > 1024 || height > 1024 {
        return None;
    }
    let recorded = info
        .uncompressed_latin1_text
        .iter()
        .find(|t| t.keyword == "Thumb::MTime")
        .and_then(|t| t.text.split('.').next()?.parse::<i64>().ok())?;
    if recorded != modified {
        return None;
    }
    let mut data = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut data).ok()?;
    data.truncate(frame.buffer_size());
    let rgba = match frame.color_type {
        png::ColorType::Rgba => data,
        png::ColorType::Rgb => {
            data.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect()
        }
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => {
            data.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect()
        }
        png::ColorType::Indexed => return None,
    };
    RgbaImage::from_raw(width, height, rgba)
}

fn write_cached(path: &Path, image: &RgbaImage, uri: &str, modified: i64) -> Result<()> {
    let dir = path.parent().ok_or_else(|| Error::msg("Chemin invalide"))?;
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(Cursor::new(&mut data), image.width(), image.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let failed = |e: png::EncodingError| Error::msg(e.to_string());
    encoder.add_text_chunk("Thumb::URI".into(), uri.into()).map_err(failed)?;
    encoder.add_text_chunk("Thumb::MTime".into(), modified.to_string()).map_err(failed)?;
    encoder.add_text_chunk("Software".into(), SOFTWARE.into()).map_err(failed)?;
    let mut writer = encoder.write_header().map_err(failed)?;
    writer.write_image_data(image.as_raw()).map_err(failed)?;
    writer.finish().map_err(failed)?;

    let temp = dir.join(fsutil::temp_name(""));
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)
        .and_then(|mut f| f.write_all(&data))
        .and_then(|()| fs::rename(&temp, path));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    Ok(written?)
}

/// Un générateur déclaré par un fichier `.thumbnailer`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct External {
    exec: Vec<String>,
    types: Vec<String>,
}

fn externals() -> &'static [External] {
    static LIST: OnceLock<Vec<External>> = OnceLock::new();
    LIST.get_or_init(|| {
        // Sans bac à sable, on préfère une icône à l'exécution d'un décodeur sur un fichier inconnu.
        if glib::find_program_in_path("bwrap").is_none() {
            return Vec::new();
        }
        let Ok(entries) = fs::read_dir("/usr/share/thumbnailers") else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "thumbnailer"))
            .filter_map(|e| parse_thumbnailer(&fs::read_to_string(e.path()).ok()?))
            .filter(|t| glib::find_program_in_path(&t.exec[0]).is_some())
            .collect()
    })
}

fn external_for(content_type: &str) -> Option<&'static External> {
    externals().iter().find(|t| t.types.iter().any(|x| x == content_type))
}

fn parse_thumbnailer(text: &str) -> Option<External> {
    let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
    let exec: Vec<String> = glib::shell_parse_argv(value("Exec")?)
        .ok()?
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let types = value("MimeType")?.split(';').filter(|t| !t.is_empty()).map(Into::into).collect();
    (!exec.is_empty()).then_some(External { exec, types })
}

impl External {
    fn run(&self, path: &Path, uri: &str, size: u32) -> Result<RgbaImage> {
        let path = path.canonicalize()?;
        let dir = std::env::temp_dir().join(fsutil::temp_name(""));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let result = self.run_in(&path, uri, size, &dir);
        let _ = fsutil::remove_tree(&dir, &mut || true);
        result
    }

    fn run_in(&self, path: &Path, uri: &str, size: u32, dir: &Path) -> Result<RgbaImage> {
        let output = Path::new("/tmp/vignette/sortie.png");
        let mut command = Command::new("bwrap");
        command.args([
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/bin",
            "/bin",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--ro-bind-try",
            "/etc/ld.so.cache",
            "/etc/ld.so.cache",
            "--ro-bind-try",
            "/etc/fonts",
            "/etc/fonts",
            "--ro-bind-try",
            "/etc/alternatives",
            "/etc/alternatives",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--setenv",
            "HOME",
            "/tmp",
            "--unshare-all",
            "--new-session",
            "--die-with-parent",
        ]);
        command.arg("--ro-bind").arg(path).arg(path);
        command.arg("--bind").arg(dir).arg("/tmp/vignette").arg("--");
        for arg in &self.exec {
            match arg.as_str() {
                "%i" => command.arg(path),
                "%o" => command.arg(output),
                _ => command.arg(
                    arg.replace("%s", &size.to_string())
                        .replace("%u", uri)
                        .replace("%i", &path.to_string_lossy())
                        .replace("%o", &output.to_string_lossy())
                        .replace("%%", "%"),
                ),
            };
        }
        let mut child =
            command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() > EXTERNAL_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::msg("Le générateur de vignettes ne répond pas"));
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        if !status.success() {
            return Err(Error::msg("Le générateur de vignettes a échoué"));
        }
        // La sortie vient d'un programme qui a lu un fichier non fiable : mêmes limites.
        decode(&dir.join("sortie.png"), size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(dir: &Path) -> PathBuf {
        let path = dir.join("image.png");
        RgbaImage::from_pixel(800, 400, image::Rgba([200, 10, 10, 255])).save(&path).unwrap();
        path
    }

    #[test]
    fn creates_then_reuses_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("cache");
        let path = sample(tmp.path());
        let get =
            |modified| load(&cache, &path, "file:///image.png", modified, "image/png", Size::Large);
        assert_eq!(get(5).unwrap().dimensions(), (256, 128));

        // La source disparaît : seule une vignette à jour peut répondre.
        fs::remove_file(&path).unwrap();
        assert_eq!(get(5).unwrap().dimensions(), (256, 128));
        assert!(get(6).is_err(), "une date différente invalide le cache");
    }

    #[test]
    fn interface_only_reads_our_files() {
        let tmp = tempfile::tempdir().unwrap();
        let (cache, spare) = (tmp.path().join("cache"), tmp.path().join("prive"));
        let path = sample(tmp.path());
        let uri = "file:///image.png";
        let get = || file(&cache, &spare, &path, uri, 5, "image/png", Size::Large).unwrap();
        let shared = get();
        assert!(shared.starts_with(&cache) && is_ours(&shared, 5) && !is_ours(&shared, 6));

        // Une autre application remplace la vignette : elle est réécrite avant d'être montrée.
        let mut encoder = png::Encoder::new(fs::File::create(&shared).unwrap(), 1, 1);
        encoder.add_text_chunk("Thumb::MTime".into(), "5".into()).unwrap();
        encoder.write_header().unwrap().write_image_data(&[7]).unwrap();
        assert!(!is_ours(&shared, 5));
        assert_eq!(get(), shared);
        assert!(is_ours(&shared, 5));

        // Une vignette de vignette ne va pas dans le cache commun.
        let nested = file(&cache, &spare, &shared, "file:///v", 5, "image/png", Size::Large);
        assert!(nested.unwrap().starts_with(&spare));
    }

    #[test]
    fn cache_name_follows_the_specification() {
        // Exemple donné par la norme FreeDesktop.
        assert_eq!(
            hex(&Md5::digest(b"file:///home/jens/photos/me.png")),
            "c6ee772d9e49320e97ec29a7eb5b1697"
        );
    }

    #[test]
    fn corrupt_image_fails_once() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("faux.png");
        fs::write(&path, "pas une image").unwrap();
        let cache = tmp.path().join("cache");
        let get = || load(&cache, &path, "file:///faux.png", 1, "image/png", Size::Large);
        assert!(get().is_err());
        assert_eq!(get().unwrap_err(), Error::msg("Vignette impossible"));
    }

    #[test]
    fn parses_thumbnailer_files() {
        let parsed = parse_thumbnailer(
            "[Thumbnailer Entry]\nTryExec=ffmpegthumbnailer\nExec=ffmpegthumbnailer -i %i -o %o -s %s -f\nMimeType=video/mp4;video/webm;\n",
        )
        .unwrap();
        assert_eq!(parsed.exec.len(), 8);
        assert_eq!(parsed.types, ["video/mp4", "video/webm"]);
    }
}
