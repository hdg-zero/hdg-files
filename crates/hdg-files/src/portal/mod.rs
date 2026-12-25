//! Sélecteur de fichiers du bureau : service `org.freedesktop.impl.portal.FileChooser`.
//!
//! Il tourne dans son propre processus, lancé par D-Bus à la première demande : une panne ici ne
//! ferme pas le gestionnaire de fichiers, et inversement. Il s'arrête après un temps sans demande.

mod picker;
pub mod setup;
mod widgets;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::chooser::{self, Method, Request};
use hdg_files_core::config::Config;

use crate::dbus::{NAME_ACQUIRED, call_bus};
use crate::{actions, app};
pub use picker::Picker;

/// Classe des fenêtres du sélecteur, distincte de celle du gestionnaire de fichiers.
const APP_ID: &str = "io.github.hdg_zero.Files.Portal";
const DBUS: &str = "org.freedesktop.DBus";
const BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.hdg_files";
/// `RequestName` : ne pas attendre que le propriétaire actuel rende le nom.
const DO_NOT_QUEUE: u32 = 4;
const PATH: &str = "/org/freedesktop/portal/desktop";
const CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.impl.portal.Request";
const XML: &str = r#"
<node>
  <interface name="org.freedesktop.impl.portal.FileChooser">
    <method name="OpenFile">
      <arg type="o" name="handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="s" name="title" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="SaveFile">
      <arg type="o" name="handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="s" name="title" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
    <method name="SaveFiles">
      <arg type="o" name="handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="s" name="title" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
  </interface>
  <interface name="org.freedesktop.impl.portal.Request">
    <method name="Close"/>
    <signal name="Created"/>
    <property name="version" type="u" access="read"/>
  </interface>
</node>"#;
/// Version de `Request` qui apporte le signal `Created`.
const REQUEST_VERSION: u32 = 2;

/// Fin d'une demande, telle que la définit le portail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Response {
    Accepted = 0,
    Cancelled = 1,
    Ended = 2,
}

/// Une application hostile ne doit pas pouvoir couvrir l'écran de fenêtres.
const MAX_OPEN: usize = 20;
const IDLE: Duration = Duration::from_secs(300);
/// Entre l'abandon du nom et l'arrêt : le temps de recevoir une demande déjà en route.
const GRACE: Duration = Duration::from_secs(1);

struct Pending {
    sender: String,
    invocation: RefCell<Option<gio::DBusMethodInvocation>>,
    object: RefCell<Option<gio::RegistrationId>>,
    watch: RefCell<Option<gio::SignalSubscription>>,
    picker: RefCell<Option<Rc<Picker>>>,
}

struct Service {
    main_loop: glib::MainLoop,
    bus: gio::DBusConnection,
    request: gio::DBusInterfaceInfo,
    open: RefCell<HashMap<String, Rc<Pending>>>,
    idle: RefCell<Option<glib::SourceId>>,
    leaving: Cell<bool>,
}

/// Relance le programme avec les portails coupés pour GTK et libadwaita, ou rend `None` si c'est
/// déjà fait. Le portail attend ce service pour démarrer : le lui demander en retour, pour un
/// thème ou une préférence, bloquerait les deux jusqu'au délai de D-Bus.
pub fn without_portals() -> Option<glib::ExitCode> {
    const ADWAITA: &str = "ADW_DISABLE_PORTAL";
    if std::env::var_os(ADWAITA).is_some() {
        return None;
    }
    let mut debug = std::env::var("GDK_DEBUG").unwrap_or_default();
    if !debug.is_empty() {
        debug.push(',');
    }
    debug.push_str("no-portals");
    let program = std::env::current_exe().ok()?;
    // Modifier l'environnement du processus en cours demanderait du code non sûr. `exec` garde le
    // même numéro de processus, donc le suivi par systemd et D-Bus.
    let error = Command::new(program)
        .args(std::env::args_os().skip(1))
        .env(ADWAITA, "1")
        .env("GDK_DEBUG", debug)
        .exec();
    tracing::warn!(%error, "portails laissés actifs pour l'interface");
    None
}

/// Sans `GApplication` : au démarrage, celle de GTK interroge elle aussi le portail et l'attend.
pub fn run() -> glib::ExitCode {
    glib::set_prgname(Some(APP_ID));
    glib::set_application_name("Sélecteur de fichiers");
    if let Err(error) = adw::init() {
        tracing::error!("affichage indisponible : {error}");
        return glib::ExitCode::FAILURE;
    }
    gtk::Window::set_default_icon_name(app::APP_ID);
    let actions = gio::SimpleActionGroup::new();
    app::install_state(None, actions.upcast_ref(), load_config(), save_display);
    actions::setup_display(actions.upcast_ref());

    let main_loop = glib::MainLoop::new(None, false);
    if let Err(error) = Service::start(&main_loop) {
        tracing::error!("sélecteur de fichiers indisponible : {error}");
        return glib::ExitCode::FAILURE;
    }
    main_loop.run();
    app::state().save_config();
    glib::ExitCode::SUCCESS
}

/// Préférences du gestionnaire de fichiers, avec l'affichage propre au sélecteur.
fn load_config() -> Config {
    let (mut config, problem) = Config::load();
    if let Some(problem) = problem {
        tracing::warn!("préférences illisibles, valeurs par défaut utilisées : {problem}");
    }
    chooser::State::load().apply(&mut config);
    config
}

/// `config.toml` appartient au gestionnaire de fichiers : le sélecteur ne l'écrit jamais.
fn save_display(config: &Config) -> std::io::Result<()> {
    let mut state = chooser::State::load();
    state.remember_display(config);
    state.save()
}

impl Service {
    fn start(main_loop: &glib::MainLoop) -> Result<(), String> {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .map_err(|e| e.message().to_owned())?;
        let node = gio::DBusNodeInfo::for_xml(XML).map_err(|e| e.message().to_owned())?;
        let interface = |name| node.lookup_interface(name).ok_or("description D-Bus invalide");
        let service = Rc::new(Self {
            main_loop: main_loop.clone(),
            bus: bus.clone(),
            request: interface(REQUEST)?,
            open: RefCell::default(),
            idle: RefCell::default(),
            leaving: Cell::new(false),
        });
        let handler = Rc::clone(&service);
        bus.register_object(PATH, &interface(CHOOSER)?)
            .method_call(move |_, sender, _, _, method, parameters, invocation| {
                handler.call(sender.unwrap_or_default(), method, &parameters, invocation);
            })
            .build()
            .map_err(|e| e.message().to_owned())?;
        // En dernier : le nom annonce que l'objet est prêt.
        let lost = Rc::clone(&service);
        call_bus(&bus, "RequestName", &(BUS_NAME, DO_NOT_QUEUE).to_variant(), move |reply| {
            if reply != Some(NAME_ACQUIRED) {
                tracing::info!("{BUS_NAME} appartient déjà à un autre processus");
                lost.leave();
            }
        });
        service.wait_for_requests();
        Ok(())
    }

    fn call(
        self: &Rc<Self>,
        sender: &str,
        method: &str,
        parameters: &glib::Variant,
        invocation: gio::DBusMethodInvocation,
    ) {
        // GDBus a vérifié la signature d'après la description : ces lectures ne peuvent échouer
        // que si celle-ci change.
        let text = |i| parameters.child_value(i).str().unwrap_or_default().to_owned();
        let (handle, app_id, parent, title) = (text(0), text(1), text(2), text(3));
        let method = Method::from_name(method);
        let (Some(method), true) = (method, self.open.borrow().len() < MAX_OPEN) else {
            answer(invocation, Response::Ended, &chooser::empty_results());
            return;
        };
        let request = Request::parse(method, &app_id, &title, &parameters.child_value(4));
        let pending = Rc::new(Pending {
            sender: sender.to_owned(),
            invocation: RefCell::new(Some(invocation)),
            object: RefCell::default(),
            watch: RefCell::default(),
            picker: RefCell::default(),
        });
        if let Err(error) = self.export(&handle, &pending) {
            // Une demande ouverte porte déjà cet identifiant : elle reste intacte.
            tracing::warn!(%error, "demande refusée");
            if let Some(invocation) = pending.invocation.take() {
                answer(invocation, Response::Ended, &chooser::empty_results());
            }
            return;
        }
        if let Some(timer) = self.idle.take() {
            timer.remove();
        }
        self.open.borrow_mut().insert(handle.clone(), pending);

        let service = Rc::clone(self);
        glib::spawn_future_local(async move {
            app::state().replace_config(load_config());
            let last =
                request.app_id.as_deref().and_then(|a| chooser::State::load().last_folder(a));
            // Hors du thread principal : un partage injoignable figerait les autres demandes.
            let (request, folder) = gio::spawn_blocking(move || {
                let folder = request.start_folder(last);
                (request, folder)
            })
            .await
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            // Fermée pendant la lecture.
            let Some(pending) = service.open.borrow().get(&handle).cloned() else { return };
            let picker = Picker::open(request, folder, &parent, {
                let (service, handle) = (Rc::downgrade(&service), handle.clone());
                move |response, results| {
                    if let Some(service) = service.upgrade() {
                        service.finish(&handle, response, results);
                    }
                }
            });
            pending.picker.replace(Some(picker));
        });
    }

    /// Publie l'objet qui permet au portail de fermer la fenêtre.
    fn export(self: &Rc<Self>, handle: &str, pending: &Rc<Pending>) -> Result<(), glib::Error> {
        let (service, path) = (Rc::downgrade(self), handle.to_owned());
        let object = self
            .bus
            .register_object(handle, &self.request)
            .method_call(move |_, sender, _, _, _, _, invocation| {
                let Some(service) = service.upgrade() else { return };
                // Seul l'auteur de la demande peut l'interrompre.
                let owner = service.open.borrow().get(&path).map(|p| p.sender.clone());
                if owner.as_deref() != sender {
                    invocation.return_dbus_error(
                        "org.freedesktop.DBus.Error.AccessDenied",
                        "Cette demande appartient à une autre application",
                    );
                    return;
                }
                service.finish(&path, Response::Ended, &chooser::empty_results());
                invocation.return_value(None);
            })
            .property(|_, _, _, _, _| REQUEST_VERSION.to_variant())
            .build()?;
        pending.object.replace(Some(object));
        // L'appelant s'est arrêté : personne ne lira plus la réponse.
        let (service, path) = (Rc::downgrade(self), handle.to_owned());
        let watch = self.bus.subscribe_to_signal(
            Some(DBUS),
            Some(DBUS),
            Some("NameOwnerChanged"),
            None,
            Some(&pending.sender),
            gio::DBusSignalFlags::NONE,
            move |_| {
                if let Some(service) = service.upgrade() {
                    service.finish(&path, Response::Ended, &chooser::empty_results());
                }
            },
        );
        pending.watch.replace(Some(watch));
        self.bus.emit_signal(Some(&pending.sender), handle, REQUEST, "Created", None)
    }

    /// Répond une seule fois, ferme la fenêtre et oublie la demande.
    fn finish(self: &Rc<Self>, handle: &str, response: Response, results: &glib::Variant) {
        let Some(pending) = self.open.borrow_mut().remove(handle) else { return };
        if let Some(object) = pending.object.take()
            && let Err(error) = self.bus.unregister_object(object)
        {
            tracing::debug!(%error, "demande déjà retirée");
        }
        pending.watch.take();
        if let Some(invocation) = pending.invocation.take() {
            answer(invocation, response, results);
        }
        if let Some(picker) = pending.picker.take() {
            picker.close();
        }
        if self.open.borrow().is_empty() {
            if self.leaving.get() {
                self.leave();
            } else {
                self.wait_for_requests();
            }
        }
    }

    fn wait_for_requests(self: &Rc<Self>) {
        // Réglable pour les tests.
        let delay = std::env::var("HDG_FILES_PORTAL_IDLE")
            .ok()
            .and_then(|text| text.parse().ok())
            .map_or(IDLE, Duration::from_secs);
        let service = Rc::clone(self);
        let timer = glib::timeout_add_local_once(delay, move || {
            service.idle.take();
            // Le nom d'abord : dès maintenant, une nouvelle demande lance un nouveau processus.
            call_bus(&service.bus, "ReleaseName", &(BUS_NAME,).to_variant(), |_| {});
            glib::timeout_add_local_once(GRACE, move || service.leave());
        });
        if let Some(old) = self.idle.replace(Some(timer)) {
            old.remove();
        }
    }

    /// Quitte maintenant, ou à la fin de la dernière demande ouverte.
    fn leave(&self) {
        self.leaving.set(true);
        if self.open.borrow().is_empty() {
            self.main_loop.quit();
        }
    }
}

fn answer(invocation: gio::DBusMethodInvocation, response: Response, results: &glib::Variant) {
    let parameters =
        glib::Variant::tuple_from_iter([(response as u32).to_variant(), results.clone()]);
    invocation.return_value(Some(&parameters));
}
