//! Portail FileTransfer : échange de fichiers avec une application isolée (Flatpak).
//!
//! Toutes ces fonctions attendent une réponse de D-Bus : jamais dans le thread de l'interface,
//! sauf [`is_available`] qui n'interroge que le bus.

use std::os::fd::AsFd;
use std::path::PathBuf;

use gio::prelude::*;
use glib::{Variant, VariantTy};
use hdg_files_core::ops::native_path;
use rustix::fs::{Mode, OFlags};

pub const MIME: &str = "application/vnd.portal.filetransfer";
const NAME: &str = "org.freedesktop.portal.Documents";
const PATH: &str = "/org/freedesktop/portal/documents";
const INTERFACE: &str = "org.freedesktop.portal.FileTransfer";
/// Au-delà, seules les adresses sont échangées.
const MAX_FILES: usize = 500;
/// Descripteurs par message.
const BATCH: usize = 16;
const TIMEOUT: i32 = 2000;

fn bus() -> Option<gio::DBusConnection> {
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()
}

/// Le portail tourne-t-il ? Il n'est pas lancé pour cela : sans lui, aucune application isolée.
pub fn is_available() -> bool {
    let reply = bus().and_then(|bus| {
        bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            Some(&(NAME,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            100,
            gio::Cancellable::NONE,
        )
        .ok()
    });
    reply.and_then(|r| r.child_value(0).get::<bool>()).unwrap_or(false)
}

fn call(
    bus: &gio::DBusConnection,
    method: &str,
    parameters: &Variant,
    files: Option<&gio::UnixFDList>,
) -> Option<Variant> {
    bus.call_with_unix_fd_list_sync(
        Some(NAME),
        PATH,
        INTERFACE,
        method,
        Some(parameters),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        TIMEOUT,
        files,
        gio::Cancellable::NONE,
    )
    .map(|(reply, _)| reply)
    .inspect_err(|error| tracing::debug!(%error, "portail FileTransfer"))
    .ok()
}

fn options(writable: bool) -> Variant {
    let options = glib::VariantDict::new(None);
    if writable {
        options.insert("writable", true);
    }
    options.end()
}

/// Met des fichiers locaux à disposition et renvoie la clé à transmettre.
pub fn share(files: &[gio::File]) -> Option<String> {
    if files.len() > MAX_FILES || !is_available() {
        return None;
    }
    let paths: Vec<PathBuf> = files.iter().map(native_path).collect::<Option<_>>()?;
    let bus = bus()?;
    let parameters = Variant::tuple_from_iter([options(true)]);
    let key: String = call(&bus, "StartTransfer", &parameters, None)?.child_value(0).get()?;
    for batch in paths.chunks(BATCH) {
        let list = gio::UnixFDList::new();
        let mut handles = Vec::new();
        for path in batch {
            let flags = OFlags::PATH | OFlags::CLOEXEC;
            let file = rustix::fs::open(path, flags, Mode::empty()).ok()?;
            handles.push(glib::variant::Handle(list.append(file.as_fd()).ok()?));
        }
        let parameters = Variant::tuple_from_iter([
            key.to_variant(),
            Variant::array_from_iter_with_type(
                VariantTy::HANDLE,
                handles.iter().map(ToVariant::to_variant),
            ),
            options(false),
        ]);
        call(&bus, "AddFiles", &parameters, Some(&list))?;
    }
    Some(key)
}

/// Chemins des fichiers qu'une application isolée met à disposition.
pub fn retrieve(key: &str) -> Option<Vec<PathBuf>> {
    let parameters = Variant::tuple_from_iter([key.to_variant(), options(false)]);
    let reply = call(&bus()?, "RetrieveFiles", &parameters, None)?;
    let paths: Vec<String> = reply.child_value(0).get()?;
    Some(paths.into_iter().map(PathBuf::from).filter(|p| p.is_absolute()).collect())
}
