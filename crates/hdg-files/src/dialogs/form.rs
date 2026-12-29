//! Formulaire affiché par l'interface : une description en Rust, un seul composant côté QML.
//!
//! Un champ garde sa saisie dans l'interface ; ce programme en reçoit chaque changement et répond
//! par l'état du formulaire : erreurs, boutons actifs, lignes visibles.

use std::cell::RefCell;
use std::rc::Rc;

use serde::Serialize;
use serde_json::json;

use crate::app;
use crate::protocol::Value;
use crate::window::Window;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Text,
    Password,
    Choice,
    Switch,
    Check,
    Number,
    /// Valeur affichée, que l'on peut copier.
    Info,
    /// Raccourci clavier.
    Keycap,
    /// Pastilles de couleur.
    Swatches,
    /// Texte libre, sélectionnable.
    Note,
    /// Liste où l'on choisit un élément.
    List,
    /// Liste à lire, sans choix.
    Preview,
}

#[derive(Clone, Default, Serialize)]
pub struct Item {
    pub title: String,
    pub detail: String,
    /// Noms d'icône du thème du système.
    pub themed: Vec<String>,
    pub error: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Row {
    pub key: &'static str,
    pub kind: Kind,
    pub label: String,
    pub detail: String,
    pub value: Value,
    pub options: Vec<String>,
    pub items: Vec<Item>,
    pub enabled: bool,
    pub visible: bool,
    pub error: Option<String>,
    pub placeholder: String,
    /// Caractères sélectionnés à l'ouverture : le nom sans son extension.
    pub select: Option<usize>,
    pub min: i64,
    pub max: i64,
    /// Bouton de la ligne. Il envoie la valeur `true`.
    pub action: Option<&'static str>,
}

impl Row {
    fn new(kind: Kind, key: &'static str, label: impl Into<String>, value: Value) -> Self {
        Self {
            key,
            kind,
            label: label.into(),
            detail: String::new(),
            value,
            options: Vec::new(),
            items: Vec::new(),
            enabled: true,
            visible: true,
            error: None,
            placeholder: String::new(),
            select: None,
            min: 0,
            max: 0,
            action: None,
        }
    }

    pub fn text(key: &'static str, label: &str, value: impl Into<String>) -> Self {
        Self::new(Kind::Text, key, label, Value::Text(value.into()))
    }

    pub fn password(key: &'static str, label: &str) -> Self {
        Self::new(Kind::Password, key, label, Value::Text(String::new()))
    }

    pub fn choice<T: Into<String>>(
        key: &'static str,
        label: &str,
        options: impl IntoIterator<Item = T>,
        selected: usize,
    ) -> Self {
        let options = options.into_iter().map(Into::into).collect();
        let value = Value::Number(selected as i64);
        Self { options, ..Self::new(Kind::Choice, key, label, value) }
    }

    pub fn switch(key: &'static str, label: &str, on: bool) -> Self {
        Self::new(Kind::Switch, key, label, Value::Bool(on))
    }

    pub fn check(key: &'static str, label: &str) -> Self {
        Self::new(Kind::Check, key, label, Value::Bool(false))
    }

    pub fn number(key: &'static str, label: &str, value: i64, min: i64, max: i64) -> Self {
        Self { min, max, ..Self::new(Kind::Number, key, label, Value::Number(value)) }
    }

    pub fn info(key: &'static str, label: &str, value: impl Into<String>) -> Self {
        Self::new(Kind::Info, key, label, Value::Text(value.into()))
    }

    pub fn keycap(label: &str, keys: &str) -> Self {
        Self::new(Kind::Keycap, "", label, Value::Text(keys.into()))
    }

    pub fn swatches(key: &'static str, label: &str, value: &str) -> Self {
        Self::new(Kind::Swatches, key, label, Value::Text(value.into()))
    }

    pub fn note(text: impl Into<String>) -> Self {
        Self::new(Kind::Note, "", "", Value::Text(text.into()))
    }

    pub fn list(kind: Kind, key: &'static str, items: Vec<Item>) -> Self {
        Self { items, ..Self::new(kind, key, "", Value::Number(-1)) }
    }

    pub fn detail(self, detail: impl Into<String>) -> Self {
        Self { detail: detail.into(), ..self }
    }

    pub fn placeholder(self, placeholder: impl Into<String>) -> Self {
        Self { placeholder: placeholder.into(), ..self }
    }

    pub fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }

    pub fn visible(self, visible: bool) -> Self {
        Self { visible, ..self }
    }
}

#[derive(Clone, Default, Serialize)]
pub struct Group {
    pub title: String,
    pub detail: String,
    /// Bouton de l'en-tête : clé, libellé, actif.
    pub action: Option<(&'static str, &'static str, bool)>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    Plain,
    Suggested,
    Destructive,
}

#[derive(Clone, Serialize)]
pub struct Button {
    pub id: &'static str,
    pub label: String,
    pub style: Style,
    pub enabled: bool,
}

#[derive(Clone, Default, Serialize)]
pub struct Form {
    pub title: String,
    pub body: String,
    /// Icône en tête : élément décrit par les propriétés, ou l'application.
    pub icon: Option<serde_json::Value>,
    pub groups: Vec<Group>,
    pub buttons: Vec<Button>,
    /// Bouton de la touche Entrée.
    pub default: Option<&'static str>,
    /// Champ qui prend le clavier.
    pub focus: Option<&'static str>,
    /// Grand panneau, au lieu d'une question courte.
    pub panel: bool,
    /// Bulle sous l'élément sélectionné.
    pub anchored: bool,
}

/// Réponse quand la fenêtre se ferme, avec Échap ou d'un clic à côté.
pub const CANCEL: &str = "cancel";

impl Form {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self { title: title.into(), body: body.into(), ..Self::default() }
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = Row>) -> Self {
        self.groups.push(Group { rows: rows.into_iter().collect(), ..Group::default() });
        self
    }

    pub fn group(mut self, title: &str, rows: impl IntoIterator<Item = Row>) -> Self {
        self = self.rows(rows);
        if let Some(group) = self.groups.last_mut() {
            group.title = title.into();
        }
        self
    }

    pub fn cancel(self, label: &str) -> Self {
        self.button(CANCEL, label, Style::Plain)
    }

    pub fn button(mut self, id: &'static str, label: impl Into<String>, style: Style) -> Self {
        self.buttons.push(Button { id, label: label.into(), style, enabled: true });
        self
    }

    /// Bouton principal, lancé par Entrée.
    pub fn accept(mut self, id: &'static str, label: &str) -> Self {
        self.default = Some(id);
        self.button(id, label, Style::Suggested)
    }

    pub fn focus(self, key: &'static str) -> Self {
        Self { focus: Some(key), ..self }
    }

    pub fn row(&mut self, key: &str) -> Option<&mut Row> {
        self.groups.iter_mut().flat_map(|g| &mut g.rows).find(|r| r.key == key)
    }

    pub fn value(&self, key: &str) -> Value {
        let rows = self.groups.iter().flat_map(|g| &g.rows);
        rows.into_iter().find(|r| r.key == key).map_or(Value::Bool(false), |r| r.value.clone())
    }

    pub fn text(&self, key: &str) -> String {
        self.value(key).text().to_owned()
    }

    pub fn enable(&mut self, id: &str, enabled: bool) {
        if let Some(button) = self.buttons.iter_mut().find(|b| b.id == id) {
            button.enabled = enabled;
        }
    }
}

type OnChange = Rc<dyn Fn(&Rc<Dialog>, &str)>;

pub struct Dialog {
    pub id: u64,
    window: u64,
    pub form: RefCell<Form>,
    on_change: RefCell<Option<OnChange>>,
    reply: async_channel::Sender<String>,
    replies: async_channel::Receiver<String>,
}

impl Dialog {
    pub fn open(window: &Window, form: Form) -> Rc<Self> {
        Self::open_in(window.id, form, None)
    }

    /// `on_change` reçoit la clé du champ modifié, ou du bouton pressé dans une ligne.
    pub fn with_changes(
        window: &Window,
        form: Form,
        on_change: impl Fn(&Rc<Self>, &str) + 'static,
    ) -> Rc<Self> {
        Self::open_in(window.id, form, Some(Rc::new(on_change)))
    }

    fn open_in(window: u64, form: Form, on_change: Option<OnChange>) -> Rc<Self> {
        let (reply, replies) = async_channel::bounded(1);
        let dialog = Rc::new(Self {
            id: app::new_id(),
            window,
            form: RefCell::new(form),
            on_change: RefCell::new(on_change),
            reply,
            replies,
        });
        app::state().dialogs.borrow_mut().push(Rc::clone(&dialog));
        dialog.publish();
        dialog
    }

    /// Bouton pressé, ou [`CANCEL`].
    pub async fn answer(&self) -> String {
        self.replies.recv().await.unwrap_or_else(|_| CANCEL.into())
    }

    pub fn publish(&self) {
        let form = self.form.borrow();
        app::send(&json!({
            "type": "dialog", "id": self.id, "window": self.window, "form": &*form,
        }));
    }

    pub fn update(&self, change: impl FnOnce(&mut Form)) {
        change(&mut self.form.borrow_mut());
        self.publish();
    }

    pub fn is_open(&self) -> bool {
        app::state().dialogs.borrow().iter().any(|d| d.id == self.id)
    }

    pub fn close(&self) {
        self.end(CANCEL);
    }

    fn end(&self, button: &str) {
        app::state().dialogs.borrow_mut().retain(|d| d.id != self.id);
        self.on_change.take();
        app::send(&json!({ "type": "dialog-closed", "id": self.id }));
        let _ = self.reply.try_send(button.to_owned());
    }
}

fn find(id: u64) -> Option<Rc<Dialog>> {
    app::state().dialogs.borrow().iter().find(|d| d.id == id).cloned()
}

/// Champ modifié dans l'interface. Une clé inconnue ou une ligne inactive est ignorée.
pub fn set_field(id: u64, key: &str, value: Value) {
    let Some(dialog) = find(id) else { return };
    {
        let mut form = dialog.form.borrow_mut();
        let button = form
            .groups
            .iter()
            .any(|g| g.action.is_some_and(|(name, _, enabled)| enabled && name == key));
        match form.row(key) {
            Some(row) if row.enabled && row.visible => {
                let same = std::mem::discriminant(&row.value) == std::mem::discriminant(&value);
                if same && row.kind != Kind::Info {
                    row.value = value;
                } else if row.action.is_none() {
                    return;
                }
            }
            _ if button => {}
            _ => return,
        }
    }
    let on_change = dialog.on_change.borrow().clone();
    if let Some(on_change) = on_change {
        on_change(&dialog, key);
    }
}

pub fn answer(id: u64, button: &str) {
    let Some(dialog) = find(id) else { return };
    let allowed = button == CANCEL
        || dialog.form.borrow().buttons.iter().any(|b| b.id == button && b.enabled);
    if allowed {
        dialog.end(button);
    }
}

/// Une fenêtre qui se ferme annule ses questions.
pub fn window_closed(window: u64) {
    let open: Vec<_> =
        app::state().dialogs.borrow().iter().filter(|d| d.window == window).cloned().collect();
    for dialog in open {
        dialog.close();
    }
}
