//! Sélecteur de fichiers du portail XDG : ce que demande une application, et ce qu'on lui rend.
//!
//! L'appelant peut être une application isolée, donc hostile. Une option absente, inconnue ou
//! mal formée est ignorée sans faire échouer la demande ; les textes et les listes sont bornés.

mod filter;
mod state;

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use gio::prelude::*;
use glib::{Variant, VariantTy};

pub use filter::Filter;
pub use state::State;

use crate::entry::{Entry, Kind};
use crate::names;

/// LibreOffice propose à lui seul plus de cent filtres.
const MAX_FILTERS: usize = 500;
const MAX_CHOICES: usize = 50;
const MAX_CHOICE_OPTIONS: usize = 500;
const MAX_FILES: usize = 10_000;
/// Longueur affichée d'un texte venant de l'application, en caractères.
const MAX_LABEL: usize = 120;
const MAX_TITLE: usize = 200;
/// Longueur d'un identifiant de choix, rendu tel quel.
const MAX_ID: usize = 1024;
/// Remplace un nom refusé, là où il faut quand même rendre une adresse.
const NEUTRAL_NAME: &str = "Sans nom";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    OpenFile,
    SaveFile,
    SaveFiles,
}

impl Method {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "OpenFile" => Some(Self::OpenFile),
            "SaveFile" => Some(Self::SaveFile),
            "SaveFiles" => Some(Self::SaveFiles),
            _ => None,
        }
    }
}

/// Liste ou case à cocher demandée par l'application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    /// `(identifiant, texte)`. Vide pour une case à cocher.
    pub options: Vec<(String, String)>,
    /// Identifiant choisi, ou `true` et `false` pour une case.
    pub selected: String,
}

/// Une demande, une fois ses options vérifiées.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub method: Method,
    /// Identifiant de l'application, s'il est connu et bien formé.
    pub app_id: Option<String>,
    pub title: String,
    pub accept_label: Option<String>,
    pub modal: bool,
    pub multiple: bool,
    /// L'utilisateur choisit un dossier, et non un fichier.
    pub directory: bool,
    pub filters: Vec<Filter>,
    /// Rang dans `filters`.
    pub current_filter: Option<usize>,
    pub choices: Vec<Choice>,
    pub current_folder: Option<PathBuf>,
    pub current_file: Option<PathBuf>,
    /// Nom proposé pour un enregistrement.
    pub current_name: Option<OsString>,
    /// Noms à enregistrer pour `SaveFiles`, dans l'ordre reçu.
    pub files: Vec<OsString>,
}

impl Request {
    pub fn parse(method: Method, app_id: &str, title: &str, options: &Variant) -> Self {
        let options = Options(options);
        let flag = |key| options.get(key, "b").and_then(|v| v.get::<bool>());
        let path = |key| options.get(key, "ay").and_then(|v| absolute_path(&v));

        let mut filters: Vec<Filter> = options
            .get("filters", "a(sa(us))")
            .map(|list| list.iter().take(MAX_FILTERS).filter_map(|f| Filter::parse(&f)).collect())
            .unwrap_or_default();
        let wanted = options.get("current_filter", "(sa(us))").and_then(|f| Filter::parse(&f));
        let current_filter = match wanted {
            // Un filtre courant sans liste s'applique seul.
            Some(wanted) if filters.is_empty() => {
                filters.push(wanted);
                Some(0)
            }
            Some(wanted) => filters
                .iter()
                .position(|f| f.raw == wanted.raw)
                .or_else(|| filters.iter().position(|f| f.name == wanted.name))
                .or(Some(0)),
            None => (!filters.is_empty()).then_some(0),
        };

        let current_file = path("current_file").filter(|p| p.file_name().is_some());
        let current_name = options
            .get("current_name", "s")
            .and_then(|v| v.str().map(OsString::from))
            .filter(|name| is_safe_name(name))
            .or_else(|| current_file.as_ref().and_then(|p| p.file_name()).map(Into::into));
        let title = clean_text(title, MAX_TITLE);
        let (multiple, directory) = match method {
            Method::OpenFile => {
                (flag("multiple").unwrap_or(false), flag("directory").unwrap_or(false))
            }
            Method::SaveFile => (false, false),
            Method::SaveFiles => (false, true),
        };
        let default_title = match method {
            Method::OpenFile if directory => "Choisir un dossier",
            Method::OpenFile => "Ouvrir",
            Method::SaveFile => "Enregistrer",
            Method::SaveFiles => "Enregistrer dans un dossier",
        };
        Self {
            method,
            app_id: is_app_id(app_id).then(|| app_id.to_owned()),
            title: if title.is_empty() { default_title.into() } else { title },
            accept_label: options
                .get("accept_label", "s")
                .and_then(|v| v.str().map(|text| clean_text(text, MAX_LABEL)))
                .filter(|text| !text.is_empty()),
            modal: flag("modal").unwrap_or(true),
            multiple,
            directory,
            filters: if directory { Vec::new() } else { filters },
            current_filter: if directory { None } else { current_filter },
            choices: options
                .get("choices", "a(ssa(ss)s)")
                .map(|list| choices(&list))
                .unwrap_or_default(),
            current_folder: path("current_folder"),
            current_file,
            current_name,
            files: options.get("files", "aay").map(|list| file_names(&list)).unwrap_or_default(),
        }
    }

    /// Un élément affiché par le sélecteur, avec le filtre de rang `filter`.
    pub fn shows(&self, entry: &Entry, filter: Option<usize>) -> bool {
        match entry.kind {
            Kind::Directory | Kind::Mountable => true,
            _ if self.directory => false,
            // Un tube ou un périphérique bloquerait l'application qui l'ouvre.
            Kind::Special => false,
            Kind::BrokenLink if self.method == Method::OpenFile => false,
            Kind::File | Kind::BrokenLink => filter
                .and_then(|index| self.filters.get(index))
                .is_none_or(|f| f.matches(&entry.name, &entry.content_type)),
        }
    }

    /// Dossier affiché à l'ouverture : celui du fichier courant, celui que l'application suggère,
    /// le dernier qu'elle a utilisé, puis le dossier personnel. Lit le disque.
    pub fn start_folder(&self, last: Option<PathBuf>) -> PathBuf {
        let file = self.current_file.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        [file, self.current_folder.clone(), last]
            .into_iter()
            .flatten()
            .find(|path| path.is_dir())
            .unwrap_or_else(glib::home_dir)
    }
}

/// Accès aux options en vérifiant leur type.
struct Options<'a>(&'a Variant);

impl Options<'_> {
    fn get(&self, key: &str, kind: &str) -> Option<Variant> {
        if self.0.type_() != VariantTy::VARDICT {
            return None;
        }
        let kind = VariantTy::new(kind).ok()?;
        glib::VariantDict::new(Some(self.0)).lookup_value(key, Some(kind))
    }
}

fn choices(list: &Variant) -> Vec<Choice> {
    let mut seen = HashSet::new();
    list.iter()
        .take(MAX_CHOICES)
        .filter_map(|choice| {
            let id = choice.child_value(0).str()?.to_owned();
            if id.is_empty() || id.len() > MAX_ID || !seen.insert(id.clone()) {
                return None;
            }
            let label = clean_text(choice.child_value(1).str()?, MAX_LABEL);
            let options: Vec<(String, String)> = choice
                .child_value(2)
                .iter()
                .take(MAX_CHOICE_OPTIONS)
                .filter_map(|option| option.get::<(String, String)>())
                .filter(|(id, _)| !id.is_empty() && id.len() <= MAX_ID)
                .map(|(id, text)| {
                    let text = clean_text(&text, MAX_LABEL);
                    let text = if text.is_empty() { clean_text(&id, MAX_LABEL) } else { text };
                    (id, text)
                })
                .collect();
            let initial = choice.child_value(3).str()?.to_owned();
            let selected = match options.first() {
                None if initial == "true" => initial,
                None => "false".into(),
                Some(_) if options.iter().any(|(id, _)| *id == initial) => initial,
                Some((first, _)) => first.clone(),
            };
            let label = if label.is_empty() { clean_text(&id, MAX_LABEL) } else { label };
            Some(Choice { id, label, options, selected })
        })
        .collect()
}

/// L'application attend une adresse par nom, dans le même ordre : un nom dangereux est remplacé
/// par un nom neutre, jamais retiré, sinon elle écrirait un contenu sous le nom d'un autre.
fn file_names(list: &Variant) -> Vec<OsString> {
    list.iter()
        .take(MAX_FILES)
        .map(|name| {
            bytes(&name)
                .map(OsString::from_vec)
                .filter(|name| is_safe_name(name))
                .unwrap_or_else(|| NEUTRAL_NAME.into())
        })
        .collect()
}

/// Octets d'un `ay`, sans l'octet nul final. `None` s'il en reste un à l'intérieur.
fn bytes(value: &Variant) -> Option<Vec<u8>> {
    let mut bytes = value.get::<Vec<u8>>()?;
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    (!bytes.contains(&0)).then_some(bytes)
}

fn absolute_path(value: &Variant) -> Option<PathBuf> {
    Some(PathBuf::from(OsString::from_vec(bytes(value)?))).filter(|path| path.is_absolute())
}

/// Un nom, et non un chemin.
pub fn is_safe_name(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    !matches!(bytes, b"" | b"." | b"..")
        && !bytes.contains(&b'/')
        && !bytes.contains(&0)
        && bytes.len() <= names::NAME_MAX
}

/// L'identifiant sert à trouver un fichier `.desktop` : jamais de séparateur de chemin.
fn is_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && !id.starts_with('.')
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// Texte d'une application, prêt à être affiché sur une ligne : sans caractère de contrôle ni
/// inversion du sens d'écriture, qui permettrait de maquiller un nom.
pub fn clean_text(text: &str, max: usize) -> String {
    let clean = |c: char| match c {
        '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => None,
        c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => Some(' '),
        c => Some(c),
    };
    let mut chars = text.chars().filter_map(clean);
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out.trim().to_owned()
}

/// Ce que l'on trouve à l'adresse d'un futur enregistrement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Free,
    /// Fichier que l'application remplacera.
    File,
    Folder,
    /// L'application ne pourra pas y écrire.
    Forbidden,
}

/// Examine `path` sans rien créer. Lit le disque.
pub fn target(path: &Path) -> Target {
    let writable = |p: &Path| rustix::fs::access(p, rustix::fs::Access::WRITE_OK).is_ok();
    match path.symlink_metadata() {
        Ok(_) if path.is_dir() => Target::Folder,
        // Un lien cassé occupe son nom, mais n'a pas de permissions à vérifier.
        Ok(_) if path.exists() && !writable(path) => Target::Forbidden,
        Ok(_) => Target::File,
        Err(_) if path.parent().is_some_and(writable) => Target::Free,
        Err(_) => Target::Forbidden,
    }
}

/// Vrai si l'application pourra modifier tous ces fichiers. Lit le disque.
pub fn all_writable(paths: &[PathBuf]) -> bool {
    paths.iter().all(|p| rustix::fs::access(p, rustix::fs::Access::WRITE_OK).is_ok())
}

/// Un chemin par nom, dans le même ordre. Un nom pris, sur le disque ou plus haut dans la liste,
/// reçoit un numéro : `SaveFiles` ne demande pas de confirmation. Lit le disque.
pub fn place_files(folder: &Path, files: &[OsString]) -> Vec<PathBuf> {
    let mut used: HashSet<OsString> = HashSet::new();
    files
        .iter()
        .map(|name| {
            let name = names::free_os_name(name, |candidate| {
                used.contains(candidate) || folder.join(candidate).symlink_metadata().is_ok()
            });
            let path = folder.join(&name);
            used.insert(name);
            path
        })
        .collect()
}

/// Réponse à une demande validée.
pub struct Reply<'a> {
    pub paths: &'a [PathBuf],
    pub choices: &'a [(String, String)],
    pub filter: Option<&'a Filter>,
    /// Pour `OpenFile` seulement.
    pub writable: Option<bool>,
}

impl Reply<'_> {
    pub fn to_results(&self) -> Variant {
        let results = glib::VariantDict::new(None);
        let uris: Vec<String> =
            self.paths.iter().map(|p| gio::File::for_path(p).uri().into()).collect();
        results.insert("uris", uris);
        if !self.choices.is_empty() {
            results.insert("choices", self.choices.to_vec());
        }
        if let Some(filter) = self.filter {
            results.insert_value("current_filter", &filter.raw);
        }
        if let Some(writable) = self.writable {
            results.insert("writable", writable);
        }
        results.end()
    }
}

/// Réponse sans résultat, pour une demande annulée ou interrompue.
pub fn empty_results() -> Variant {
    glib::VariantDict::new(None).end()
}

#[cfg(test)]
mod tests {
    use glib::variant::ToVariant;

    use super::*;

    fn dict(entries: &[(&str, Variant)]) -> Variant {
        let dict = glib::VariantDict::new(None);
        for (key, value) in entries {
            dict.insert_value(key, value);
        }
        dict.end()
    }

    fn lookup(results: &Variant, key: &str) -> Option<Variant> {
        glib::VariantDict::new(Some(results)).lookup_value(key, None)
    }

    fn open(entries: &[(&str, Variant)]) -> Request {
        Request::parse(Method::OpenFile, "org.example.App", "Titre", &dict(entries))
    }

    fn save(entries: &[(&str, Variant)]) -> Request {
        Request::parse(Method::SaveFile, "", "", &dict(entries))
    }

    #[test]
    fn missing_options_have_defaults() {
        let request = open(&[]);
        assert!(request.modal && !request.multiple && !request.directory);
        assert!(request.filters.is_empty() && request.choices.is_empty());
        assert_eq!(request.current_filter, None);
        assert_eq!(request.title, "Titre");
        assert_eq!(save(&[]).title, "Enregistrer");
        assert_eq!(save(&[]).app_id, None);
    }

    #[test]
    fn badly_typed_options_are_ignored() {
        let wrong = 42u32.to_variant();
        let keys = [
            "accept_label",
            "modal",
            "multiple",
            "directory",
            "filters",
            "current_filter",
            "choices",
            "current_folder",
            "current_name",
            "current_file",
            "files",
            "inconnue",
        ];
        let entries: Vec<_> = keys.iter().map(|k| (*k, wrong.clone())).collect();
        assert_eq!(open(&entries), open(&[]));
        assert_eq!(save(&entries), save(&[]));
        // Pas même un dictionnaire.
        assert_eq!(Request::parse(Method::SaveFile, "", "", &wrong), save(&[]));
    }

    #[test]
    fn dangerous_names_are_refused() {
        for name in ["", ".", "..", "a/b", "/etc/passwd", "../x", &"a".repeat(256)] {
            assert_eq!(save(&[("current_name", name.to_variant())]).current_name, None, "{name}");
        }
        let request = save(&[("current_name", "rapport.pdf".to_variant())]);
        assert_eq!(request.current_name.unwrap(), "rapport.pdf");
    }

    #[test]
    fn dangerous_files_keep_their_place() {
        let files: Vec<Vec<u8>> = vec![
            b"a.txt\0".to_vec(),
            b"../b\0".to_vec(),
            b"..\0".to_vec(),
            b"c\0d\0".to_vec(),
            b"\xff.bin\0".to_vec(),
            b"sans-nul".to_vec(),
        ];
        let options = dict(&[("files", files.to_variant())]);
        let request = Request::parse(Method::SaveFiles, "", "", &options);
        assert!(request.directory);
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.txt"), "").unwrap();
        let names: Vec<_> = place_files(folder.path(), &request.files)
            .into_iter()
            .map(|p| p.file_name().unwrap().as_bytes().to_vec())
            .collect();
        let expected: [&[u8]; 6] =
            [b"a (2).txt", b"Sans nom", b"Sans nom (2)", b"Sans nom (3)", b"\xff.bin", b"sans-nul"];
        assert_eq!(names, expected);
    }

    #[test]
    fn same_name_twice_gives_two_files() {
        let folder = tempfile::tempdir().unwrap();
        let names = ["x".into(), OsString::from_vec(b"\xff.b".to_vec())];
        let twice = [names.clone(), names].concat();
        let placed = place_files(folder.path(), &twice);
        assert_eq!(placed.iter().collect::<HashSet<_>>().len(), 4);
        assert_eq!(placed[3].file_name().unwrap().as_bytes(), b"\xff (2).b");
    }

    #[test]
    fn non_utf8_paths_survive() {
        let request = save(&[("current_file", b"/tmp/\xe9t\xe9.txt\0".to_vec().to_variant())]);
        let name = request.current_name.unwrap();
        assert_eq!(name.as_bytes(), b"\xe9t\xe9.txt");
        let reply = Reply {
            paths: &[Path::new("/tmp").join(name)],
            choices: &[],
            filter: None,
            writable: None,
        };
        let uris = lookup(&reply.to_results(), "uris").unwrap();
        assert_eq!(uris.get::<Vec<String>>().unwrap(), ["file:///tmp/%E9t%E9.txt"]);
        // Un chemin relatif ou contenant un octet nul ne désigne rien.
        assert_eq!(
            save(&[("current_folder", b"tmp\0".to_vec().to_variant())]).current_folder,
            None
        );
        assert_eq!(
            save(&[("current_folder", b"/a\0b\0".to_vec().to_variant())]).current_folder,
            None
        );
    }

    #[test]
    fn current_filter_is_found_or_applied_alone() {
        let text = ("Texte", vec![(0u32, "*.txt")]).to_variant();
        let images = ("Images", vec![(1u32, "image/*")]).to_variant();
        let list = Variant::array_from_iter::<(String, Vec<(u32, String)>)>([text, images.clone()]);
        let request = open(&[("filters", list.clone()), ("current_filter", images.clone())]);
        assert_eq!(request.current_filter, Some(1));
        assert_eq!(open(&[("filters", list)]).current_filter, Some(0));
        let alone = open(&[("current_filter", images.clone())]);
        assert_eq!((alone.filters.len(), alone.current_filter), (1, Some(0)));
        let reply = Reply {
            paths: &[],
            choices: &[],
            filter: Some(&alone.filters[0]),
            writable: Some(true),
        };
        let results = reply.to_results();
        assert_eq!(lookup(&results, "current_filter"), Some(images));
        assert_eq!(lookup(&results, "writable").unwrap().get(), Some(true));
    }

    #[test]
    fn choices_are_checked() {
        let none: Vec<(&str, &str)> = Vec::new();
        let list = vec![
            ("enc", "Encodage", vec![("utf8", "UTF-8"), ("latin", "Latin")], "latin"),
            ("bad", "Initiale inconnue", vec![("a", "A"), ("b", "B")], "z"),
            ("case", "<b>Case</b>", none.clone(), "true"),
            ("vide", "", none.clone(), "autre"),
            ("enc", "Doublon", none.clone(), ""),
            ("", "Sans identifiant", none, ""),
        ];
        let choices = open(&[("choices", list.to_variant())]).choices;
        let selected: Vec<_> = choices.iter().map(|c| (&*c.id, &*c.selected)).collect();
        assert_eq!(selected, [("enc", "latin"), ("bad", "a"), ("case", "true"), ("vide", "false")]);
        assert_eq!(choices[2].label, "<b>Case</b>");
        assert_eq!(choices[3].label, "vide");
    }

    #[test]
    fn floods_are_bounded() {
        let filters = vec![("F", vec![(0u32, "*")]); MAX_FILTERS + 50];
        let none: Vec<(String, String)> = Vec::new();
        let choices: Vec<_> = (0..MAX_CHOICES + 50)
            .map(|i| (i.to_string(), "x".repeat(10_000), none.clone(), String::new()))
            .collect();
        let request = open(&[
            ("filters", filters.to_variant()),
            ("choices", choices.to_variant()),
            ("accept_label", "y".repeat(10_000).to_variant()),
        ]);
        assert_eq!(request.filters.len(), MAX_FILTERS);
        assert_eq!(request.choices.len(), MAX_CHOICES);
        assert_eq!(request.choices[0].label.chars().count(), MAX_LABEL + 1);
        assert_eq!(request.accept_label.unwrap().chars().count(), MAX_LABEL + 1);
    }

    #[test]
    fn texts_cannot_be_disguised() {
        assert_eq!(clean_text("a\nb\u{202E}c\0", 10), "a bc");
        assert_eq!(clean_text("abcdef", 3), "abc…");
        for bad in ["", "../x", "a/b", ".caché", "a b"] {
            assert!(!is_app_id(bad), "{bad}");
        }
        assert!(is_app_id("org.mozilla.firefox"));
    }

    #[test]
    fn start_folder_follows_the_order() {
        let root = tempfile::tempdir().unwrap();
        let dir = |name: &str| {
            let path = root.path().join(name);
            std::fs::create_dir(&path).unwrap();
            path
        };
        let (file, folder, last) = (dir("file"), dir("folder"), dir("last"));
        let bytes = |p: &Path| [p.as_os_str().as_bytes(), b"\0"].concat().to_variant();
        let all = [("current_file", bytes(&file.join("x"))), ("current_folder", bytes(&folder))];
        assert_eq!(save(&all).start_folder(Some(last.clone())), file);
        assert_eq!(save(&all[1..]).start_folder(Some(last.clone())), folder);
        let gone = [("current_folder", bytes(&root.path().join("absent")))];
        assert_eq!(save(&gone).start_folder(Some(last.clone())), last);
        assert_eq!(save(&gone).start_folder(None), glib::home_dir());
    }

    #[test]
    fn targets_are_only_examined() {
        let root = tempfile::tempdir().unwrap();
        let free = root.path().join("libre");
        assert_eq!(target(&free), Target::Free);
        assert!(!free.exists());
        std::fs::write(&free, "contenu").unwrap();
        assert_eq!(target(&free), Target::File);
        assert_eq!(std::fs::read_to_string(&free).unwrap(), "contenu");
        assert_eq!(target(root.path()), Target::Folder);
        std::os::unix::fs::symlink("absent", root.path().join("lien")).unwrap();
        assert_eq!(target(&root.path().join("lien")), Target::File);
        assert_eq!(target(&root.path().join("absent/x")), Target::Forbidden);
    }
}
