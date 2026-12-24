//! Renommage par lot, avec aperçu en direct.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use hdg_files_core::batch_rename::{Case, Item, Rule, preview};

use super::{alert, group};
use crate::item::FileItem;
use crate::jobs;
use crate::page::Page;
use crate::window::Window;

pub fn show(window: &Rc<Window>, page: &Rc<Page>, selection: &[FileItem]) {
    let files: Vec<gio::File> = selection.iter().map(FileItem::file).collect();
    // Un même nom peut se trouver dans deux dossiers : le contrôle des doublons serait faux.
    if files.iter().any(|f| f.parent().map(|p| p.uri()) != files[0].parent().map(|p| p.uri())) {
        alert(
            "Renommage par lot impossible",
            "Les éléments choisis sont dans des dossiers différents.",
            &[("close", "Fermer")],
        )
        .present(Some(&window.widget));
        return;
    }
    let items: Vec<Item> = selection
        .iter()
        .map(|i| {
            i.with(|e| Item { name: e.name.clone(), is_dir: e.is_dir(), modified: e.modified })
        })
        .collect();
    let mut others = page.names();
    for item in &items {
        others.remove(&item.name);
    }

    let mode = adw::ComboRow::builder()
        .title("Méthode")
        .model(&gtk::StringList::new(&["Modèle", "Rechercher et remplacer", "Casse"]))
        .build();
    let pattern =
        adw::EntryRow::builder().activates_default(true).title("Modèle").text("{nom}").build();
    let start = adw::SpinRow::with_range(0.0, 1_000_000.0, 1.0);
    start.set_title("Premier numéro");
    start.set_value(1.0);
    let find = adw::EntryRow::builder().activates_default(true).title("Rechercher").build();
    let with = adw::EntryRow::builder().activates_default(true).title("Remplacer par").build();
    let case = adw::ComboRow::builder()
        .title("Transformer en")
        .model(&gtk::StringList::new(&["minuscules", "MAJUSCULES", "Majuscule À Chaque Mot"]))
        .build();
    let help = gtk::Label::builder()
        .label("Marqueurs : {nom}, {n}, {nn}, {nnn}, {date}. L'extension est conservée.")
        .css_classes(["caption", "dim-label"])
        .xalign(0.0)
        .wrap(true)
        .build();
    let rows: [&gtk::Widget; 6] = [
        mode.upcast_ref(),
        pattern.upcast_ref(),
        start.upcast_ref(),
        find.upcast_ref(),
        with.upcast_ref(),
        case.upcast_ref(),
    ];
    let options = group("", &rows);

    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .valign(gtk::Align::Start)
        .build();
    // Au-delà, l'aperçu ne se lit plus ; le contrôle porte toujours sur tous les éléments.
    let shown = items.len().min(200);
    let previews: Vec<adw::ActionRow> = items[..shown]
        .iter()
        .map(|item| {
            let row = adw::ActionRow::builder()
                .title_lines(1)
                .subtitle_lines(1)
                .subtitle(glib::markup_escape_text(&item.name))
                .build();
            list.append(&row);
            row
        })
        .collect();
    let scroll = gtk::ScrolledWindow::builder().child(&list).vexpand(true).build();

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_start(16)
        .margin_end(16)
        .margin_bottom(16)
        .build();
    content.append(&options);
    content.append(&help);
    content.append(&scroll);
    let accept = gtk::Button::builder().label("Renommer").css_classes(["suggested-action"]).build();
    let header = adw::HeaderBar::new();
    header.pack_end(&accept);
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&header);
    let dialog = adw::Dialog::builder()
        .title(format!("Renommer {} éléments", items.len()))
        .content_width(520)
        .content_height(640)
        .child(&view)
        .build();

    let names: Rc<RefCell<Vec<String>>> = Rc::default();
    let update = Rc::new(glib::clone!(
        #[strong]
        names,
        #[weak]
        mode,
        #[weak]
        pattern,
        #[weak]
        start,
        #[weak]
        find,
        #[weak]
        with,
        #[weak]
        case,
        #[weak]
        help,
        #[weak]
        accept,
        move || {
            let selected = mode.selected();
            pattern.set_visible(selected == 0);
            start.set_visible(selected == 0);
            help.set_visible(selected == 0);
            find.set_visible(selected == 1);
            with.set_visible(selected == 1);
            case.set_visible(selected == 2);
            let rule = match selected {
                0 => Rule::Template { pattern: pattern.text().into(), start: start.value() as u32 },
                1 => Rule::Replace { find: find.text().into(), with: with.text().into() },
                _ => Rule::Case(match case.selected() {
                    0 => Case::Lower,
                    1 => Case::Upper,
                    _ => Case::Title,
                }),
            };
            let results = preview(&items, &rule, &others);
            for (row, result) in previews.iter().zip(&results) {
                row.set_title(&glib::markup_escape_text(&result.name));
                row.set_tooltip_text(result.problem);
                if result.problem.is_some() {
                    row.add_css_class("error");
                } else {
                    row.remove_css_class("error");
                }
            }
            let valid = results.iter().all(|r| r.problem.is_none());
            let changes = results.iter().zip(&items).any(|(r, i)| r.name != i.name);
            accept.set_sensitive(valid && changes);
            names.replace(results.into_iter().map(|r| r.name).collect());
        }
    ));
    for combo in [&mode, &case] {
        let update = Rc::clone(&update);
        combo.connect_selected_notify(move |_| update());
    }
    for entry in [&pattern, &find, &with] {
        let update = Rc::clone(&update);
        entry.connect_changed(move |_| update());
    }
    let changed = Rc::clone(&update);
    start.connect_value_notify(move |_| changed());
    update();

    let weak = Rc::downgrade(window);
    dialog.set_default_widget(Some(&accept));
    accept.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            if let Some(window) = weak.upgrade() {
                jobs::rename(&window, files.iter().cloned().zip(names.take()).collect());
            }
            dialog.close();
        }
    ));
    dialog.present(Some(&window.widget));
}
