//! Aperçu rapide (barre d'espace) : image, PDF, texte ou fiche de l'élément.
//!
//! L'image est décodée ici, puis écrite en PNG dans le dossier privé : le décodeur de l'interface
//! ne voit jamais le fichier d'origine. Les pages d'un PDF suivent le même chemin, une par une, quand
//! elles arrivent à l'écran.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use hdg_files_core::ops::native_path;
use hdg_files_core::{Entry, Error, Kind, format, fsutil, pdf, thumbnail};
use image::RgbaImage;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use serde_json::json;

use crate::page::{self, Page};
use crate::window::Window;
use crate::{actions, app, bridge};

const MAX_TEXT: u64 = 256 * 1024;
const MAX_IMAGE: u32 = 2560;
/// Pages gardées en images : celles à l'écran et leurs voisines.
const KEPT_PAGES: usize = 16;

/// Une lecture à la fois : une grande photo occupe déjà plusieurs centaines de Mio.
static READING: Mutex<()> = Mutex::new(());

pub struct Preview {
    window: u64,
    page: Weak<Page>,
    entry: RefCell<Entry>,
    /// Contenu lu, ou la fiche de l'élément en attendant.
    shown: RefCell<Shown>,
    /// Image affichée, effacée quand une autre la remplace.
    image: RefCell<Option<PathBuf>>,
    /// Numéro de la dernière demande : en gardant une flèche enfoncée, les images dépassées ne
    /// sont pas décodées.
    latest: Arc<AtomicU64>,
    pdf: RefCell<Option<Pages>>,
}

#[derive(Clone)]
enum Shown {
    Card,
    /// Fiche, avec la raison de l'absence d'aperçu.
    Refused(String),
    Image(String),
    Text(String),
    /// Proportion de chaque page, hauteur sur largeur.
    Pdf(Vec<f32>),
}

/// Page demandée : rang, largeur en pixels et fichier à écrire.
type Wanted = (usize, u32, PathBuf);

/// Pages du PDF affiché. Son thread s'arrête, et le lecteur avec lui, quand `wanted` disparaît.
struct Pages {
    turn: u64,
    wanted: mpsc::Sender<Wanted>,
    /// Images écrites, de la plus ancienne à la plus récente.
    files: VecDeque<PathBuf>,
}

impl Drop for Pages {
    fn drop(&mut self) {
        for file in &self.files {
            let _ = std::fs::remove_file(file);
        }
    }
}

enum Content {
    Image(RgbaImage),
    Pdf(pdf::Document),
    Refused(Error),
    Text(String),
    Other,
}

/// Ouvre l'aperçu de la sélection, ou le ferme.
pub fn toggle(window: &Rc<Window>, page: &Rc<Page>) {
    if app::state().preview.borrow().is_some() {
        close();
        return;
    }
    let Some(entry) = page.selected().into_iter().next() else { return };
    let preview = Rc::new(Preview {
        window: window.id,
        page: Rc::downgrade(page),
        entry: RefCell::new(entry.clone()),
        shown: RefCell::new(Shown::Card),
        image: RefCell::default(),
        latest: Arc::default(),
        pdf: RefCell::default(),
    });
    app::state().preview.replace(Some(Rc::clone(&preview)));
    preview.show(entry);
}

/// Passe à l'élément voisin.
pub fn step(offset: i32) {
    let preview = app::state().preview.borrow().clone();
    if let Some(preview) = preview
        && let Some(entry) = preview.page.upgrade().and_then(|p| p.select_neighbour(offset))
    {
        preview.show(entry);
    }
}

pub fn close() {
    if let Some(preview) = app::state().preview.take() {
        preview.latest.fetch_add(1, Ordering::Relaxed);
        preview.forget_image();
        publish();
    }
}

/// Ouvre l'élément affiché avec son application.
pub fn open_shown() {
    let window = app::state().preview.borrow().as_ref().map(|p| p.window);
    close();
    if let Some(window) = window.and_then(|id| app::state().window(id)) {
        actions::run(&window, "open");
    }
}

pub fn window_closed(window: u64) {
    if app::state().preview.borrow().as_ref().is_some_and(|p| p.window == window) {
        close();
    }
}

pub fn publish() {
    let preview = app::state().preview.borrow().clone();
    let Some(preview) = preview else {
        app::send(&json!({ "type": "preview", "open": false }));
        return;
    };
    let entry = preview.entry.borrow();
    let mut detail = page::kind_name(&entry);
    if entry.kind == Kind::File {
        detail = format!("{detail}, {}", format::size(entry.size));
    }
    let (kind, content, pages) = match &*preview.shown.borrow() {
        Shown::Card => ("card", String::new(), Vec::new()),
        Shown::Refused(reason) => ("card", reason.clone(), Vec::new()),
        Shown::Image(url) => ("image", url.clone(), Vec::new()),
        Shown::Text(text) => ("text", text.clone(), Vec::new()),
        Shown::Pdf(pages) => ("pdf", String::new(), pages.clone()),
    };
    app::send(&json!({
        "type": "preview",
        "open": true,
        "window": preview.window,
        "name": entry.name,
        "detail": detail,
        "modified": format!("Modifié : {}", format::date(entry.modified)),
        "icon": page::describe_icon(&entry),
        "kind": kind,
        "content": content,
        "pages": pages,
        "turn": preview.pdf.borrow().as_ref().map(|p| p.turn),
    }));
}

/// L'interface montre une page : elle est dessinée, ou relue si son image existe encore.
pub fn page(turn: u64, page: usize, width: u32) {
    let preview = app::state().preview.borrow().clone();
    let folder = app::state().bridge.borrow().as_ref().map(|b| b.folder().to_owned());
    let (Some(preview), Some(folder)) = (preview, folder) else { return };
    let pdf = preview.pdf.borrow();
    let Some(pages) = pdf.as_ref().filter(|p| p.turn == turn) else { return };
    let file = folder.join(format!("page-{turn}-{page}-{width}.png"));
    if pages.files.contains(&file) {
        show_page(turn, page, &file);
    } else {
        let _ = pages.wanted.send((page, width, file));
    }
}

fn show_page(turn: u64, page: usize, file: &Path) {
    let url = bridge::image_url(file);
    app::send(&json!({ "type": "preview-page", "turn": turn, "page": page, "url": url }));
}

impl Pages {
    fn start(preview: &Rc<Preview>, turn: u64, document: pdf::Document) -> Self {
        let (wanted, requests) = mpsc::channel();
        let (sender, drawn) = async_channel::unbounded();
        std::thread::spawn(move || draw(document, &requests, &sender));
        let preview = Rc::downgrade(preview);
        glib::spawn_future_local(async move {
            while let Ok((page, file)) = drawn.recv().await {
                let preview = preview.upgrade();
                let mut pdf = preview.as_ref().map(|p| p.pdf.borrow_mut());
                let pages = pdf.as_mut().and_then(|p| p.as_mut()).filter(|p| p.turn == turn);
                match (pages, file) {
                    (Some(pages), Some(file)) => {
                        show_page(turn, page, &file);
                        pages.files.push_back(file);
                        if pages.files.len() > KEPT_PAGES
                            && let Some(old) = pages.files.pop_front()
                        {
                            let _ = std::fs::remove_file(old);
                        }
                    }
                    (Some(_), None) => app::send(&json!({
                        "type": "preview-page", "turn": turn, "page": page, "url": "",
                    })),
                    // L'aperçu montre déjà autre chose.
                    (None, Some(file)) => {
                        let _ = std::fs::remove_file(file);
                    }
                    (None, None) => {}
                }
            }
        });
        Self { turn, wanted, files: VecDeque::new() }
    }
}

/// Dessine les pages demandées, la dernière d'abord : en défilant vite, c'est celle qu'on regarde.
fn draw(
    mut document: pdf::Document,
    requests: &mpsc::Receiver<Wanted>,
    drawn: &async_channel::Sender<(usize, Option<PathBuf>)>,
) {
    let mut waiting = Vec::new();
    loop {
        if waiting.is_empty() {
            let Ok(request) = requests.recv() else { return };
            waiting.push(request);
        }
        loop {
            match requests.try_recv() {
                Ok(request) => waiting.push(request),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
        let Some((page, width, file)) = waiting.pop() else { continue };
        let written = document
            .render(page, width)
            .inspect_err(|error| tracing::debug!(%error, page, "page de PDF non dessinée"))
            .is_ok_and(|image| write(&file, &image).is_ok());
        if drawn.send_blocking((page, written.then_some(file))).is_err() {
            return;
        }
    }
}

impl Preview {
    fn forget_image(&self) {
        if let Some(path) = self.image.take() {
            let _ = std::fs::remove_file(path);
        }
    }

    fn show(self: &Rc<Self>, entry: Entry) {
        let path = native_path(&entry.file).filter(|_| entry.kind == Kind::File);
        let content_type = entry.content_type.clone();
        self.entry.replace(entry);
        let turn = self.latest.fetch_add(1, Ordering::Relaxed) + 1;
        let folder = app::state().bridge.borrow().as_ref().map(|b| b.folder().to_owned());
        let (Some(path), Some(folder)) = (path, folder) else {
            self.forget_image();
            self.pdf.take();
            self.shown.replace(Shown::Card);
            publish();
            return;
        };
        let (this, latest) = (Rc::downgrade(self), Arc::clone(&self.latest));
        let target = folder.join(format!("apercu-{turn}.png"));
        glib::spawn_future_local(async move {
            let file = target.clone();
            let content = gio::spawn_blocking(move || {
                let _turn = READING.lock().unwrap_or_else(PoisonError::into_inner);
                if latest.load(Ordering::Relaxed) != turn {
                    return Content::Other;
                }
                match read(&path, &content_type) {
                    Content::Image(image) if write(&file, &image).is_err() => Content::Other,
                    content => content,
                }
            })
            .await;
            let current = this.upgrade().filter(|p| p.latest.load(Ordering::Relaxed) == turn);
            let Some(preview) = current else {
                let _ = std::fs::remove_file(target);
                return;
            };
            preview.forget_image();
            preview.pdf.take();
            preview.shown.replace(match content {
                Ok(Content::Image(_)) => {
                    let url = bridge::image_url(&target);
                    preview.image.replace(Some(target));
                    Shown::Image(url)
                }
                Ok(Content::Pdf(document)) => {
                    let ratios = document.pages().iter().map(|(w, h)| h / w).collect();
                    preview.pdf.replace(Some(Pages::start(&preview, turn, document)));
                    Shown::Pdf(ratios)
                }
                Ok(Content::Refused(error)) => Shown::Refused(error.to_string()),
                Ok(Content::Text(text)) => Shown::Text(text),
                _ => Shown::Card,
            });
            publish();
        });
    }
}

/// PNG peu compressé : le fichier ne vit que le temps d'être affiché.
fn write(path: &Path, image: &RgbaImage) -> image::ImageResult<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    image.write_with_encoder(PngEncoder::new_with_quality(
        file,
        CompressionType::Fast,
        FilterType::Sub,
    ))
}

fn read(path: &Path, content_type: &str) -> Content {
    if content_type.starts_with("image/")
        && let Ok(image) = thumbnail::decode(path, MAX_IMAGE)
    {
        return Content::Image(image);
    }
    // Le texte brut d'un PDF n'apprend rien : mieux vaut dire pourquoi il ne s'affiche pas.
    if pdf::is_pdf(content_type) {
        return pdf::Document::open(path).map_or_else(Content::Refused, Content::Pdf);
    }
    read_text(path).map_or(Content::Other, Content::Text)
}

/// Début du fichier s'il s'agit de texte, quel que soit le type déclaré.
fn read_text(path: &Path) -> Option<String> {
    let mut data = Vec::new();
    let file = fsutil::open_regular(&path.canonicalize().ok()?).ok()?;
    let truncated = file.metadata().ok()?.len() > MAX_TEXT;
    file.take(MAX_TEXT).read_to_end(&mut data).ok()?;
    let text = match std::str::from_utf8(&data) {
        Ok(text) => text,
        // La coupure peut tomber au milieu d'un caractère, pas une erreur ailleurs.
        Err(e) if truncated && e.valid_up_to() + 4 > data.len() => {
            std::str::from_utf8(&data[..e.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    // Un caractère nul couperait le texte affiché : c'est un fichier binaire.
    if text.contains('\0') {
        return None;
    }
    Some(if truncated { format!("{text}\n…") } else { text.to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_detection() {
        let path = std::env::temp_dir().join(format!("hdg-files-preview-{}", std::process::id()));
        std::fs::write(&path, "é".repeat(MAX_TEXT as usize)).unwrap();
        assert!(read_text(&path).unwrap().ends_with("é\n…"));
        std::fs::write(&path, b"a\0b").unwrap();
        assert!(read_text(&path).is_none());
        std::fs::write(&path, b"\xff\xfe").unwrap();
        assert!(read_text(&path).is_none());
        std::fs::remove_file(path).unwrap();
    }
}
