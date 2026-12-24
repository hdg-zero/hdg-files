//! Interface `org.freedesktop.FileManager1` : « Afficher dans le dossier » des autres applications.

use adw::prelude::*;
use gtk::gio;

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

pub fn export(app: &adw::Application) {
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
                    if let Some(window) = app::state().windows.borrow().last() {
                        properties::show(&window.widget, files);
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
    gio::bus_own_name_on_connection(
        &connection,
        NAME,
        gio::BusNameOwnerFlags::NONE,
        |_, _| {},
        |_, _| tracing::debug!("{NAME} appartient à une autre application"),
    );
}
