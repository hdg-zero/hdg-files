//! Presse-papiers compatible avec Nautilus, Nemo, Thunar et Dolphin.
//!
//! Qt Quick ne sait échanger que du texte. Ce programme parle donc lui-même au compositeur, par le
//! protocole « data control » : `ext-data-control-v1`, ou son ancêtre `wlr-data-control-v1`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gio::prelude::*;
use hdg_files_core::ops::native_path;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::pipe::PipeFlags;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};

use crate::app::{self, Event};
use crate::transfer;

const GNOME: &str = "x-special/gnome-copied-files";
const URIS: &str = "text/uri-list";
const KDE_CUT: &str = "application/x-kde-cutselection";
const TEXT: &str = "text/plain;charset=utf-8";
/// Reconnaît le contenu mis ici, même repris par un gestionnaire de presse-papiers.
const OURS: &str = "application/x-hdg-files";
const PNG: &str = "image/png";

/// Une application qui ne finit pas d'écrire ne retient pas un collage au-delà.
const READ_WAIT: Duration = Duration::from_secs(10);
/// Une capture d'écran tient largement ; au-delà, le contenu est refusé.
const MAX_BYTES: usize = 256 * 1024 * 1024;

pub enum Content {
    Files {
        files: Vec<gio::File>,
        cut: bool,
    },
    /// Image copiée depuis une autre application, en PNG.
    Image(Vec<u8>),
    Nothing,
}

/// Contenu proposé aux autres applications, par type.
type Formats = Arc<Vec<(&'static str, Data)>>;

enum Data {
    Bytes(Vec<u8>),
    /// Clé du portail, demandée au moment du collage.
    Transfer(Vec<String>),
}

/// Contenu proposé par une application, ou par celle-ci.
#[derive(Clone)]
struct Offer {
    types: Vec<String>,
    receive: Arc<dyn Fn(String, OwnedFd) + Send + Sync>,
}

type Publish = Box<dyn Fn(Option<Formats>) + Send>;

enum Message {
    Ready(Publish),
    Changed(Option<Offer>),
}

#[derive(Default)]
pub struct Clipboard {
    publish: RefCell<Option<Publish>>,
    offer: RefCell<Option<Offer>>,
}

/// Se connecte au compositeur et suit le presse-papiers jusqu'à la fin du programme.
pub fn watch() {
    let (sender, receiver) = async_channel::unbounded();
    std::thread::spawn(move || {
        if let Err(error) = follow(&sender) {
            tracing::warn!("presse-papiers indisponible : {error}");
        }
    });
    glib::spawn_future_local(async move {
        while let Ok(message) = receiver.recv().await {
            let state = app::state();
            match message {
                Message::Ready(publish) => {
                    state.clipboard.publish.replace(Some(publish));
                }
                Message::Changed(offer) => {
                    // Une autre application a pris la main : plus rien n'est coupé ici.
                    if !offer.as_ref().is_some_and(|o| o.types.iter().any(|t| t == OURS)) {
                        state.cut.borrow_mut().clear();
                    }
                    state.clipboard.offer.replace(offer);
                    app::emit(&Event::Clipboard);
                }
            }
        }
    });
}

fn publish(formats: Option<Formats>) -> bool {
    let state = app::state();
    let publish = state.clipboard.publish.borrow();
    let Some(publish) = &*publish else { return false };
    publish(formats);
    true
}

/// Copie ou coupe des fichiers. `false` si le presse-papiers est indisponible.
pub fn set_files(files: &[gio::File], cut: bool) -> bool {
    let uris: Vec<String> = files.iter().map(|f| f.uri().into()).collect();
    let bytes = |text: String| Data::Bytes(text.into_bytes());
    let gnome = format!("{}\n{}", if cut { "cut" } else { "copy" }, uris.join("\n"));
    let mut formats = vec![
        (GNOME, bytes(gnome)),
        (URIS, bytes(uris.iter().map(|u| format!("{u}\r\n")).collect())),
        (TEXT, bytes(paths_text(files))),
        (OURS, bytes("1".into())),
    ];
    if cut {
        formats.push((KDE_CUT, bytes("1".into())));
    }
    if transfer::is_available() && files.iter().all(|f| native_path(f).is_some()) {
        formats.push((transfer::MIME, Data::Transfer(uris.clone())));
    }
    let done = publish(Some(Arc::new(formats)));
    if done {
        let state = app::state();
        state.cut.replace(if cut { uris.into_iter().collect() } else { HashSet::new() });
        app::emit(&Event::Clipboard);
    }
    done
}

pub fn set_text(text: &str) -> bool {
    app::state().cut.borrow_mut().clear();
    let data = |mime| (mime, Data::Bytes(text.as_bytes().to_vec()));
    publish(Some(Arc::new(vec![data(TEXT), data("text/plain"), data("UTF8_STRING")])))
}

/// Vide le presse-papiers.
pub fn clear() {
    publish(None);
    app::state().cut.borrow_mut().clear();
    app::emit(&Event::Clipboard);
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
    let state = app::state();
    let offer = state.clipboard.offer.borrow();
    offer.as_ref().is_some_and(|offer| {
        [GNOME, URIS, PNG, transfer::MIME].iter().any(|t| offer.types.iter().any(|o| o == t))
    })
}

pub async fn read() -> Content {
    let offer = app::state().clipboard.offer.borrow().clone();
    let Some(offer) = offer else { return Content::Nothing };
    let has = |mime: &str| offer.types.iter().any(|t| t == mime);
    let read = |mime: &'static str| {
        let offer = offer.clone();
        async move {
            let data = gio::spawn_blocking(move || read_mime(&offer, mime)).await;
            data.ok().flatten()
        }
    };
    if has(GNOME)
        && let Some(content) = read(GNOME).await.as_deref().and_then(parse_gnome)
    {
        return content;
    }
    // Une application isolée voit d'autres chemins : seuls ceux du portail sont bons.
    if has(transfer::MIME)
        && let Some(key) = read(transfer::MIME).await.and_then(|d| String::from_utf8(d).ok())
    {
        let key = key.trim_end_matches('\0').to_owned();
        let paths = gio::spawn_blocking(move || transfer::retrieve(&key)).await.ok().flatten();
        if let Some(paths) = paths.filter(|p| !p.is_empty()) {
            let files = paths.iter().map(gio::File::for_path).collect();
            return Content::Files { files, cut: false };
        }
    }
    if has(URIS)
        && let Some(files) = read(URIS).await.as_deref().and_then(parse_uris)
    {
        let cut = has(KDE_CUT) && read(KDE_CUT).await.is_some_and(|d| d.starts_with(b"1"));
        return Content::Files { files, cut };
    }
    if has(PNG)
        && let Some(data) = read(PNG).await.filter(|d| !d.is_empty())
    {
        return Content::Image(data);
    }
    Content::Nothing
}

fn read_mime(offer: &Offer, mime: &str) -> Option<Vec<u8>> {
    let (reader, writer) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC).ok()?;
    (offer.receive)(mime.to_owned(), writer);
    let end = Instant::now() + READ_WAIT;
    let mut file = std::fs::File::from(reader);
    let (mut data, mut buffer) = (Vec::new(), vec![0; 64 * 1024]);
    loop {
        let left = end.checked_duration_since(Instant::now())?;
        let left = Timespec::try_from(left).ok()?;
        if poll(&mut [PollFd::new(&file, PollFlags::IN)], Some(&left)).ok()? == 0 {
            return None;
        }
        match file.read(&mut buffer).ok()? {
            0 => return Some(data),
            n => data.extend_from_slice(&buffer[..n]),
        }
        if data.len() > MAX_BYTES {
            return None;
        }
    }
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

fn parse_uris(data: &[u8]) -> Option<Vec<gio::File>> {
    let text = std::str::from_utf8(data).ok()?.trim_end_matches('\0');
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    // Un navigateur propose aussi l'adresse d'une page : ce n'est pas un fichier.
    let web = |l: &&str| l.starts_with("http:") || l.starts_with("https:");
    let files: Vec<_> = lines.filter(|l| !web(l)).map(gio::File::for_uri).collect();
    (!files.is_empty()).then_some(files)
}

// ── Protocole ─────────────────────────────────────────────────────────────────────────────────

struct Follower {
    sender: async_channel::Sender<Message>,
}

impl Dispatch<WlRegistry, GlobalListContents> for Follower {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(Follower: ignore WlSeat);

/// Écrit dans un thread à part : le destinataire peut lire lentement.
fn write(formats: &Formats, mime: &str, fd: OwnedFd) {
    let (formats, mime) = (Arc::clone(formats), mime.to_owned());
    std::thread::spawn(move || {
        let Some((_, data)) = formats.iter().find(|(m, _)| *m == mime) else { return };
        let mut output = std::fs::File::from(fd);
        let _ = match data {
            Data::Bytes(bytes) => output.write_all(bytes),
            Data::Transfer(uris) => {
                let files: Vec<_> = uris.iter().map(|u| gio::File::for_uri(u)).collect();
                match transfer::share(&files) {
                    Some(key) => output.write_all(key.as_bytes()),
                    None => Ok(()),
                }
            }
        };
    });
}

fn follow(sender: &async_channel::Sender<Message>) -> Result<(), String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let connection = Connection::connect_to_env().map_err(|e| text(&e))?;
    let (globals, mut queue) =
        registry_queue_init::<Follower>(&connection).map_err(|e| text(&e))?;
    let handle = queue.handle();
    let seat: WlSeat = globals.bind(&handle, 1..=1, ()).map_err(|e| text(&e))?;
    let publish = if let Ok(manager) = globals.bind(&handle, 1..=1, ()) {
        ext::start(connection.clone(), &handle, manager, &seat)
    } else {
        let manager = globals.bind(&handle, 1..=2, ()).map_err(|e| text(&e))?;
        wlr::start(connection.clone(), &handle, manager, &seat)
    };
    let mut follower = Follower { sender: sender.clone() };
    let _ = sender.send_blocking(Message::Ready(publish));
    loop {
        queue.blocking_dispatch(&mut follower).map_err(|e| text(&e))?;
    }
}

/// Les deux versions du protocole ont les mêmes échanges, sous des noms différents.
macro_rules! data_control {
    ($name:ident, $($root:ident)::+, $manager:ident :: $Manager:ident, $device:ident :: $Device:ident,
     $source:ident :: $Source:ident, $offer:ident :: $Offer:ident) => {
        mod $name {
            use super::*;
            use $($root)::+::{
                $device::{self, $Device}, $manager::$Manager, $offer::{self, $Offer},
                $source::{self, $Source},
            };

            pub fn start(
                connection: Connection,
                handle: &QueueHandle<Follower>,
                manager: $Manager,
                seat: &WlSeat,
            ) -> Publish {
                let device = manager.get_data_device(seat, handle, ());
                let handle = handle.clone();
                Box::new(move |formats| {
                    let source = formats.map(|formats| {
                        let source = manager.create_data_source(&handle, Arc::clone(&formats));
                        for (mime, _) in formats.iter() {
                            source.offer((*mime).to_owned());
                        }
                        source
                    });
                    device.set_selection(source.as_ref());
                    let _ = connection.flush();
                })
            }

            wayland_client::delegate_noop!(Follower: ignore $Manager);

            impl Dispatch<$Device, ()> for Follower {
                fn event(
                    follower: &mut Self,
                    device: &$Device,
                    event: $device::Event,
                    (): &(),
                    connection: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    match event {
                        $device::Event::Selection { id } => {
                            let offer = id.map(|offer| {
                                let types = offer.data::<Mutex<Vec<String>>>().map(|types| {
                                    types.lock().unwrap_or_else(PoisonError::into_inner).clone()
                                });
                                let guard = Guard(offer);
                                let connection = connection.clone();
                                Offer {
                                    types: types.unwrap_or_default(),
                                    receive: Arc::new(move |mime, fd| {
                                        guard.0.receive(mime, fd.as_fd());
                                        let _ = connection.flush();
                                    }),
                                }
                            });
                            let _ = follower.sender.send_blocking(Message::Changed(offer));
                        }
                        // La sélection au bouton du milieu ne sert pas aux fichiers.
                        $device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
                        $device::Event::Finished => device.destroy(),
                        _ => {}
                    }
                }

                event_created_child!(Follower, $Device, [
                    $device::EVT_DATA_OFFER_OPCODE => ($Offer, Mutex::default()),
                ]);
            }

            /// Libère l'offre quand plus personne ne peut la lire.
            struct Guard($Offer);

            impl Drop for Guard {
                fn drop(&mut self) {
                    self.0.destroy();
                }
            }

            impl Dispatch<$Offer, Mutex<Vec<String>>> for Follower {
                fn event(
                    _: &mut Self,
                    _: &$Offer,
                    event: $offer::Event,
                    types: &Mutex<Vec<String>>,
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    if let $offer::Event::Offer { mime_type } = event {
                        types.lock().unwrap_or_else(PoisonError::into_inner).push(mime_type);
                    }
                }
            }

            impl Dispatch<$Source, Formats> for Follower {
                fn event(
                    _: &mut Self,
                    source: &$Source,
                    event: $source::Event,
                    formats: &Formats,
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    match event {
                        $source::Event::Send { mime_type, fd } => write(formats, &mime_type, fd),
                        $source::Event::Cancelled => source.destroy(),
                        _ => {}
                    }
                }
            }
        }
    };
}

data_control!(
    ext,
    wayland_protocols::ext::data_control::v1::client,
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_source_v1::ExtDataControlSourceV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1
);
data_control!(
    wlr,
    wayland_protocols_wlr::data_control::v1::client,
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
    zwlr_data_control_source_v1::ZwlrDataControlSourceV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1
);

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

    #[test]
    fn reads_uri_lists() {
        let files = parse_uris(b"# note\r\nfile:///a%20b\r\nsmb://nas/x\r\n").unwrap();
        assert_eq!(files.len(), 2);
        assert!(parse_uris(b"https://example.org/\r\n").is_none());
    }
}
