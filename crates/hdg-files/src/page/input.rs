//! Souris et clavier dans les vues, et départ d'un glissement. Son arrivée est dans `drops`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use super::cells::set_class;
use super::drops::{
    Choice, Decision, drop_target, follow_drag, receive, receive_trash, trash_choice, watch_drag,
};
use super::{Page, zoom};
use crate::item::FileItem;
use crate::location::Location;
use crate::{app, clipboard, menus};

/// Raccourcis actifs quand la vue a le focus, et non une zone de saisie.
pub const VIEW_KEYS: [(&str, &str); 15] = [
    ("<Control>c", "win.copy"),
    ("<Control>x", "win.cut"),
    ("<Control>v", "win.paste"),
    ("<Control>m", "win.link"),
    ("<Control>a", "win.select-all"),
    ("<Control><Shift>i", "win.invert-selection"),
    ("<Control>z", "win.undo"),
    ("<Control><Shift>z", "win.redo"),
    ("Delete", "win.trash"),
    ("<Shift>Delete", "win.delete"),
    ("F2", "win.rename"),
    ("space", "win.preview"),
    ("BackSpace", "win.go-up"),
    ("<Alt>Return", "win.properties"),
    ("<Control>Return", "win.open-tab"),
];

/// Les mêmes pour le sélecteur, où aucune touche ne modifie de fichier.
const PICKER_KEYS: [(&str, &str); 4] = [
    ("<Control>a", "win.select-all"),
    ("<Control><Shift>i", "win.invert-selection"),
    ("BackSpace", "win.go-up"),
    ("<Control>Return", "win.accept"),
];

impl Page {
    pub(super) fn setup_input(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let activate = move |position: u32| {
            let Some(page) = weak.upgrade() else { return };
            // Entrée ouvre toute la sélection. Au clic simple, seul l'élément visé compte.
            let single_click = app::state().config.borrow().single_click;
            if single_click || !page.selection.is_selected(position) {
                page.select_only(position);
            }
            if let Some(host) = page.host() {
                WidgetExt::activate_action(&host.toplevel(), "win.open", None).ok();
            }
        };
        self.grid.connect_activate(glib::clone!(
            #[strong]
            activate,
            move |_, position| activate(position)
        ));
        self.list.connect_activate(move |_, position| activate(position));

        for view in [self.grid.upcast_ref::<gtk::Widget>(), self.list.upcast_ref()] {
            self.add_buttons(view);
            self.add_path_keys(view);
            view.add_controller(open_selection());
            // GTK retire le clavier à une vue cachée, le temps de lire le dossier.
            let weak = Rc::downgrade(self);
            view.connect_map(move |view| {
                if weak.upgrade().is_some_and(|page| page.focus_waiting.replace(false))
                    && !view.root().and_then(|r| r.focus()).is_some_and(|f| f.is::<gtk::Text>())
                {
                    view.grab_focus();
                }
            });
            if self.is_picker() {
                view.add_controller(view_shortcuts(&PICKER_KEYS));
            } else {
                self.add_menu(view);
                self.add_drop(view);
                view.add_controller(view_shortcuts(&VIEW_KEYS));
            }
        }
        // Le menu et le dépôt restent possibles dans un dossier vide.
        if !self.is_picker() {
            self.add_menu(self.status.upcast_ref());
            self.add_drop(self.status.upcast_ref());
        }

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        let travel = Cell::new(0.0);
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |controller, _, dy| {
            if let Some(page) = weak.upgrade() {
                page.keep_top.set(false);
            }
            if !controller.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            // Un pavé tactile envoie de petits pas : on les cumule jusqu'à un cran.
            travel.set(travel.get() + dy);
            if travel.get().abs() >= 1.0 {
                zoom(if travel.get() < 0.0 { 1 } else { -1 });
                travel.set(0.0);
            }
            glib::Propagation::Stop
        });
        self.root.add_controller(scroll);
    }

    /// « / » et « ~ » commencent la saisie d'un chemin.
    fn add_path_keys(self: &Rc<Self>, view: &gtk::Widget) {
        let keys = gtk::ShortcutController::new();
        for (key, text) in [("slash", "/"), ("asciitilde", "~/")] {
            let weak = Rc::downgrade(self);
            let action = gtk::CallbackAction::new(move |_, _| {
                if let Some(host) = weak.upgrade().and_then(|p| p.host()) {
                    host.path_bar().edit_with(text);
                }
                glib::Propagation::Stop
            });
            keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(key),
                Some(action),
            ));
        }
        view.add_controller(keys);
    }

    /// Clic droit, appui long et touche Menu.
    fn add_menu(self: &Rc<Self>, view: &gtk::Widget) {
        let popup = {
            let weak = Rc::downgrade(self);
            move |view: &gtk::Widget, x: f64, y: f64| {
                if let Some(page) = weak.upgrade() {
                    page.popup_menu(view, x, y);
                }
            }
        };
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        click.connect_pressed(glib::clone!(
            #[strong]
            popup,
            move |gesture, _, x, y| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                if let Some(view) = gesture.widget() {
                    popup(&view, x, y);
                }
            }
        ));
        view.add_controller(click);

        let press = gtk::GestureLongPress::builder().touch_only(true).build();
        press.connect_pressed(glib::clone!(
            #[strong]
            popup,
            move |gesture, x, y| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                if let Some(view) = gesture.widget() {
                    popup(&view, x, y);
                }
            }
        ));
        view.add_controller(press);

        let keys = gtk::ShortcutController::new();
        let weak = Rc::downgrade(self);
        let action = gtk::CallbackAction::new(move |view, _| {
            let Some(page) = weak.upgrade() else { return glib::Propagation::Proceed };
            page.popup_menu_for_selection(view);
            glib::Propagation::Stop
        });
        let trigger = gtk::ShortcutTrigger::parse_string("Menu|<Shift>F10");
        keys.add_shortcut(gtk::Shortcut::new(trigger, Some(action)));
        view.add_controller(keys);
    }

    fn popup_menu(&self, view: &gtk::Widget, x: f64, y: f64) {
        match self.item_under(view, x, y).and_then(|(item, _)| self.position_of(&item)) {
            Some(position) => {
                if !self.selection.is_selected(position) {
                    self.select_only(position);
                }
                self.show_menu(view, x, y, true);
            }
            None => {
                self.selection.unselect_all();
                self.show_menu(view, x, y, false);
            }
        }
    }

    fn popup_menu_for_selection(&self, view: &gtk::Widget) {
        let anchor = self.selected_items().first().and_then(|item| self.widget_of(item));
        let point = anchor.and_then(|widget| {
            let center = gtk::graphene::Point::new(
                widget.width() as f32 / 2.0,
                widget.height() as f32 / 2.0,
            );
            widget.compute_point(view, &center)
        });
        match point {
            Some(p) => self.show_menu(view, f64::from(p.x()), f64::from(p.y()), true),
            None => self.show_menu(view, 24.0, 24.0, false),
        }
    }

    fn show_menu(&self, view: &gtk::Widget, x: f64, y: f64, on_items: bool) {
        let model = if on_items {
            menus::selection(&self.selected(), &self.location(), self.is_searching())
        } else {
            menus::background(&self.location())
        };
        popup(view, &model, x, y);
    }

    /// Clic du milieu : nouvel onglet. Boutons latéraux : historique.
    fn add_buttons(self: &Rc<Self>, view: &gtk::Widget) {
        let click = gtk::GestureClick::builder().button(0).build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |gesture, _, x, y| {
            let (Some(page), Some(view)) = (weak.upgrade(), gesture.widget()) else { return };
            match gesture.current_button() {
                gdk::BUTTON_MIDDLE => {
                    let Some((item, _)) = page.item_under(&view, x, y) else { return };
                    if item.is_dir()
                        && let Some(window) = page.host.manager()
                    {
                        window.add_tab(Location::Folder(item.file()), false);
                    }
                }
                8 => page.go_back(),
                9 => page.go_forward(),
                _ => return,
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        view.add_controller(click);
    }

    // ── Glisser-déposer ───────────────────────────────────────────────────────────────────────

    pub(super) fn add_drag(self: &Rc<Self>, widget: &gtk::Box, cell: &gtk::ListItem) {
        if self.is_picker() {
            return;
        }
        let source = gtk::DragSource::builder()
            .actions(gdk::DragAction::COPY | gdk::DragAction::MOVE)
            .build();
        let weak = Rc::downgrade(self);
        source.connect_prepare(glib::clone!(
            #[strong]
            weak,
            #[weak]
            cell,
            #[upgrade_or]
            None,
            move |_, _, _| {
                let page = weak.upgrade()?;
                if !cell.is_selected() {
                    page.select_only(cell.position());
                }
                let files = page.selected_files();
                (!files.is_empty()).then(|| clipboard::files_provider(&files))
            }
        ));
        source.connect_drag_begin(move |source, drag| {
            watch_drag(source, drag);
            let Some(page) = weak.upgrade() else { return };
            let items = page.selected_items();
            let Some(first) = items.first() else { return };
            let image = gtk::Image::builder().pixel_size(48).build();
            match first.thumbnail() {
                Some(texture) => image.set_paintable(Some(&texture)),
                None => {
                    let accent = crate::theme::folder_accent(&app::state().config.borrow());
                    first.with(|e| crate::icons::show(&image, e, accent));
                }
            }
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&image);
            if items.len() > 1 {
                let count = gtk::Label::builder()
                    .label(items.len().to_string())
                    .css_classes(["status-pill"])
                    .valign(gtk::Align::Center)
                    .build();
                content.append(&count);
            }
            gtk::DragIcon::for_drag(drag).downcast_ref::<gtk::DragIcon>().inspect(|icon| {
                icon.set_child(Some(&content));
            });
            source.set_icon(gdk::Paintable::NONE, 0, 0);
        });
        widget.add_controller(source);

        // Sans cela, la sélection au rectangle démarre aussi et son cadre reste à l'écran.
        let press = gtk::GestureClick::new();
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        let set_rubberband = |page: &Weak<Self>, enabled| {
            if let Some(page) = page.upgrade() {
                page.grid.set_enable_rubberband(enabled);
                page.list.set_enable_rubberband(enabled);
            }
        };
        let weak = Rc::downgrade(self);
        press.connect_pressed(glib::clone!(
            #[strong]
            weak,
            move |_, _, _, _| set_rubberband(&weak, false)
        ));
        press.connect_end(move |_, _| set_rubberband(&weak, true));
        widget.add_controller(press);
    }

    fn add_drop(self: &Rc<Self>, view: &gtk::Widget) {
        let target = drop_target();
        let decision = Rc::new(Decision::default());
        // Le dossier visé dans la vue, à la place de celui qu'elle affiche.
        let highlighted: Rc<RefCell<Option<gtk::Widget>>> = Rc::default();
        let highlight = {
            let highlighted = Rc::clone(&highlighted);
            move |new: Option<gtk::Widget>| {
                // Presque tous les mouvements restent sur la même cible : ne rien redessiner.
                if *highlighted.borrow() == new {
                    return;
                }
                if let Some(new) = &new {
                    set_class(new, "drop-folder", true);
                }
                if let Some(old) = highlighted.replace(new) {
                    set_class(&old, "drop-folder", false);
                }
            }
        };
        let weak = Rc::downgrade(self);
        let choose = {
            let (weak, decision, highlight) =
                (weak.clone(), Rc::clone(&decision), highlight.clone());
            move |target: &gtk::DropTarget, x: f64, y: f64| {
                let (Some(page), Some(view)) = (weak.upgrade(), target.widget()) else {
                    return Choice::REFUSED;
                };
                let folder = page.item_under(&view, x, y).filter(|(item, _)| item.is_dir());
                if let Some((item, holder)) = folder {
                    let choice = decision.choose(target, &item.file());
                    if choice.is_accepted() || matches!(choice, Choice::Waiting) {
                        highlight(choice.is_accepted().then_some(holder));
                        return choice;
                    }
                }
                highlight(None);
                match page.location() {
                    Location::Folder(folder) => decision.choose(target, &folder),
                    Location::Trash => trash_choice(target),
                    _ => Choice::REFUSED,
                }
            }
        };
        follow_drag(&target, choose);
        target.connect_leave(glib::clone!(
            #[strong]
            decision,
            #[strong]
            highlight,
            move |_| {
                decision.reset();
                highlight(None);
            }
        ));
        target.connect_drop(move |target, value, x, y| {
            highlight(None);
            let (Some(page), Some(view)) = (weak.upgrade(), target.widget()) else { return false };
            let Some(window) = page.host.manager() else { return false };
            let Ok(list) = value.get::<gdk::FileList>() else { return false };
            let onto = page.item_under(&view, x, y).map(|(item, _)| item).filter(FileItem::is_dir);
            let dest = match (onto, page.location()) {
                (Some(folder), _) => folder.file(),
                (None, Location::Folder(folder)) => folder,
                (None, Location::Trash) => return receive_trash(&window, target, list.files()),
                _ => return false,
            };
            receive(&window, target, decision.choose(target, &dest), list.files(), dest)
        });
        view.add_controller(target);
    }
}

/// Entrée quand aucun élément n'a le clavier, par exemple après Ctrl+A dans un dossier que l'on
/// vient d'ouvrir. Sinon l'élément la traite lui-même.
fn open_selection() -> gtk::ShortcutController {
    let controller = gtk::ShortcutController::new();
    let action = gtk::CallbackAction::new(|view, _| {
        if !view.has_focus() {
            return glib::Propagation::Proceed;
        }
        let _ = view.activate_action("win.open", None);
        glib::Propagation::Stop
    });
    let trigger = gtk::ShortcutTrigger::parse_string("Return|KP_Enter|ISO_Enter");
    controller.add_shortcut(gtk::Shortcut::new(trigger, Some(action)));
    controller
}

fn view_shortcuts(keys: &'static [(&str, &str)]) -> gtk::ShortcutController {
    let controller = gtk::ShortcutController::new();
    // Avant les raccourcis de GtkListBase, qui réservent la barre d'espace à la sélection.
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    for (keys, name) in keys {
        let action = gtk::CallbackAction::new(move |view, _| {
            // La bulle de renommage est un descendant de la vue : la saisie passe d'abord.
            let typing = view
                .root()
                .and_then(|r| r.focus())
                .is_some_and(|focus| focus.is::<gtk::Text>() || focus.is::<gtk::TextView>());
            if typing {
                return glib::Propagation::Proceed;
            }
            let _ = view.activate_action(name, None);
            glib::Propagation::Stop
        });
        controller.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string(keys),
            Some(action),
        ));
    }
    controller
}

/// Affiche `model` au point donné, puis détruit la bulle une fois fermée.
pub fn popup(parent: &gtk::Widget, model: &gio::Menu, x: f64, y: f64) {
    // Une vue en liste ou en grille ne replace pas ses bulles quand leur taille change : le menu
    // serait tronqué. On l'attache au premier ancêtre qui a un gestionnaire de disposition.
    let mut host = parent.clone();
    while host.layout_manager().is_none() {
        let Some(up) = host.parent() else { break };
        host = up;
    }
    let point = gtk::graphene::Point::new(x as f32, y as f32);
    let point = parent.compute_point(&host, &point).unwrap_or(point);

    let menu = gtk::PopoverMenu::from_model(Some(model));
    menu.set_parent(&host);
    menu.set_has_arrow(false);
    menu.set_halign(gtk::Align::Start);
    menu.set_pointing_to(Some(&gdk::Rectangle::new(point.x() as i32, point.y() as i32, 1, 1)));
    let back = parent.downgrade();
    menu.connect_closed(move |menu| {
        if let Some(view) = back.upgrade() {
            view.grab_focus();
        }
        // L'action choisie s'exécute après la fermeture : on détache au tour suivant.
        let menu = menu.clone();
        glib::idle_add_local_once(move || menu.unparent());
    });
    menu.popup();
}
