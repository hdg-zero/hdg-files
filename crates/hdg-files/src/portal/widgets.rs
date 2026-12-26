//! Petits éléments de la fenêtre du sélecteur. Leurs textes viennent d'une application non
//! fiable : ils sont affichés sans balisage et ne peuvent pas élargir la fenêtre.

use adw::prelude::*;
use gtk::{glib, pango};
use hdg_files_core::chooser::{self, Choice, Method, Request};

/// Au-delà, une liste déroulante se filtre à la frappe.
const SEARCHABLE: usize = 15;

/// Au-delà, les choix de l'application défilent.
const INLINE: usize = 4;

/// Liste déroulante dont les textes longs sont abrégés. Celle de GTK s'élargirait avec eux.
pub fn drop_down(texts: &[&str], selected: usize, label: &str) -> gtk::DropDown {
    let list = gtk::DropDown::from_strings(texts);
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let Some(cell) = object.downcast_ref::<gtk::ListItem>() else { return };
        let label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(36)
            .build();
        cell.set_child(Some(&label));
    });
    factory.connect_bind(|_, object| {
        let Some(cell) = object.downcast_ref::<gtk::ListItem>() else { return };
        let text = cell.item().and_downcast::<gtk::StringObject>().map(|s| s.string());
        if let Some(label) = cell.child().and_downcast::<gtk::Label>() {
            label.set_label(text.as_deref().unwrap_or_default());
            label.set_tooltip_text(text.as_deref());
        }
    });
    list.set_factory(Some(&factory));
    if texts.len() > SEARCHABLE {
        list.set_expression(Some(gtk::PropertyExpression::new(
            gtk::StringObject::static_type(),
            gtk::Expression::NONE,
            "string",
        )));
        list.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
        list.set_enable_search(true);
    }
    list.set_valign(gtk::Align::Center);
    list.set_selected(selected as u32);
    list.update_property(&[gtk::accessible::Property::Label(label)]);
    list
}

/// Listes et cases à cocher de l'application. Leur état se relit avec [`Choices::values`].
pub struct Choices {
    pub widget: gtk::Widget,
    inputs: Vec<(Choice, Input)>,
}

enum Input {
    List(gtk::DropDown),
    Check(gtk::CheckButton),
}

impl Choices {
    pub fn new(choices: &[Choice]) -> Self {
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(18)
            .row_spacing(6)
            .max_children_per_line(4)
            .build();
        let mut inputs = Vec::new();
        for choice in choices {
            let label = gtk::Label::builder()
                .label(&choice.label)
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::End)
                .max_width_chars(32)
                .tooltip_text(&choice.label)
                .build();
            let (row, input): (gtk::Widget, _) = if choice.options.is_empty() {
                let check = gtk::CheckButton::builder()
                    .child(&label)
                    .active(choice.selected == "true")
                    .build();
                (check.clone().upcast(), Input::Check(check))
            } else {
                let texts: Vec<&str> = choice.options.iter().map(|(_, t)| t.as_str()).collect();
                let selected = choice.options.iter().position(|(id, _)| *id == choice.selected);
                let list = drop_down(&texts, selected.unwrap_or(0), &choice.label);
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.append(&label);
                row.append(&list);
                (row.upcast(), Input::List(list))
            };
            // La case de la FlowBox ne doit pas ajouter un arrêt à la touche Tab.
            flow.append(&gtk::FlowBoxChild::builder().child(&row).focusable(false).build());
            inputs.push((choice.clone(), input));
        }
        // Une longue liste défile au lieu de chasser les fichiers de la fenêtre.
        let widget: gtk::Widget = if choices.len() > INLINE {
            gtk::ScrolledWindow::builder()
                .child(&flow)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .min_content_height(130)
                .build()
                .upcast()
        } else {
            flow.upcast()
        };
        widget.set_visible(!choices.is_empty());
        Self { widget, inputs }
    }

    pub fn values(&self) -> Vec<(String, String)> {
        self.inputs
            .iter()
            .map(|(choice, input)| {
                let value = match input {
                    Input::Check(check) => check.is_active().to_string(),
                    Input::List(list) => choice
                        .options
                        .get(list.selected() as usize)
                        .map_or_else(|| choice.selected.clone(), |(id, _)| id.clone()),
                };
                (choice.id.clone(), value)
            })
            .collect()
    }
}

/// Bouton de validation, avec le texte et la touche d'accès demandés par l'application.
pub fn accept_button(request: &Request) -> gtk::Button {
    let text = request.accept_label.as_deref().unwrap_or(match request.method {
        Method::OpenFile if request.directory => "Choisir",
        Method::OpenFile => "Ouvrir",
        Method::SaveFile | Method::SaveFiles => "Enregistrer",
    });
    let label = gtk::Label::builder()
        .label(text)
        .use_underline(request.accept_label.is_some())
        .ellipsize(pango::EllipsizeMode::End)
        .max_width_chars(20)
        .build();
    let button = gtk::Button::builder()
        .child(&label)
        .action_name("win.accept")
        .css_classes(["suggested-action"])
        .build();
    label.set_mnemonic_widget(Some(&button));
    button
}

/// Nom de l'application, d'après son fichier `.desktop`, sinon son identifiant.
pub fn app_name(app_id: &str) -> String {
    let file = glib::KeyFile::new();
    let path = format!("applications/{app_id}.desktop");
    file.load_from_data_dirs(path, glib::KeyFileFlags::NONE)
        .and_then(|_| file.locale_string("Desktop Entry", "Name", None))
        .map(|name| chooser::clean_text(&name, 60))
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| app_id.to_owned())
}
