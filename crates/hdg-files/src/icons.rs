//! Icône de dossier vectorielle, teintée par l'accent du thème.
//!
//! Tracée par GSK à la taille demandée : nette à tous les zooms, et recolorée sans fichier SVG
//! par accent.

use std::cell::{Cell, RefCell};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk};
use hdg_files_core::{Entry, Kind};

use crate::location;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Thumb {
        pub texture: RefCell<Option<gdk::Texture>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Thumb {
        const NAME: &'static str = "HdgThumb";
        type Type = super::Thumb;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for Thumb {}

    impl PaintableImpl for Thumb {
        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::STATIC_SIZE | gdk::PaintableFlags::STATIC_CONTENTS
        }

        fn intrinsic_aspect_ratio(&self) -> f64 {
            1.0
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let texture = self.texture.borrow();
            let (Some(snapshot), Some(texture)) =
                (snapshot.downcast_ref::<gtk::Snapshot>(), &*texture)
            else {
                return;
            };
            let (w, h) = (f64::from(texture.width()), f64::from(texture.height()));
            // Une petite image garde sa taille : l'agrandir la rendrait floue.
            let scale = (width / w).min(height / h).min(1.0);
            let (w, h) = ((w * scale).max(1.0), (h * scale).max(1.0));
            let bounds = graphene::Rect::new(
                ((width - w) / 2.0) as f32,
                ((height - h) / 2.0) as f32,
                w as f32,
                h as f32,
            );
            let radius = (width / 14.0).clamp(2.0, 9.0).min(w.min(h) / 4.0) as f32;
            let outline = gsk::RoundedRect::from_rect(bounds, radius);
            snapshot.push_rounded_clip(&outline);
            snapshot.append_scaled_texture(texture, gsk::ScalingFilter::Trilinear, &bounds);
            snapshot.pop();
            // Détache une image sombre du fond noir.
            let edge = gdk::RGBA::WHITE.with_alpha(0.10);
            snapshot.append_border(&outline, &[1.0; 4], &[edge; 4]);
        }
    }

    pub struct FolderIcon {
        pub accent: Cell<gdk::RGBA>,
        pub glyph: RefCell<Option<gtk::IconPaintable>>,
    }

    impl Default for FolderIcon {
        fn default() -> Self {
            Self { accent: Cell::new(gdk::RGBA::WHITE), glyph: RefCell::default() }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FolderIcon {
        const NAME: &'static str = "HdgFolderIcon";
        type Type = super::FolderIcon;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for FolderIcon {}

    impl PaintableImpl for FolderIcon {
        fn intrinsic_aspect_ratio(&self) -> f64 {
            1.0
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let Some(snapshot) = snapshot.downcast_ref::<gtk::Snapshot>() else {
                return;
            };
            let accent = self.accent.get();
            let size = width.min(height) as f32;
            snapshot.save();
            snapshot.translate(&graphene::Point::new(
                (width as f32 - size) / 2.0,
                (height as f32 - size) / 2.0,
            ));
            // Tracé dans un carré de 64 unités.
            snapshot.scale(size / 64.0, size / 64.0);

            let fill = gsk::FillRule::Winding;
            if let Ok(back) = gsk::Path::parse(
                "M 10 13 H 23 Q 25 13 26.4 14.4 L 29.6 17.6 Q 31 19 33 19 H 54 Q 59 19 59 24 V 48 \
                 Q 59 53 54 53 H 10 Q 5 53 5 48 V 18 Q 5 13 10 13 Z",
            ) {
                snapshot.append_fill(&back, fill, &mix(accent, gdk::RGBA::BLACK, 0.42));
            }
            let body = graphene::Rect::new(5.0, 24.0, 54.0, 29.0);
            if let Ok(front) = gsk::Path::parse(
                "M 10 24 H 54 Q 59 24 59 29 V 48 Q 59 53 54 53 H 10 Q 5 53 5 48 V 29 Q 5 24 10 24 Z",
            ) {
                snapshot.push_fill(&front, fill);
                snapshot.append_linear_gradient(
                    &body,
                    &graphene::Point::new(0.0, 24.0),
                    &graphene::Point::new(0.0, 53.0),
                    &[
                        gsk::ColorStop::new(0.0, mix(accent, gdk::RGBA::WHITE, 0.10)),
                        gsk::ColorStop::new(1.0, mix(accent, gdk::RGBA::BLACK, 0.14)),
                    ],
                );
                snapshot.pop();
            }
            // Liseré clair : le même reflet que les plaques du shell.
            snapshot.append_color(
                &gdk::RGBA::WHITE.with_alpha(0.28),
                &graphene::Rect::new(9.5, 24.0, 45.0, 1.0),
            );
            if let Some(glyph) = &*self.glyph.borrow() {
                snapshot.translate(&graphene::Point::new(23.0, 29.5));
                let ink = mix(accent, gdk::RGBA::BLACK, 0.62);
                glyph.snapshot_symbolic(snapshot, 18.0, 18.0, &[ink]);
            }
            snapshot.restore();
        }
    }

    fn mix(a: gdk::RGBA, b: gdk::RGBA, part: f32) -> gdk::RGBA {
        let blend = |x: f32, y: f32| x + (y - x) * part;
        gdk::RGBA::new(
            blend(a.red(), b.red()),
            blend(a.green(), b.green()),
            blend(a.blue(), b.blue()),
            1.0,
        )
    }
}

glib::wrapper! {
    pub struct FolderIcon(ObjectSubclass<imp::FolderIcon>) @implements gdk::Paintable;
}

glib::wrapper! {
    /// Vignette centrée, aux coins arrondis, sans dépasser sa taille réelle.
    pub struct Thumb(ObjectSubclass<imp::Thumb>) @implements gdk::Paintable;
}

impl Thumb {
    pub fn new(texture: &gdk::Texture) -> Self {
        let thumb: Self = glib::Object::new();
        thumb.imp().texture.replace(Some(texture.clone()));
        thumb
    }
}

thread_local! {
    /// Un objet par glyphe : toutes les cellules partagent le même.
    static FOLDERS: RefCell<Vec<(String, FolderIcon)>> = const { RefCell::new(Vec::new()) };
}

/// À appeler quand l'accent change.
pub fn set_accent(accent: gdk::RGBA) {
    FOLDERS.with_borrow(|folders| {
        for (_, icon) in folders {
            icon.imp().accent.set(accent);
            icon.invalidate_contents();
        }
    });
}

fn folder(glyph: Option<&str>, accent: gdk::RGBA) -> FolderIcon {
    let key = glyph.unwrap_or_default();
    FOLDERS.with_borrow_mut(|folders| {
        if let Some((_, icon)) = folders.iter().find(|(k, _)| k == key) {
            return icon.clone();
        }
        let icon: FolderIcon = glib::Object::new();
        icon.imp().accent.set(accent);
        if let (Some(name), Some(display)) = (glyph, gdk::Display::default()) {
            let paintable = gtk::IconTheme::for_display(&display).lookup_icon(
                name,
                &[],
                18,
                4,
                gtk::TextDirection::None,
                gtk::IconLookupFlags::empty(),
            );
            icon.imp().glyph.replace(Some(paintable));
        }
        folders.push((key.to_owned(), icon.clone()));
        icon
    })
}

/// Affiche l'icône de `entry` dans `image`.
pub fn show(image: &gtk::Image, entry: &Entry, accent: Option<gdk::RGBA>) {
    match (entry.is_dir(), accent) {
        (true, Some(accent)) => {
            let glyph = match location::folder_icon(&entry.file) {
                _ if entry.trash.is_some() => None,
                "folder-symbolic" | "folder-remote-symbolic" => None,
                name => Some(name),
            };
            image.set_paintable(Some(&folder(glyph, accent)));
        }
        _ => image.set_from_gicon(&themed(entry)),
    }
}

/// Icône du thème du système pour cet élément.
pub fn themed(entry: &Entry) -> gio::Icon {
    match entry.kind {
        Kind::Directory => gio::ThemedIcon::new("folder").upcast(),
        Kind::BrokenLink => gio::ThemedIcon::new("emblem-unreadable").upcast(),
        Kind::Mountable => gio::ThemedIcon::new("folder-remote").upcast(),
        Kind::File | Kind::Special => gio::content_type_get_icon(&entry.content_type),
    }
}
