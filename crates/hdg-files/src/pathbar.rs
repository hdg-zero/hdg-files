//! Fil d'Ariane cliquable, qui devient une zone de saisie.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gio, glib, pango};
use hdg_files_core::ops::native_path;

use crate::location::{self, Location};
use crate::window::Window;

/// Nombre de dossiers affichés avant de replier le début du chemin.
const MAX_SEGMENTS: usize = 12;

pub struct PathBar {
    pub widget: gtk::Stack,
    scroll: gtk::ScrolledWindow,
    entry: gtk::Entry,
    window: RefCell<Weak<Window>>,
}

impl PathBar {
    pub fn new() -> Rc<Self> {
        let scroll = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .hexpand(true)
            .css_classes(["pathbar"])
            .build();
        let entry = gtk::Entry::builder()
            .hexpand(true)
            // Largeur naturelle : c'est elle qui étire la barre dans l'en-tête.
            .width_chars(6)
            .max_width_chars(88)
            .input_purpose(gtk::InputPurpose::Url)
            .input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::NO_EMOJI)
            .placeholder_text("Chemin ou adresse")
            .tooltip_text("Tab complète le nom du dossier")
            .build();
        let widget = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(100)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        widget.add_named(&scroll, Some("path"));
        widget.add_named(&entry, Some("entry"));

        let bar = Rc::new(Self { widget, scroll, entry, window: RefCell::default() });
        bar.connect();
        bar
    }

    pub fn set_window(&self, window: &Rc<Window>) {
        self.window.replace(Rc::downgrade(window));
    }

    fn window(&self) -> Option<Rc<Window>> {
        self.window.borrow().upgrade()
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.entry.connect_activate(glib::clone!(
            #[strong]
            weak,
            move |entry| {
                let Some(bar) = weak.upgrade() else { return };
                let text = entry.text();
                bar.close_entry();
                if let Some(window) = bar.window().filter(|_| !text.trim().is_empty()) {
                    let cwd = window
                        .page()
                        .and_then(|p| p.location().path())
                        .unwrap_or_else(glib::home_dir);
                    window.go(Location::parse(&text, &cwd));
                }
            }
        ));

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[strong]
            weak,
            move |_, key, _, modifiers| {
                let Some(bar) = weak.upgrade() else { return glib::Propagation::Proceed };
                match key {
                    gtk::gdk::Key::Escape => bar.close_entry(),
                    gtk::gdk::Key::Tab if modifiers.is_empty() => bar.complete(),
                    _ => return glib::Propagation::Proceed,
                }
                glib::Propagation::Stop
            }
        ));
        self.entry.add_controller(keys);

        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(glib::clone!(
            #[strong]
            weak,
            move |_| {
                // Perdre le focus parce que la fenêtre passe à l'arrière-plan n'annule pas.
                if let Some(bar) = weak.upgrade()
                    && bar.window().is_some_and(|w| w.widget.is_active())
                {
                    bar.widget.set_visible_child_name("path");
                }
            }
        ));
        self.entry.add_controller(focus);

        // Un clic sur l'espace libre ouvre la saisie.
        let click = gtk::GestureClick::new();
        click.connect_released(move |gesture, _, x, y| {
            let Some(bar) = weak.upgrade() else { return };
            let picked = gesture.widget().and_then(|w| w.pick(x, y, gtk::PickFlags::DEFAULT));
            let on_button = picked.is_some_and(|w| {
                w.is::<gtk::Button>() || w.ancestor(gtk::Button::static_type()).is_some()
            });
            if !on_button {
                bar.edit();
            }
        });
        self.scroll.add_controller(click);
    }

    pub fn show(&self, location: &Location) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let segments = segments(location);
        let last = segments.len().saturating_sub(1);
        for (index, segment) in segments.iter().enumerate() {
            if index > 0 {
                let slash =
                    gtk::Label::builder().label("/").css_classes(["separator-label"]).build();
                row.append(&slash);
            }
            row.append(&self.button(segment, index == last));
        }
        self.scroll.set_child(Some(&row));
        self.entry.set_text(&location.text());
        self.close_entry();

        // Le dossier courant est à droite : c'est lui qui doit rester visible.
        let adjustment = self.scroll.hadjustment();
        glib::idle_add_local_once(move || adjustment.set_value(adjustment.upper()));
    }

    fn button(&self, segment: &Segment, current: bool) -> gtk::Button {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        if let Some(icon) = segment.icon {
            content.append(&gtk::Image::from_icon_name(icon));
        }
        let label = gtk::Label::builder()
            .label(&segment.title)
            .ellipsize(pango::EllipsizeMode::Middle)
            // Une largeur minimale lisible : au-delà, la barre défile au lieu de tout abréger.
            .width_chars(segment.title.chars().count().min(12) as i32)
            .max_width_chars(28)
            .build();
        content.append(&label);
        let button = gtk::Button::builder()
            .child(&content)
            .has_frame(false)
            .focus_on_click(false)
            .tooltip_text(segment.location.text())
            .build();
        if current {
            button.add_css_class("current");
        }
        let (window, target) = (self.window.borrow().clone(), segment.location.clone());
        button.connect_clicked(glib::clone!(
            #[strong]
            window,
            #[strong]
            target,
            move |_| {
                let Some(window) = window.upgrade() else { return };
                if current {
                    window.path_bar().edit();
                } else {
                    window.go(target.clone());
                }
            }
        ));
        if let Some(folder) = target.folder() {
            crate::page::accept_drops(&button, folder.clone(), window);
        }
        button
    }

    /// Passe en saisie, le chemin entier sélectionné.
    pub fn edit(&self) {
        self.widget.set_visible_child_name("entry");
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }

    /// Passe en saisie avec un texte de départ, par exemple `/` ou `~`.
    pub fn edit_with(&self, text: &str) {
        self.edit();
        self.entry.set_text(text);
        self.entry.set_position(-1);
    }

    fn close_entry(&self) {
        let had_focus = self.widget.visible_child_name().as_deref() == Some("entry");
        self.widget.set_visible_child_name("path");
        if had_focus && let Some(page) = self.window().and_then(|w| w.page()) {
            page.focus();
        }
    }

    /// Complète le dernier nom avec les dossiers existants, comme un shell.
    fn complete(self: &Rc<Self>) {
        let text = self.entry.text().to_string();
        let cwd = self
            .window()
            .and_then(|w| w.page())
            .and_then(|p| p.location().path())
            .unwrap_or_else(glib::home_dir);
        let bar = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let typed = text.clone();
            // Lecture hors du thread principal : le dossier peut être sur un disque endormi.
            let completed = gio::spawn_blocking(move || complete_path(&typed, &cwd)).await;
            let Some(bar) = bar.upgrade() else { return };
            if let Ok(Some(completed)) = completed
                && bar.entry.text() == text
            {
                bar.entry.set_text(&completed);
            }
            bar.entry.set_position(-1);
        });
    }
}

struct Segment {
    title: String,
    icon: Option<&'static str>,
    location: Location,
}

/// Le chemin commence au dossier personnel s'il en fait partie, sinon à la racine.
fn segments(location: &Location) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut next = location.folder().cloned();
    if next.is_none() {
        segments.push(Segment {
            title: location.title(),
            icon: Some(location.icon()),
            location: location.clone(),
        });
    }
    let home = glib::home_dir();
    while let Some(file) = next.take() {
        let location = Location::Folder(file.clone());
        let is_home = native_path(&file).is_some_and(|p| p == home);
        let parent = if is_home { None } else { file.parent() };
        let is_root = parent.is_none();
        segments.push(Segment {
            title: location.title(),
            icon: is_root.then(|| location::folder_icon(&file)),
            location,
        });
        if segments.len() < MAX_SEGMENTS {
            next = parent;
        }
    }
    segments.reverse();
    segments
}

fn complete_path(text: &str, cwd: &std::path::Path) -> Option<String> {
    let (dir_text, prefix) =
        text.rsplit_once('/').map_or(("", text), |(d, p)| (&text[..=d.len()], p));
    let dir = Location::parse(if dir_text.is_empty() { "." } else { dir_text }, cwd).path()?;
    let wanted = prefix.to_lowercase();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_lowercase().starts_with(&wanted))
        .filter(|n| prefix.starts_with('.') || !n.starts_with('.'))
        .collect();
    names.sort();
    let first = names.first()?;
    if names.len() == 1 {
        return Some(format!("{dir_text}{first}/"));
    }
    // Plusieurs candidats : on avance jusqu'à la première différence.
    let common = names.iter().skip(1).fold(first.as_str(), |common, name| {
        let end = common
            .char_indices()
            .zip(name.chars())
            .find(|((_, a), b)| a != b)
            .map_or(common.len().min(name.len()), |((i, _), _)| i);
        &common[..end]
    });
    (common.len() > prefix.len()).then(|| format!("{dir_text}{common}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_like_a_shell() {
        let root = std::env::temp_dir().join(format!("hdg-files-complete-{}", std::process::id()));
        for dir in ["Documents", "Données", "Images", ".caché"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let base = root.to_string_lossy().into_owned();
        let complete = |t: &str| complete_path(t, &root);
        assert_eq!(complete(&format!("{base}/im")).unwrap(), format!("{base}/Images/"));
        assert_eq!(complete("D").unwrap(), "Do");
        assert_eq!(complete("Do"), None);
        assert_eq!(complete(".c").unwrap(), ".caché/");
        assert_eq!(complete("zzz"), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn path_starts_at_home() {
        let file = gio::File::for_path(glib::home_dir().join("a/b"));
        let titles: Vec<_> =
            segments(&Location::Folder(file)).into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["Dossier personnel", "a", "b"]);
        assert_eq!(segments(&Location::Folder(gio::File::for_path("/usr/lib"))).len(), 3);
    }
}
