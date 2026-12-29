//! Interface `org.freedesktop.FileManager1` : « Afficher dans le dossier » des autres applications.

use gio::prelude::*;

use crate::location::Location;
use crate::{app, properties};

const NAME: &str = "org.freedesktop.FileManager1";
const PATH: &str = "/org/freedesktop/FileManager1";
const XML: &str = r#"
<node>
  <interface name="org.freedesktop.FileManager1">
    <method name="ShowFolders">
      <arg type="as" name="URIs" direction="in"/>
      <arg type="s" name="StartupId" direction="in"/>
    </method>
    <method name="ShowItems">
      <arg type="as" name="URIs" direction="in"/>
      <arg type="s" name="StartupId" direction="in"/>
    </method>
    <method name="ShowItemProperties">
      <arg type="as" name="URIs" direction="in"/>
      <arg type="s" name="StartupId" direction="in"/>
    </method>
  </interface>
</node>"#;

pub fn export(app: &gio::Application) {
    let Some(connection) = app.dbus_connection() else {
        tracing::warn!("pas de bus de session : « Afficher dans le dossier » est indisponible");
        return;
    };
    let interface = gio::DBusNodeInfo::for_xml(XML).ok().and_then(|n| n.lookup_interface(NAME));
    let Some(interface) = interface else {
        tracing::error!("description D-Bus invalide");
        return;
    };
    let app = app.clone();
    let registered = connection
        .register_object(PATH, &interface)
        .method_call(move |_, _, _, _, method, parameters, invocation| {
            let Some((uris, _)) = parameters.get::<(Vec<String>, String)>() else {
                invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "Arguments attendus : (as, s)",
                );
                return;
            };
            // Évite que le service s'arrête avant l'ouverture de la fenêtre.
            let _hold = app.hold();
            let files: Vec<_> = uris.iter().map(|u| gio::File::for_uri(u)).collect();
            match method {
                "ShowItems" => app::show_items(&files),
                "ShowFolders" => {
                    let folders: Vec<_> = files.into_iter().map(Location::for_file).collect();
                    app::open_locations(&folders, true);
                }
                _ => {
                    app::show_items(&files);
                    let window = app::state().windows.borrow().last().cloned();
                    if let Some(window) = window {
                        properties::show(&window, files);
                    }
                }
            }
            invocation.return_value(None);
        })
        .build();
    if let Err(error) = registered {
        tracing::warn!(%error, "FileManager1 non exporté");
        return;
    }
    // Sans remplacer un autre gestionnaire déjà lancé : le nom sera obtenu à sa fermeture.
    call_bus(&connection, "RequestName", &(NAME, 0u32).to_variant(), |reply| {
        if reply != Some(NAME_ACQUIRED) {
            tracing::debug!("{NAME} appartient à une autre application");
        }
    });
}

/// Réponse de `RequestName` quand le nom est obtenu.
pub const NAME_ACQUIRED: u32 = 1;

/// Demande ou rend un nom au bus. `gio::bus_own_name` ferait la même chose, mais sa liaison Rust
/// interrompt le programme quand le bus s'arrête, donc à chaque fin de session.
pub fn call_bus(
    bus: &gio::DBusConnection,
    method: &str,
    arguments: &glib::Variant,
    done: impl FnOnce(Option<u32>) + 'static,
) {
    let name = "org.freedesktop.DBus";
    let (path, flags) = ("/org/freedesktop/DBus", gio::DBusCallFlags::NONE);
    let expected = glib::VariantTy::new("(u)").ok();
    let cancel = gio::Cancellable::NONE;
    bus.call(
        Some(name),
        path,
        name,
        method,
        Some(arguments),
        expected,
        flags,
        -1,
        cancel,
        |reply| {
            done(reply.ok().and_then(|reply| reply.child_value(0).get()));
        },
    );
}
