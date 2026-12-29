//! Pages d'un PDF, dessinées en Rust par `hayro` dans un processus à part.
//!
//! Un PDF est un fichier non fiable et complexe. Le processus qui le lit est le programme
//! lui-même, relancé avec [`WORKER`] : sa mémoire est bornée et, le document une fois lu, il ne
//! peut plus ouvrir ni écrire de fichier. S'il échoue ou tarde, il est arrêté, et relancé pour la
//! page suivante.
//!
//! Échanges : une ligne « ok » suivie des dimensions des pages, ou la raison d'un refus. Puis, pour
//! chaque demande « page largeur », une ligne « largeur hauteur » suivie des pixels RVBA.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use image::RgbaImage;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Resource, Rlimit, setrlimit};

use crate::entry::is_one_of;
use crate::error::{Error, Result};
use crate::fsutil;

/// Argument, suivi du chemin du document, qui fait du programme un lecteur de PDF.
pub const WORKER: &str = "--pdf-worker";

/// Temps laissé pour ouvrir le document, et pour dessiner une page.
const PATIENCE: Duration = Duration::from_secs(20);
const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_MEMORY: u64 = 2 * 1024 * 1024 * 1024;
const MAX_PAGES: usize = 20_000;
/// Côté maximal d'une image, en pixels.
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: f32 = 32.0 * 1024.0 * 1024.0;

pub fn is_pdf(content_type: &str) -> bool {
    is_one_of(content_type, &["application/pdf"])
}

/// Document ouvert dans son processus.
pub struct Document {
    program: PathBuf,
    path: PathBuf,
    pages: Vec<(f32, f32)>,
    worker: Option<Worker>,
}

struct Worker {
    child: Child,
    input: ChildStdin,
    output: BufReader<Patient>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Document {
    /// Ouvre `path`. L'erreur se montre telle quelle : mot de passe demandé, fichier illisible…
    pub fn open(path: &Path) -> Result<Self> {
        // Ce lien vise ce programme même si une mise à jour vient de le remplacer.
        Self::open_with(Path::new("/proc/self/exe"), path)
    }

    /// Comme [`Self::open`], avec un autre programme qui comprend [`WORKER`].
    pub fn open_with(program: &Path, path: &Path) -> Result<Self> {
        let path = path.canonicalize()?;
        let (worker, pages) = start(program, &path)?;
        Ok(Self { program: program.to_owned(), path, pages, worker: Some(worker) })
    }

    /// Largeur et hauteur de chaque page, rotation comprise.
    pub fn pages(&self) -> &[(f32, f32)] {
        &self.pages
    }

    /// Dessine une page, comptée à partir de zéro, sur `width` pixels de large au plus.
    pub fn render(&mut self, page: usize, width: u32) -> Result<RgbaImage> {
        if page >= self.pages.len() {
            return Err(Error::msg("Cette page n'existe pas"));
        }
        let mut worker = match self.worker.take() {
            Some(worker) => worker,
            None => start(&self.program, &self.path)?.0,
        };
        let image = worker.render(page, width)?;
        // Après un échec, le processus est arrêté ici : la page suivante en aura un neuf.
        self.worker = Some(worker);
        Ok(image)
    }

    /// Vignette de la première page, dans un carré de `side` pixels.
    pub fn thumbnail(&mut self, side: u32) -> Result<RgbaImage> {
        let &(width, height) = self.pages.first().ok_or_else(unreadable)?;
        let fitted = if height > width { side as f32 * width / height } else { side as f32 };
        self.render(0, (fitted as u32).max(1))
    }
}

fn unreadable() -> Error {
    Error::msg("PDF illisible")
}

fn start(program: &Path, path: &Path) -> Result<(Worker, Vec<(f32, f32)>)> {
    let mut child = Command::new(program)
        .arg(WORKER)
        .arg(path)
        .current_dir("/")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(unreadable());
    };
    let output = BufReader::new(Patient { output, until: Instant::now() + PATIENCE });
    let mut worker = Worker { child, input, output };
    let answer = worker.line()?;
    let mut words = answer.split_ascii_whitespace();
    match words.next() {
        Some("ok") => {}
        Some("password") => return Err(Error::msg("PDF protégé par un mot de passe")),
        Some("large") => return Err(Error::msg("PDF trop volumineux pour l'aperçu")),
        _ => return Err(unreadable()),
    }
    let sizes: Vec<f32> = words.map_while(|w| w.parse().ok()).collect();
    let pages: Vec<_> = sizes.as_chunks::<2>().0.iter().map(|&[w, h]| (w, h)).collect();
    if pages.is_empty() {
        return Err(unreadable());
    }
    Ok((worker, pages))
}

impl Worker {
    fn line(&mut self) -> Result<String> {
        let mut line = String::new();
        self.output.read_line(&mut line)?;
        if line.ends_with('\n') { Ok(line) } else { Err(unreadable()) }
    }

    fn render(&mut self, page: usize, width: u32) -> Result<RgbaImage> {
        self.output.get_mut().until = Instant::now() + PATIENCE;
        writeln!(self.input, "{page} {width}")?;
        let size = self.line()?;
        let mut size = size.split_ascii_whitespace().map_while(|w| w.parse::<u32>().ok());
        let (Some(width), Some(height)) = (size.next(), size.next()) else {
            return Err(unreadable());
        };
        if width > MAX_SIDE || height > MAX_SIDE {
            return Err(unreadable());
        }
        let mut pixels = vec![0; width as usize * height as usize * 4];
        self.output.read_exact(&mut pixels)?;
        RgbaImage::from_raw(width, height, pixels).ok_or_else(unreadable)
    }
}

/// Lecture qui échoue une fois l'heure passée.
struct Patient {
    output: ChildStdout,
    until: Instant,
}

impl Read for Patient {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        let left = Timespec::try_from(left).map_err(std::io::Error::other)?;
        if poll(&mut [PollFd::new(&self.output, PollFlags::IN)], Some(&left))? == 0 {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.output.read(buffer)
    }
}

/// Dimensions de l'image d'une page, bornées en gardant ses proportions.
fn fit((width, height): (f32, f32), wanted: u32) -> (u32, u32) {
    let mut scale = wanted.clamp(1, MAX_SIDE) as f32 / width;
    scale = scale.min(MAX_SIDE as f32 / height);
    scale = scale.min((MAX_PIXELS / (width * height)).sqrt());
    let side = |length: f32| ((length * scale).round() as u32).clamp(1, MAX_SIDE);
    (side(width), side(height))
}

/// Corps du processus lecteur : répond sur la sortie standard jusqu'à la fin de l'entrée.
pub fn serve(path: &Path) -> std::io::Result<()> {
    let limit = |resource, value| {
        setrlimit(resource, Rlimit { current: Some(value), maximum: Some(value) })
    };
    limit(Resource::As, MAX_MEMORY)?;
    let mut output = std::io::stdout().lock();
    let file = fsutil::open_regular(path)?;
    if file.metadata()?.len() > MAX_FILE {
        return writeln!(output, "large");
    }
    let mut data = Vec::new();
    file.take(MAX_FILE).read_to_end(&mut data)?;
    watch();
    // Le document est en mémoire : plus aucun fichier à ouvrir, ni à écrire.
    limit(Resource::Nofile, 0)?;
    limit(Resource::Fsize, 0)?;

    let pdf = match Pdf::new(data) {
        Ok(pdf) => pdf,
        Err(LoadPdfError::Decryption(_)) => return writeln!(output, "password"),
        Err(LoadPdfError::Invalid) => return writeln!(output, "invalid"),
    };
    // Une page sans dimension utilisable prend celles d'une feuille A4, et restera blanche.
    let sizes: Vec<(f32, f32)> = pdf
        .pages()
        .iter()
        .take(MAX_PAGES)
        .map(|page| page.render_dimensions())
        .map(|(w, h)| if w >= 1.0 && h >= 1.0 { (w, h) } else { (595.0, 842.0) })
        .collect();
    write!(output, "ok")?;
    for (width, height) in &sizes {
        write!(output, " {width} {height}")?;
    }
    writeln!(output)?;
    output.flush()?;
    BUSY_SINCE.store(0, Ordering::Relaxed);

    let cache = RenderCache::new();
    let interpreter = InterpreterSettings::default();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let mut words = line.split(' ');
        let page = words.next().and_then(|w| w.parse::<usize>().ok());
        let width = words.next().and_then(|w| w.parse::<u32>().ok());
        let (Some(page), Some(width)) = (page, width) else { break };
        let (Some(size), Some(page)) = (sizes.get(page), pdf.pages().get(page)) else { break };
        BUSY_SINCE.store(now(), Ordering::Relaxed);
        let (width, height) = fit(*size, width);
        // hayro tronque : le demi-pixel évite de perdre une ligne à l'arrondi.
        let settings = PixmapSettings {
            x_scale: (width as f32 + 0.5) / size.0,
            y_scale: (height as f32 + 0.5) / size.1,
            bg_color: WHITE,
        };
        let image =
            hayro::render(page, &cache, &interpreter, &RenderSettings::default(), &settings);
        writeln!(output, "{} {}", image.width(), image.height())?;
        // Fond blanc opaque : les pixels prémultipliés sont déjà les couleurs voulues.
        output.write_all(image.data_as_u8_slice())?;
        output.flush()?;
        BUSY_SINCE.store(0, Ordering::Relaxed);
    }
    Ok(())
}

/// Début du travail en cours, en secondes ; 0 au repos.
static BUSY_SINCE: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(1, |d| d.as_secs())
}

/// Un document qui fait boucler le lecteur ne doit pas lui survivre, même si le programme qui
/// l'a lancé a disparu.
fn watch() {
    BUSY_SINCE.store(now(), Ordering::Relaxed);
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let since = BUSY_SINCE.load(Ordering::Relaxed);
            if since != 0 && now().saturating_sub(since) > 2 * PATIENCE.as_secs() {
                std::process::exit(1);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_stay_within_bounds() {
        assert_eq!(fit((600.0, 800.0), 300), (300, 400));
        assert_eq!(fit((600.0, 800.0), 0), (1, 1));
        // Une page démesurée, ou très étroite, reste entière.
        let (w, h) = fit((10_000.0, 10_000.0), u32::MAX);
        assert!(w == h && (w * h) as f32 <= MAX_PIXELS * 1.01);
        assert_eq!(fit((1.0, 14_400.0), 2000).1, MAX_SIDE);
    }
}
