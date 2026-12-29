//! hdg-files : gestionnaire de fichiers pour Arch Linux et Hyprland.

mod actions;
mod app;
mod bridge;
mod clipboard;
mod dbus;
mod default_app;
mod dialogs;
mod drops;
mod jobs;
mod launch;
mod location;
mod menus;
mod page;
mod pathbar;
mod portal;
mod preview;
mod properties;
mod protocol;
mod recent;
mod sidebar;
mod theme;
mod thumbs;
mod transfer;
mod window;

use clap::Parser;

/// Gestionnaire de fichiers pour Arch Linux et Hyprland.
#[derive(Debug, Parser)]
#[command(version, about, disable_help_subcommand = true)]
pub struct Args {
    /// Dossiers à ouvrir, chemins ou adresses (smb://, trash:///, recent:///…)
    #[arg(value_name = "EMPLACEMENT")]
    pub locations: Vec<String>,

    /// Ouvre toujours une nouvelle fenêtre
    #[arg(short = 'w', long)]
    pub new_window: bool,

    /// Ouvre le dossier parent et sélectionne l'élément
    #[arg(short, long)]
    pub select: bool,

    /// Ferme toutes les fenêtres
    #[arg(short, long)]
    pub quit: bool,

    /// Définit hdg-files comme gestionnaire de fichiers par défaut, puis quitte
    #[arg(long, conflicts_with_all = ["locations", "new_window", "select", "quit"])]
    pub set_default: bool,

    /// Utilise hdg-files quand une application demande un fichier (portail XDG), puis quitte
    #[arg(long, conflicts_with_all = ["locations", "new_window", "select", "quit", "set_default"])]
    pub set_portal: bool,

    /// Rend le choix des fichiers au sélecteur précédent, puis quitte
    #[arg(
        long,
        conflicts_with_all = ["locations", "new_window", "select", "quit", "set_default", "set_portal"]
    )]
    pub unset_portal: bool,

    /// Service du sélecteur de fichiers, lancé par D-Bus
    #[arg(long, hide = true, exclusive = true)]
    pub portal_service: bool,
}

fn main() -> glib::ExitCode {
    // Lecteur de PDF, lancé par ce même programme : avant tout le reste, qui ne le concerne pas.
    let mut words = std::env::args_os().skip(1);
    if words.next().is_some_and(|word| word == hdg_files_core::pdf::WORKER)
        && let Some(path) = words.next()
    {
        return match hdg_files_core::pdf::serve(path.as_ref()) {
            Ok(()) => glib::ExitCode::SUCCESS,
            Err(_) => glib::ExitCode::FAILURE,
        };
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("HDG_FILES_LOG")
                .unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let raw: Vec<String> = std::env::args().collect();
    // Lancement par D-Bus : GApplication traite lui-même cet argument.
    if raw.get(1).map(String::as_str) != Some("--gapplication-service") {
        // Aide, version et erreurs de saisie sont traitées ici, sans réveiller l'instance ouverte.
        let args = Args::parse();
        if args.set_default {
            return default_app::set_default();
        }
        if args.set_portal {
            return portal::setup::set();
        }
        if args.unset_portal {
            return portal::setup::unset();
        }
        if args.portal_service {
            return portal::run();
        }
    }
    app::run()
}
