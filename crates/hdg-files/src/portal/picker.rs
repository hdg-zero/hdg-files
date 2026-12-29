//! Sélecteur : une demande, une fenêtre.
//!
//! Il rend des adresses et ne modifie aucun fichier. Sa seule écriture est « Nouveau dossier ».
//! Les textes d'une demande viennent d'une application non fiable : l'interface les affiche sans
//! balisage et les abrège.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use gio::prelude::*;
use hdg_files_core::chooser::{self, Method, Reply, Request, Target};
use hdg_files_core::{Entry, Kind, format, names, ops};
use serde_json::json;

use super::Response;
use crate::location::Location;
use crate::page::{Page, Picking};
use crate::window::Window;
use crate::{app, dialogs, recent};

/// Noms cités dans l'info-bulle d'un enregistrement multiple.
const MAX_LISTED: usize = 20;
/// Un identifiant xdg-foreign fait une quarantaine d'octets.
const MAX_PARENT: usize = 256;

type Done = Box<dyn FnOnce(Response, &glib::Variant)>;
type Chosen = Box<dyn FnOnce(gio::File)>;

/// À qui rendre la réponse.
enum Reader {
    /// Une application, par le portail. Il lui faut des chemins.
    Portal(Done),
    /// Le gestionnaire lui-même, pour « Déplacer vers… ».
    Manager(Chosen),
}

pub struct Picker {
    pub request: Rc<Request>,
    /// Fenêtre de l'application, exportée par le protocole xdg-foreign.
    pub foreign_parent: String,
    /// Fenêtre du gestionnaire à laquelle celle-ci se rattache.
    pub owner: Option<u64>,
    window: RefCell<Weak<Window>>,
    /// Rang du filtre appliqué.
    filter: Rc<Cell<Option<usize>>>,
    choices: RefCell<Vec<(String, String)>>,
    name: RefCell<String>,
    /// Change quand le champ doit reprendre `name`, au lieu de garder la saisie.
    name_turn: Cell<u32>,
    /// Nom d'origine quand le champ n'en montre qu'une approximation, faute d'UTF-8.
    exact_name: RefCell<Option<(String, OsString)>>,
    /// Fichier dont le nom a été recopié : un rechargement ne doit pas effacer une saisie.
    filled: RefCell<Option<gio::File>>,
    /// Vrai pendant l'examen du disque ou une confirmation.
    busy: Cell<bool>,
    reader: RefCell<Option<Reader>>,
}

impl Picker {
    /// Ouvre une fenêtre pour une demande du portail.
    pub fn open(
        request: Request,
        folder: PathBuf,
        parent: &str,
        done: impl FnOnce(Response, &glib::Variant) + 'static,
    ) -> Rc<Self> {
        let location = Location::Folder(gio::File::for_path(folder));
        let state = chooser::State::load();
        let size = (state.window_width, state.window_height);
        let foreign = foreign_handle(parent).unwrap_or_default();
        Self::build(request, foreign, None, Reader::Portal(Box::new(done)), location, size)
    }

    /// Fait choisir un dossier au gestionnaire, dans son propre processus.
    pub fn choose_folder(
        window: &Window,
        request: Request,
        start: Location,
        chosen: impl FnOnce(gio::File) + 'static,
    ) {
        let (width, height) = window.size();
        let size = ((width * 4 / 5).clamp(360, 860), (height * 4 / 5).clamp(294, 600));
        let reader = Reader::Manager(Box::new(chosen));
        Self::build(request, String::new(), Some(window.id), reader, start, size);
    }

    fn build(
        request: Request,
        foreign_parent: String,
        owner: Option<u64>,
        reader: Reader,
        location: Location,
        size: (i32, i32),
    ) -> Rc<Self> {
        let request = Rc::new(request);
        let choices = request.choices.iter().map(|c| (c.id.clone(), c.selected.clone())).collect();
        let filter = Rc::new(Cell::new(request.current_filter));
        let picker = Rc::new(Self {
            request: Rc::clone(&request),
            foreign_parent,
            owner,
            window: RefCell::default(),
            filter: Rc::clone(&filter),
            choices: RefCell::new(choices),
            name: RefCell::default(),
            name_turn: Cell::new(0),
            exact_name: RefCell::default(),
            filled: RefCell::default(),
            busy: Cell::new(false),
            reader: RefCell::new(Some(reader)),
        });
        if let Some(name) = request.current_name.clone() {
            picker.set_name(&name);
        }
        let window = Window::for_picker(Rc::clone(&picker), size);
        picker.window.replace(Rc::downgrade(&window));
        let picking = Picking {
            multiple: request.multiple,
            shows: Box::new(move |entry| request.shows(entry, filter.get())),
        };
        window.add_page(Page::new(location, Some(picking)), true);
        app::state().add_window(window);
        picker
    }

    fn window(&self) -> Option<Rc<Window>> {
        self.window.borrow().upgrade()
    }

    fn page(&self) -> Option<Rc<Page>> {
        self.window()?.page()
    }

    fn folder(&self) -> Option<gio::File> {
        self.page()?.location().folder().cloned()
    }

    fn touch(&self) {
        if let Some(window) = self.window() {
            window.touch();
        }
    }

    // ── Affichage ─────────────────────────────────────────────────────────────────────────────

    pub fn title(&self) -> String {
        self.request.title.clone()
    }

    pub fn describe(&self, _: &Window, page: &Page) -> serde_json::Value {
        let request = &self.request;
        let (_, hint, error) = self.verdict(page);
        let choices: Vec<_> = request
            .choices
            .iter()
            .zip(&*self.choices.borrow())
            .map(|(choice, (_, value))| {
                let options: Vec<_> = choice.options.iter().map(|(_, text)| text).collect();
                let ids: Vec<_> = choice.options.iter().map(|(id, _)| id).collect();
                json!({
                    "id": choice.id, "label": choice.label, "options": options, "ids": ids,
                    "value": value,
                })
            })
            .collect();
        json!({
            "title": request.title,
            "origin": request.app_id.as_deref().map(|id| format!("Demandé par {}", app_name(id))),
            "accept": self.accept_label(),
            "modal": request.modal,
            "directory": request.directory,
            "saves": request.method == Method::SaveFile,
            "name": &*self.name.borrow(),
            "nameTurn": self.name_turn.get(),
            "stem": names::split_extension(&self.name.borrow()).0.chars().count(),
            "filters": request.filters.iter().map(|f| &f.name).collect::<Vec<_>>(),
            "filter": self.filter.get(),
            "choices": choices,
            "hint": hint,
            "error": error,
            "files": (request.method == Method::SaveFiles).then(|| listed(&request.files)),
            "newFolder": self.creates_folders(),
        })
    }

    /// Bouton de validation, avec le texte demandé par l'application. Un trait de soulignement y
    /// annonce une touche d'accès : il n'est pas à lire.
    fn accept_label(&self) -> String {
        let request = &self.request;
        match &request.accept_label {
            Some(label) => label.replace("__", "\u{1}").replace('_', "").replace('\u{1}', "_"),
            None => match request.method {
                Method::OpenFile if request.directory => "Choisir",
                Method::OpenFile => "Ouvrir",
                Method::SaveFile | Method::SaveFiles => "Enregistrer",
            }
            .into(),
        }
    }

    /// Peut-on valider ? Avec l'explication affichée, et si c'est une erreur.
    fn verdict(&self, page: &Page) -> (bool, String, bool) {
        let selected = page.selected();
        let here = page.location();
        match self.request.method {
            Method::OpenFile if !self.request.directory => {
                match (&selected[..], split(&selected)) {
                    ([], _) => (false, String::new(), false),
                    ([_], _) | (_, (0, _)) => (true, String::new(), false),
                    _ => (
                        false,
                        "Un dossier ne peut pas être ouvert avec des fichiers.".into(),
                        true,
                    ),
                }
            }
            Method::SaveFile => {
                let typed = self.typed_name();
                let problem = (!chooser::is_safe_name(&typed))
                    .then(|| names::problem(&typed.to_string_lossy()).unwrap_or("Nom refusé."));
                match (problem, &here) {
                    (Some(_), _) if typed.is_empty() => (false, String::new(), false),
                    (Some(problem), _) => (false, problem.into(), true),
                    (None, Location::Folder(_)) => {
                        (true, format!("Dans « {} »", here.title()), false)
                    }
                    _ => (false, "Choisissez un dossier.".into(), false),
                }
            }
            // Un dossier : celui qui est sélectionné, sinon celui que l'on regarde.
            _ => {
                let place = match &selected[..] {
                    [] => here.folder().map(|_| here.title()),
                    [one] => Some(one.name.clone()),
                    many => Some(format::count(many.len() as u64, "dossier", "dossiers")),
                };
                let ready = place.is_some();
                let place = place.unwrap_or_default();
                let text = match self.request.method {
                    _ if !ready => "Choisissez un dossier.".into(),
                    Method::SaveFiles => format!(
                        "{} dans « {place} ». Un nom déjà pris recevra un numéro.",
                        format::count(self.request.files.len() as u64, "fichier", "fichiers")
                    ),
                    _ if selected.len() > 1 => format!("{place} choisis"),
                    _ => format!("Dossier choisi : « {place} »"),
                };
                (ready, text, false)
            }
        }
    }

    pub fn is_ready(&self, page: &Page) -> bool {
        !self.busy.get() && self.verdict(page).0
    }

    /// Ouvrir un fichier n'a pas besoin d'un nouveau dossier.
    pub fn creates_folders(&self) -> bool {
        self.request.directory || self.request.method != Method::OpenFile
    }

    // ── Nom, filtre et choix ──────────────────────────────────────────────────────────────────

    fn set_name(&self, name: &OsStr) {
        let shown = name.to_string_lossy().into_owned();
        self.exact_name.replace(Some((shown.clone(), name.to_owned())));
        self.name.replace(shown);
        self.name_turn.set(self.name_turn.get() + 1);
    }

    pub fn set_typed_name(&self, window: &Window, text: String) {
        self.name.replace(text);
        window.touch();
    }

    /// Nom à enregistrer. Une saisie est prise telle quelle, sauf les espaces autour.
    fn typed_name(&self) -> OsString {
        let text = self.name.borrow();
        match &*self.exact_name.borrow() {
            Some((shown, exact)) if *shown == *text => exact.clone(),
            _ => text.trim().into(),
        }
    }

    pub fn page_changed(&self) {
        self.filled.replace(None);
    }

    /// Recopie le nom d'un fichier choisi : c'est lui que l'on veut remplacer.
    pub fn fill_name(&self, page: &Page) {
        if self.request.method != Method::SaveFile || page.is_searching() {
            return;
        }
        let selected = page.selected();
        let [one] = &selected[..] else { return };
        let here = one.file.parent().zip(self.folder()).is_some_and(|(a, b)| a.equal(&b));
        let known = self.filled.borrow().as_ref().is_some_and(|f| f.equal(&one.file));
        if one.is_dir() || !here || known {
            return;
        }
        if let Some(name) = one.file.basename() {
            self.set_name(name.as_os_str());
        }
        self.filled.replace(Some(one.file.clone()));
    }

    pub fn set_filter(&self, window: &Window, index: usize) {
        if index < self.request.filters.len() {
            self.filter.set(Some(index));
            if let Some(page) = window.page() {
                page.refilter();
            }
            window.touch();
        }
    }

    /// Une valeur que l'application n'a pas proposée est ignorée.
    pub fn set_choice(&self, id: &str, value: String) {
        let Some(index) = self.request.choices.iter().position(|c| c.id == id) else { return };
        let options = &self.request.choices[index].options;
        let known = if options.is_empty() {
            value == "true" || value == "false"
        } else {
            options.iter().any(|(id, _)| *id == value)
        };
        if known {
            self.choices.borrow_mut()[index].1 = value;
            self.touch();
        }
    }

    pub fn new_folder(&self, window: &Rc<Window>, page: &Rc<Page>) {
        let Some(parent) = page.location().folder().cloned().filter(|_| !page.is_searching())
        else {
            window.toast("Ouvrez d'abord le dossier où le créer");
            return;
        };
        let (window, page) = (Rc::clone(window), Rc::clone(page));
        glib::spawn_future_local(async move {
            let Some(name) = dialogs::ask_folder_name(&window, page.names()).await else { return };
            let folder = parent.child(&name);
            let created = gio::spawn_blocking(move || ops::create_dir(&parent, &name)).await;
            match created {
                Ok(Ok(_)) => window.go(Location::Folder(folder)),
                Ok(Err(error)) => window.toast(&format!("Dossier non créé : {error}")),
                Err(_) => window.toast("Dossier non créé"),
            }
        });
    }

    // ── Réponse ───────────────────────────────────────────────────────────────────────────────

    /// Entrée ou double clic dans la vue.
    pub fn activate(self: &Rc<Self>, window: &Rc<Window>, page: &Rc<Page>) {
        let selected = page.selected();
        match &selected[..] {
            [] => {}
            [one] if is_folder(one) => enter(window, one),
            // Trouvé par une recherche : on montre où il est avant d'écrire à cet endroit.
            [one] if self.request.method == Method::SaveFile && page.is_searching() => {
                if let Some(parent) = one.file.parent() {
                    page.go_and_select(Location::Folder(parent), vec![one.file.clone()]);
                }
            }
            _ => self.accept(window, page),
        }
    }

    pub fn accept(self: &Rc<Self>, window: &Rc<Window>, page: &Rc<Page>) {
        if !self.is_ready(page) {
            return;
        }
        let selected = page.selected();
        let files: Vec<gio::File> = match self.request.method {
            Method::OpenFile if !self.request.directory => match &selected[..] {
                [] => return,
                [one] if is_folder(one) => return enter(window, one),
                _ => selected.into_iter().map(|e| e.file).collect(),
            },
            Method::SaveFile => {
                let name = self.typed_name();
                match self.folder() {
                    Some(folder) => vec![folder.child(name)],
                    None => return,
                }
            }
            _ if selected.is_empty() => self.folder().into_iter().collect(),
            _ => selected.into_iter().map(|e| e.file).collect(),
        };
        let Some(first) = files.first() else { return };
        // Le gestionnaire sait écrire à une adresse distante, une application non.
        if matches!(&*self.reader.borrow(), Some(Reader::Manager(_))) {
            let first = first.clone();
            let reader = self.reader.take();
            window.close();
            if let Some(Reader::Manager(chosen)) = reader {
                chosen(first);
            }
            return;
        }
        // Un partage monté par GVfs a un chemin quand son montage FUSE est présent. Sans lui,
        // l'application recevrait une adresse que le portail refuse de transmettre.
        let paths: Vec<PathBuf> = files.iter().filter_map(FileExt::path).collect();
        if paths.len() < files.len() {
            window.toast(
                "Cet emplacement distant n'a pas de chemin local : copiez-le d'abord sur ce poste",
            );
            return;
        }
        self.busy.set(true);
        window.touch();
        let (picker, window) = (Rc::clone(self), Rc::clone(window));
        glib::spawn_future_local(async move {
            let accepted = picker.check(&window, paths).await;
            picker.busy.set(false);
            match accepted {
                // Close a pu mettre fin à la demande pendant l'examen.
                _ if picker.reader.borrow().is_none() => {}
                Some((paths, writable)) => picker.reply(&paths, writable),
                None => window.touch(),
            }
        });
    }

    /// Examine le disque et demande confirmation. `None` si l'utilisateur doit revoir son choix.
    async fn check(
        &self,
        window: &Rc<Window>,
        paths: Vec<PathBuf>,
    ) -> Option<(Vec<PathBuf>, Option<bool>)> {
        match self.request.method {
            Method::OpenFile => gio::spawn_blocking(move || {
                let writable = chooser::all_writable(&paths);
                (paths, Some(writable))
            })
            .await
            .ok(),
            Method::SaveFile => {
                let path = paths.first()?.clone();
                let target = gio::spawn_blocking(move || chooser::target(&path)).await.ok()?;
                match target {
                    Target::Free => {}
                    Target::File => {
                        let name = paths[0].file_name().unwrap_or_default().to_string_lossy();
                        if !dialogs::confirm_overwrite(window, &name).await {
                            return None;
                        }
                    }
                    Target::Folder => {
                        window.toast("Un dossier porte déjà ce nom");
                        return None;
                    }
                    Target::Forbidden => {
                        window.toast("Vous n'avez pas le droit d'écrire à cet endroit");
                        return None;
                    }
                }
                Some((paths, None))
            }
            Method::SaveFiles => {
                let (folder, files) = (paths.into_iter().next()?, self.request.files.clone());
                let placed = gio::spawn_blocking(move || {
                    chooser::all_writable(std::slice::from_ref(&folder))
                        .then(|| chooser::place_files(&folder, &files))
                })
                .await
                .ok()?;
                if placed.is_none() {
                    window.toast("Vous n'avez pas le droit d'écrire dans ce dossier");
                }
                placed.map(|paths| (paths, None))
            }
        }
    }

    fn reply(&self, paths: &[PathBuf], writable: Option<bool>) {
        self.remember(paths);
        let results = Reply {
            paths,
            choices: &self.choices.borrow(),
            filter: self.filter.get().and_then(|i| self.request.filters.get(i)),
            writable,
        }
        .to_results();
        self.finish(Response::Accepted, &results);
    }

    /// Retient le dossier pour cette application, et les fichiers ouverts dans « Récents ».
    fn remember(&self, paths: &[PathBuf]) {
        let here = self.folder().and_then(|f| f.path());
        let used = if self.request.directory { here } else { None }
            .or_else(|| paths.first()?.parent().map(Into::into));
        if let (Some(app), Some(folder)) = (&self.request.app_id, used) {
            let mut state = chooser::State::load();
            state.remember_folder(app, &folder);
            if let Err(error) = state.save() {
                tracing::warn!(%error, "dernier dossier non retenu");
            }
        }
        if self.request.method == Method::OpenFile && !self.request.directory {
            let opened: Vec<_> = self
                .page()
                .map(|p| p.selected())
                .unwrap_or_default()
                .into_iter()
                .map(|e| (e.file.uri().to_string(), e.content_type))
                .collect();
            std::thread::spawn(move || recent::add(&opened));
        }
    }

    pub fn cancel(&self) {
        self.finish(Response::Cancelled, &chooser::empty_results());
    }

    /// Transmet la réponse, une seule fois. Le service du portail ferme ensuite la fenêtre.
    fn finish(&self, response: Response, results: &glib::Variant) {
        match self.reader.take() {
            Some(Reader::Portal(done)) => done(response, results),
            Some(Reader::Manager(_)) => {
                if let Some(window) = self.window() {
                    window.close();
                }
            }
            None => {}
        }
    }

    /// Ferme la fenêtre sans répondre : la demande est déjà close.
    pub fn close(&self) {
        self.reader.take();
        let Some(window) = self.window() else { return };
        let mut state = chooser::State::load();
        if (state.window_width, state.window_height) != window.size() {
            (state.window_width, state.window_height) = window.size();
            if let Err(error) = state.save() {
                tracing::warn!(%error, "taille de la fenêtre non retenue");
            }
        }
        window.close();
    }
}

/// Identifiant d'une fenêtre Wayland. Vide, inconnu ou X11 : le sélecteur reste indépendant.
fn foreign_handle(parent: &str) -> Option<String> {
    let handle = parent.strip_prefix("wayland:")?;
    let valid = !handle.is_empty()
        && handle.len() <= MAX_PARENT
        && handle.bytes().all(|b| b.is_ascii_graphic());
    valid.then(|| handle.to_owned())
}

fn enter(window: &Window, folder: &Entry) {
    let file = match &folder.target_uri {
        Some(uri) => gio::File::for_uri(uri),
        None => folder.file.clone(),
    };
    window.go(Location::for_file(file));
}

fn is_folder(entry: &Entry) -> bool {
    matches!(entry.kind, Kind::Directory | Kind::Mountable) || entry.target_uri.is_some()
}

/// Nombre de dossiers, puis de fichiers.
fn split(entries: &[Entry]) -> (usize, usize) {
    let folders = entries.iter().filter(|e| is_folder(e)).count();
    (folders, entries.len() - folders)
}

fn listed(files: &[OsString]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .take(MAX_LISTED)
        .map(|name| chooser::clean_text(&name.to_string_lossy(), 80))
        .collect();
    if files.len() > MAX_LISTED {
        lines.push(format!("… et {} de plus", files.len() - MAX_LISTED));
    }
    lines.join("\n")
}

/// Nom de l'application, d'après son fichier `.desktop`, sinon son identifiant.
fn app_name(app_id: &str) -> String {
    let file = glib::KeyFile::new();
    let path = format!("applications/{app_id}.desktop");
    file.load_from_data_dirs(path, glib::KeyFileFlags::NONE)
        .and_then(|_| file.locale_string("Desktop Entry", "Name", None))
        .map(|name| chooser::clean_text(&name, 60))
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| app_id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_handles() {
        assert_eq!(foreign_handle("wayland:abc-1").as_deref(), Some("abc-1"));
        for bad in ["", "wayland:", "x11:2a", "wayland:a b", "wayland:é"] {
            assert_eq!(foreign_handle(bad), None, "{bad}");
        }
        assert_eq!(foreign_handle(&format!("wayland:{}", "a".repeat(MAX_PARENT + 1))), None);
    }
}
