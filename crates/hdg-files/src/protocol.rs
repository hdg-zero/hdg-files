//! Demandes que l'interface peut envoyer. Il n'y en a pas d'autres : pas de commande libre, et un
//! champ inconnu ou mal typé fait refuser la demande entière.

use serde::{Deserialize, Serialize};

/// Une ligne JSON reçue de l'interface.
#[derive(Debug, Deserialize)]
#[serde(tag = "method", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Request {
    /// L'interface est prête : elle attend tout l'état.
    Hello,
    /// Action nommée, cherchée dans la table de la fenêtre.
    Action {
        window: u64,
        name: String,
    },
    CloseWindow {
        window: u64,
    },
    /// Dimensions de la fenêtre, à retenir pour la prochaine.
    Resize {
        window: u64,
        width: i32,
        height: i32,
        maximized: bool,
    },
    /// Barre latérale ouverte ou fermée.
    ShowSidebar {
        on: bool,
    },

    SelectTab {
        window: u64,
        tab: u64,
    },
    CloseTab {
        window: u64,
        tab: u64,
    },
    /// Déplace un onglet, dans sa fenêtre ou vers une autre.
    MoveTab {
        tab: u64,
        window: u64,
        index: usize,
    },
    DetachTab {
        tab: u64,
    },

    OpenPlace {
        window: u64,
        place: u32,
        new_tab: bool,
    },
    EjectPlace {
        window: u64,
        place: u32,
    },
    RenamePlace {
        window: u64,
        place: u32,
    },
    /// Glisse un signet avant ou après un autre.
    MovePlace {
        place: u32,
        anchor: u32,
        after: bool,
    },
    OpenSegment {
        window: u64,
        index: usize,
    },
    SubmitPath {
        window: u64,
        text: String,
    },
    CompletePath {
        window: u64,
        text: String,
    },

    OpenSearch {
        window: u64,
    },
    Search {
        window: u64,
        text: String,
        category: usize,
        date: usize,
        content: bool,
    },
    CloseSearch {
        window: u64,
    },

    /// Éléments à l'écran, marges comprises.
    Range {
        page: u64,
        first: usize,
        count: usize,
    },
    /// Appui sur un élément.
    Press {
        page: u64,
        index: usize,
        ctrl: bool,
        shift: bool,
    },
    /// Touche de déplacement.
    Move {
        page: u64,
        by: Step,
        columns: usize,
        rows: usize,
        extend: bool,
        keep: bool,
    },
    /// Sélection au rectangle.
    Band {
        page: u64,
        start: bool,
        add: bool,
        rows: [usize; 2],
        columns: [usize; 2],
        width: usize,
    },
    ClearSelection {
        page: u64,
    },
    /// Double clic, clic simple ou clic du milieu.
    Open {
        page: u64,
        index: usize,
        new_tab: bool,
    },
    Sort {
        by: String,
    },

    Menu {
        window: u64,
        place: MenuPlace,
    },
    Pick {
        menu: u64,
        item: usize,
    },
    SetField {
        dialog: u64,
        key: String,
        value: Value,
    },
    Answer {
        dialog: u64,
        button: String,
    },
    CancelJob {
        job: u64,
    },

    /// Départ d'un glissement : demande les adresses de la sélection.
    Drag {
        page: u64,
    },
    DragEnter {
        uris: Vec<String>,
        /// Clé du portail FileTransfer, pour une origine Flatpak.
        transfer: String,
        can_move: bool,
    },
    DragOver {
        window: u64,
        place: DropPlace,
        ctrl: bool,
    },
    Drop {
        window: u64,
        place: DropPlace,
        ctrl: bool,
    },

    PreviewStep {
        by: i32,
    },
    /// Page d'un PDF affichée à l'écran, pour une largeur en pixels.
    PreviewPage {
        turn: u64,
        page: usize,
        width: u32,
    },
    PreviewClose,
    PreviewOpen,

    /// Sélecteur : nom à enregistrer, type de fichiers et choix de l'application.
    PickerName {
        window: u64,
        text: String,
    },
    PickerFilter {
        window: u64,
        index: usize,
    },
    PickerChoice {
        window: u64,
        id: String,
        value: String,
    },
}

impl Request {
    /// Lit une ligne. L'erreur ne cite pas son contenu, qui peut être un mot de passe.
    pub fn parse(line: &str) -> Result<Self, String> {
        // serde accepterait aussi un tableau.
        if !line.starts_with('{') {
            return Err("objet attendu".into());
        }
        serde_json::from_str(line).map_err(|error| format!("{:?}", error.classify()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MenuPlace {
    Main,
    View,
    /// La sélection si elle existe, sinon le dossier.
    Selection,
    Background,
    Item(usize),
    Sidebar(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DropPlace {
    /// Vue des fichiers, sur un élément ou à côté.
    View(Option<usize>),
    Segment(usize),
    Sidebar(u32),
}

/// Valeur d'un champ de dialogue.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Number(i64),
    Text(String),
}

impl Value {
    pub fn text(&self) -> &str {
        if let Self::Text(text) = self { text } else { "" }
    }

    pub fn on(&self) -> bool {
        *self == Self::Bool(true)
    }

    pub fn number(&self) -> usize {
        if let Self::Number(n) = self { usize::try_from(*n).unwrap_or(0) } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Option<Request> {
        Request::parse(line).ok()
    }

    #[test]
    fn accepts_only_exact_requests() {
        assert!(matches!(parse(r#"{"method":"hello"}"#), Some(Request::Hello)));
        assert!(parse(r#"{"method":"action","window":1,"name":"trash"}"#).is_some());
        assert!(
            parse(r#"{"method":"drag-over","window":1,"place":{"view":3},"ctrl":true}"#).is_some()
        );
        assert!(parse(r#"{"method":"menu","window":1,"place":"main"}"#).is_some());
        for bad in [
            r#"{"method":"run","command":"rm -rf /"}"#,
            r#"{"method":"action","window":1,"name":"trash","path":"/etc"}"#,
            r#"{"method":"action","window":-1,"name":"trash"}"#,
            r#"{"method":"action","name":"trash"}"#,
            r#"{"method":"menu","window":1,"place":"/etc"}"#,
            r#"["hello"]"#,
            "",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }
}
