//! Presse-papiers compatible avec Nautilus, Nemo, Thunar et Dolphin.

use std::collections::HashSet;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use hdg_files_core::ops::native_path;

use crate::app::{self, Event};

const GNOME: &str = "x-special/gnome-copied-files";
const KDE_CUT: &str = "application/x-kde-cutselection";

pub enum Content {
    Files {
        files: Vec<gio::File>,
        cut: bool,
    },
    /// Image copiée depuis une autre application, en PNG.
    Image(glib::Bytes),
    Nothing,
}

pub fn set_files(files: &[gio::File], cut: bool) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let uris: Vec<String> = files.iter().map(|f| f.uri().into()).collect();
    let gnome = format!("{}\n{}", if cut { "cut" } else { "copy" }, uris.join("\n"));
    let mut providers = vec![
        gdk::ContentProvider::for_bytes(GNOME, &glib::Bytes::from_owned(gnome.into_bytes())),
        files_provider(files),
    ];
    if cut {
        providers.push(gdk::ContentProvider::for_bytes(KDE_CUT, &glib::Bytes::from_static(b"1")));
    }
    let provider = gdk::ContentProvider::new_union(&providers);
    if let Err(error) = display.clipboard().set_content(Some(&provider)) {
        tracing::warn!(%error, "presse-papiers indisponible");
        return;
    }
    app::state().cut.replace(if cut { uris.into_iter().collect() } else { HashSet::new() });
    app::emit(&Event::Clipboard);
}

/// Contenu d'un glisser-déposer ou du presse-papiers : `GdkFileList` se convertit lui-même en
/// `text/uri-list` et, pour les applications isolées, en transfert par portail.
pub fn files_provider(files: &[gio::File]) -> gdk::ContentProvider {
    gdk::ContentProvider::for_value(&gdk::FileList::from_array(files).to_value())
}

pub fn set_text(text: &str) {
    if let Some(display) = gdk::Display::default() {
        display.clipboard().set_text(text);
    }
}

/// Chemins, un par ligne ; adresses pour ce qui n'est pas local.
pub fn paths_text(files: &[gio::File]) -> String {
    let lines: Vec<String> = files
        .iter()
        .map(|f| {
            native_path(f).map_or_else(|| f.uri().into(), |p| p.to_string_lossy().into_owned())
        })
        .collect();
    lines.join("\n")
}

/// Peut-on coller quelque chose ?
pub fn has_content() -> bool {
    gdk::Display::default().is_some_and(|d| {
        let formats = d.clipboard().formats();
        formats.contains_type(gdk::FileList::static_type())
            || formats.contain_mime_type(GNOME)
            || formats.contain_mime_type("text/uri-list")
            || formats.contain_mime_type("image/png")
    })
}

pub async fn read() -> Content {
    let Some(display) = gdk::Display::default() else {
        return Content::Nothing;
    };
    let clipboard = display.clipboard();
    let formats = clipboard.formats();
    if formats.contain_mime_type(GNOME)
        && let Some(data) = read_mime(&clipboard, GNOME).await
        && let Some(content) = parse_gnome(&data)
    {
        return content;
    }
    let value =
        clipboard.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await;
    if let Ok(list) = value.map_err(|_| ()).and_then(|v| v.get::<gdk::FileList>().map_err(|_| ())) {
        let cut = formats.contain_mime_type(KDE_CUT)
            && read_mime(&clipboard, KDE_CUT).await.is_some_and(|d| d.starts_with(b"1"));
        return Content::Files { files: list.files(), cut };
    }
    if formats.contain_mime_type("image/png")
        && let Some(data) = read_mime(&clipboard, "image/png").await
    {
        return Content::Image(data);
    }
    Content::Nothing
}

async fn read_mime(clipboard: &gdk::Clipboard, mime: &str) -> Option<glib::Bytes> {
    let (stream, _) = clipboard.read_future(&[mime], glib::Priority::DEFAULT).await.ok()?;
    let output = gio::MemoryOutputStream::new_resizable();
    let flags =
        gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET;
    output.splice_future(&stream, flags, glib::Priority::DEFAULT).await.ok()?;
    Some(output.steal_as_bytes())
}

fn parse_gnome(data: &[u8]) -> Option<Content> {
    let text = std::str::from_utf8(data).ok()?.trim_end_matches('\0');
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let cut = match lines.next()? {
        "cut" => true,
        "copy" => false,
        _ => return None,
    };
    let files: Vec<_> = lines.map(gio::File::for_uri).collect();
    (!files.is_empty()).then_some(Content::Files { files, cut })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_nautilus_format() {
        let Some(Content::Files { files, cut }) = parse_gnome(b"cut\nfile:///a%20b\nfile:///c\0")
        else {
            panic!("format refusé");
        };
        assert!(cut);
        assert_eq!(files[0].path().unwrap(), std::path::PathBuf::from("/a b"));
        assert_eq!(files.len(), 2);
        assert!(parse_gnome(b"file:///a").is_none());
        assert!(parse_gnome(b"copy\n").is_none());
    }
}
