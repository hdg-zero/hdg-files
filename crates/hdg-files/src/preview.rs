//! Aperçu rapide (barre d'espace) : image, texte ou fiche de l'élément.

use std::cell::RefCell;
use std::io::Read;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use hdg_files_core::ops::native_path;
use hdg_files_core::{Entry, Kind, format, fsutil, thumbnail};

use crate::page::{self, Page};
use crate::window::Window;
use crate::{app, icons, theme};

const MAX_TEXT: u64 = 256 * 1024;
const MAX_IMAGE: u32 = 2560;

/// Une lecture à la fois : une grande photo occupe déjà plusieurs centaines de Mio.
static READING: Mutex<()> = Mutex::new(());

struct Preview {
    window: adw::Window,
    title: adw::WindowTitle,
    stack: gtk::Stack,
    picture: gtk::Picture,
    text: gtk::TextView,
    icon: gtk::Image,
    name: gtk::Label,
    detail: gtk::Label,
    page: RefCell<Weak<Page>>,
    /// Élément affiché : une lecture terminée trop tard est ignorée.
    current: RefCell<Option<gio::File>>,
    /// Numéro de la dernière demande : en gardant une flèche enfoncée, les images dépassées ne
    /// sont pas décodées.
    latest: Arc<AtomicU64>,
}

thread_local! {
    static OPEN: RefCell<Option<Rc<Preview>>> = const { RefCell::new(None) };
}

/// Ouvre l'aperçu de la sélection, ou le ferme.
pub fn toggle(window: &Rc<Window>, page: &Rc<Page>) {
    if let Some(open) = OPEN.with_borrow_mut(Option::take) {
        open.window.close();
        return;
    }
    let Some(entry) = page.selected().into_iter().next() else { return };
    let preview = Preview::new(window, page);
    preview.show(&entry);
    preview.window.present();
    OPEN.with_borrow_mut(|open| *open = Some(preview));
}

enum Content {
    Image(u32, u32, Vec<u8>),
    Text(String),
    Other,
}

impl Preview {
    fn new(window: &Rc<Window>, page: &Rc<Page>) -> Rc<Self> {
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::ScaleDown).build();
        let text = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .monospace(true)
            .css_classes(["preview-text"])
            .build();
        let icon = gtk::Image::builder().pixel_size(128).build();
        let name = gtk::Label::builder()
            .css_classes(["title-2"])
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .justify(gtk::Justification::Center)
            .build();
        let detail = gtk::Label::builder().css_classes(["dim-label"]).build();
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .valign(gtk::Align::Center)
            .margin_start(24)
            .margin_end(24)
            .build();
        card.append(&icon);
        card.append(&name);
        card.append(&detail);
        let stack = gtk::Stack::new();
        stack.add_named(&card, Some("card"));
        stack.add_named(&picture, Some("image"));
        stack.add_named(&gtk::ScrolledWindow::builder().child(&text).build(), Some("text"));

        let title = adw::WindowTitle::new("", "");
        let open = gtk::Button::builder().label("Ouvrir").build();
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        header.pack_start(&open);
        let view = adw::ToolbarView::builder().content(&stack).build();
        view.add_top_bar(&header);
        let widget = adw::Window::builder()
            .transient_for(&window.widget)
            .content(&view)
            .default_width(900)
            .default_height(640)
            .title("Aperçu")
            .build();

        let preview = Rc::new(Self {
            window: widget,
            title,
            stack,
            picture,
            text,
            icon,
            name,
            detail,
            page: RefCell::new(Rc::downgrade(page)),
            current: RefCell::default(),
            latest: Arc::default(),
        });
        let owner = Rc::downgrade(window);
        open.connect_clicked(move |_| {
            if let Some(owner) = owner.upgrade() {
                let _ = WidgetExt::activate_action(&owner.widget, "win.open", None);
            }
            close();
        });
        preview.window.connect_close_request(|_| {
            OPEN.with_borrow_mut(Option::take);
            glib::Propagation::Proceed
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&preview);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(preview) = weak.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gdk::Key::Escape | gdk::Key::space => close(),
                gdk::Key::Left | gdk::Key::Up => preview.step(-1),
                gdk::Key::Right | gdk::Key::Down => preview.step(1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        preview.window.add_controller(keys);
        preview
    }

    fn step(self: &Rc<Self>, offset: i32) {
        let next = self.page.borrow().upgrade().and_then(|p| p.select_neighbour(offset));
        if let Some(entry) = next {
            self.show(&entry);
        }
    }

    fn show(self: &Rc<Self>, entry: &Entry) {
        self.current.replace(Some(entry.file.clone()));
        self.title.set_title(&entry.name);
        let mut detail = page::kind_name(entry);
        if entry.kind == Kind::File {
            detail = format!("{detail}, {}", format::size(entry.size));
        }
        self.title.set_subtitle(&detail);
        self.name.set_label(&entry.name);
        self.detail.set_label(&format!("{detail}\nModifié : {}", format::date(entry.modified)));
        icons::show(&self.icon, entry, theme::folder_accent(&app::state().config.borrow()));

        let path = native_path(&entry.file).filter(|_| entry.kind == Kind::File);
        let Some(path) = path else {
            self.stack.set_visible_child_name("card");
            return;
        };
        let (weak, file) = (Rc::downgrade(self), entry.file.clone());
        let content_type = entry.content_type.clone();
        let latest = Arc::clone(&self.latest);
        let turn = latest.fetch_add(1, Ordering::Relaxed) + 1;
        glib::spawn_future_local(async move {
            let content = gio::spawn_blocking(move || {
                let _turn = READING.lock().unwrap_or_else(PoisonError::into_inner);
                if latest.load(Ordering::Relaxed) == turn {
                    read(&path, &content_type)
                } else {
                    Content::Other
                }
            })
            .await;
            let Some(preview) = weak.upgrade() else { return };
            if !preview.current.borrow().as_ref().is_some_and(|c| c.equal(&file)) {
                return;
            }
            let child = match content {
                Ok(Content::Image(width, height, data)) => {
                    let texture = gdk::MemoryTexture::new(
                        width as i32,
                        height as i32,
                        gdk::MemoryFormat::R8g8b8a8,
                        &glib::Bytes::from_owned(data),
                        width as usize * 4,
                    );
                    preview.picture.set_paintable(Some(&texture));
                    "image"
                }
                Ok(Content::Text(text)) => {
                    preview.text.buffer().set_text(&text);
                    "text"
                }
                _ => "card",
            };
            preview.stack.set_visible_child_name(child);
        });
    }
}

fn close() {
    if let Some(open) = OPEN.with_borrow_mut(Option::take) {
        open.window.close();
    }
}

fn read(path: &Path, content_type: &str) -> Content {
    if content_type.starts_with("image/")
        && let Ok(image) = thumbnail::decode(path, MAX_IMAGE)
    {
        return Content::Image(image.width(), image.height(), image.into_raw());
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
