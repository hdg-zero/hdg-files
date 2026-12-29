//! Lien avec l'interface Qt Quick : un processus Quickshell et une socket privée.
//!
//! L'interface affiche ; ce programme décide. Chaque ligne échangée est un objet JSON : l'état
//! descend, des demandes précises remontent (voir `protocol`). Si l'interface s'arrête par
//! accident, elle est relancée et reçoit de nouveau tout l'état : aucune opération n'est perdue.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::protocol::Request;
use crate::{app, theme};

/// Dossiers installés par le paquet, à côté du programme.
const UI: &str = "share/hdg-files/ui";
const MODULES: &str = "lib/hdg-files/qml";
/// Une interface qui s'arrête plus tôt n'a jamais marché : la relancer bouclerait.
const MIN_LIFE: Duration = Duration::from_secs(3);

pub struct Bridge {
    folder: tempfile::TempDir,
    process: gio::Subprocess,
    lines: RefCell<Option<mpsc::Sender<String>>>,
    started: Instant,
    /// Fermeture demandée, et non une panne.
    closing: Cell<bool>,
}

/// Fenêtre à charger : le gestionnaire et le sélecteur n'ont pas la même classe de fenêtre.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Manager,
    Portal,
}

impl Shell {
    fn file(self) -> &'static str {
        match self {
            Self::Manager => "shell.qml",
            Self::Portal => "portal.qml",
        }
    }
}

/// `variable`, sinon le dossier installé, sinon celui des sources pour un programme de `target/`.
fn locate(variable: &str, installed: &str, source: &str) -> PathBuf {
    if let Some(folder) = std::env::var_os(variable) {
        return folder.into();
    }
    let binary = std::env::current_exe().unwrap_or_default();
    let beside = binary.ancestors().nth(2).unwrap_or(Path::new("/usr")).join(installed);
    if beside.is_dir() {
        return beside;
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(source)
}

impl Bridge {
    /// Lance l'interface. Elle se connecte, puis demande tout l'état.
    pub fn start(shell: Shell) -> Result<Rc<Self>, String> {
        let text = |e: std::io::Error| e.to_string();
        // Dossier 0700 : personne d'autre ne peut se connecter.
        let folder = tempfile::Builder::new()
            .prefix("hdg-files-")
            .tempdir_in(glib::user_runtime_dir())
            .map_err(text)?;
        theme::write_icons(folder.path(), &app::state().config.borrow()).map_err(text)?;
        let socket = folder.path().join("pont");
        let listener = UnixListener::bind(&socket).map_err(text)?;

        let ui = locate("HDG_FILES_UI", UI, "crates/hdg-files/ui");
        let modules = locate("HDG_FILES_QML", MODULES, "target/qml");
        let verbose = std::env::var_os("HDG_FILES_LOG").is_some();
        let flags = if verbose {
            gio::SubprocessFlags::NONE
        } else {
            gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE
        };
        let launcher = gio::SubprocessLauncher::new(flags);
        // Le journal de l'interface va avec le nôtre.
        if verbose && let Ok(log) = std::io::stderr().as_fd().try_clone_to_owned() {
            launcher.take_stdout_fd(Some(log));
        }
        launcher.setenv("HDG_FILES_SOCKET", &socket, true);
        let mut path = modules.into_os_string();
        for name in ["QML_IMPORT_PATH", "QML2_IMPORT_PATH"] {
            if let Some(old) = std::env::var_os(name) {
                path.push(":");
                path.push(old);
            }
        }
        launcher.setenv("QML_IMPORT_PATH", path, true);
        let arguments: [OsString; 3] =
            ["quickshell".into(), "--path".into(), ui.join(shell.file()).into()];
        let arguments: Vec<&std::ffi::OsStr> = arguments.iter().map(OsString::as_os_str).collect();
        if glib::find_program_in_path("quickshell").is_none() {
            return Err("le programme quickshell est introuvable".into());
        }
        let process = launcher.spawn(&arguments).map_err(|e| e.message().to_owned())?;

        let (requests, received) = async_channel::unbounded::<Incoming>();
        std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else { return };
            // Une seule interface par pont : l'adresse disparaît dès qu'elle est prise.
            drop(listener);
            let _ = std::fs::remove_file(&socket);
            read(stream, &requests);
        });
        let bridge = Rc::new(Self {
            folder,
            process,
            lines: RefCell::default(),
            started: Instant::now(),
            closing: Cell::new(false),
        });
        let weak = Rc::downgrade(&bridge);
        glib::spawn_future_local(async move {
            while let Ok(incoming) = received.recv().await {
                let Some(bridge) = weak.upgrade() else { return };
                match incoming {
                    Incoming::Ready(sender) => {
                        bridge.lines.replace(Some(sender));
                    }
                    Incoming::Line(line) => match Request::parse(&line) {
                        Ok(request) => app::handle(request),
                        Err(error) => tracing::warn!("demande refusée : {error}"),
                    },
                }
            }
        });
        let weak = Rc::downgrade(&bridge);
        let process = bridge.process.clone();
        glib::spawn_future_local(async move {
            let _ = process.wait_future().await;
            if let Some(bridge) = weak.upgrade()
                && !bridge.closing.get()
            {
                app::interface_lost(bridge.started.elapsed() > MIN_LIFE);
            }
        });
        Ok(bridge)
    }

    /// Envoie un message. Sans interface connectée il est perdu : elle demandera tout l'état.
    pub fn send(&self, message: &impl Serialize) {
        let lines = self.lines.borrow();
        let Some(lines) = &*lines else { return };
        match serde_json::to_string(message) {
            Ok(mut line) => {
                line.push('\n');
                let _ = lines.send(line);
            }
            Err(error) => tracing::error!(%error, "message non envoyé"),
        }
    }

    /// Dossier privé de l'interface : icônes teintées et images d'aperçu.
    pub fn folder(&self) -> &Path {
        self.folder.path()
    }

    /// Ferme l'interface. Rien ne tourne quand la dernière fenêtre est fermée.
    pub fn stop(&self) {
        self.closing.set(true);
        self.lines.take();
        self.process.send_signal(rustix::process::Signal::TERM.as_raw());
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop();
    }
}

enum Incoming {
    Ready(mpsc::Sender<String>),
    Line(String),
}

/// Lit les demandes. L'écriture a son propre thread : une interface occupée ne bloque rien.
fn read(stream: UnixStream, requests: &async_channel::Sender<Incoming>) {
    let Ok(mut output) = stream.try_clone() else { return };
    let (sender, lines) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        while let Ok(line) = lines.recv() {
            if output.write_all(line.as_bytes()).is_err() {
                return;
            }
        }
        let _ = output.shutdown(std::net::Shutdown::Both);
    });
    if requests.send_blocking(Incoming::Ready(sender)).is_err() {
        return;
    }
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { return };
        if requests.send_blocking(Incoming::Line(line)).is_err() {
            return;
        }
    }
}

/// Adresse `file://` d'un fichier que l'interface doit afficher.
pub fn image_url(path: &Path) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_encode};
    const KEEP: &AsciiSet = &NON_ALPHANUMERIC.remove(b'/').remove(b'.').remove(b'-').remove(b'_');
    format!("file://{}", percent_encode(path.as_os_str().as_bytes(), KEEP))
}
