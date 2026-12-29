//! Sélection et déplacement au clavier. L'interface transmet les gestes, la page en tire la suite.

use std::collections::HashSet;

use hdg_files_core::{Entry, format};
use serde_json::json;

use super::{Model, Page};
use crate::protocol::Step;
use crate::{actions, app};

impl Model {
    fn set(&mut self, item: usize, on: bool) {
        let was = std::mem::replace(&mut self.items[item].selected, on);
        match (was, on) {
            (false, true) => self.selected += 1,
            (true, false) => self.selected -= 1,
            _ => {}
        }
    }

    fn clear(&mut self) {
        // Un dossier de 100 000 éléments sans sélection ne doit rien coûter.
        if self.selected > 0 {
            self.items.iter_mut().for_each(|i| i.selected = false);
            self.selected = 0;
        }
    }

    fn position(&self, item: usize) -> Option<usize> {
        self.shown.iter().position(|i| *i == item)
    }

    /// Sélectionne de l'ancre jusqu'au rang `to`.
    fn extend(&mut self, to: usize) {
        let from = self.anchor.and_then(|a| self.position(a)).unwrap_or(to);
        for rank in from.min(to)..=from.max(to) {
            self.set(self.shown[rank], true);
        }
    }
}

impl Page {
    pub fn selected(&self) -> Vec<Entry> {
        let model = self.model.borrow();
        if model.selected == 0 {
            return Vec::new();
        }
        let items = model.shown.iter().map(|i| &model.items[*i]);
        items.filter(|i| i.selected).map(|i| i.entry.clone()).collect()
    }

    pub fn selected_files(&self) -> Vec<gio::File> {
        let model = self.model.borrow();
        if model.selected == 0 {
            return Vec::new();
        }
        let items = model.shown.iter().map(|i| &model.items[*i]);
        items.filter(|i| i.selected).map(|i| i.entry.file.clone()).collect()
    }

    pub fn has_selection(&self) -> bool {
        self.model.borrow().selected > 0
    }

    pub fn is_selected(&self, index: usize) -> bool {
        let model = self.model.borrow();
        model.shown.get(index).is_some_and(|i| model.items[*i].selected)
    }

    /// Rang affiché de l'élément courant.
    pub fn cursor(&self) -> Option<usize> {
        let model = self.model.borrow();
        model.cursor.and_then(|c| model.position(c))
    }

    /// Une sélection faite à la main : un élément attendu qui arriverait plus tard ne doit pas la
    /// reprendre.
    fn chosen(&self) {
        if !self.loading.get() {
            self.pending_select.borrow_mut().clear();
        }
        self.selection_changed();
    }

    pub(super) fn selection_changed(&self) {
        self.publish_marks();
        if let Some(window) = self.window() {
            window.selection_changed();
        }
    }

    pub fn select_only(&self, index: usize) {
        {
            let mut model = self.model.borrow_mut();
            let Some(&item) = model.shown.get(index) else { return };
            model.clear();
            model.set(item, true);
            model.cursor = Some(item);
            model.anchor = Some(item);
        }
        self.chosen();
    }

    pub fn select_none(&self) {
        self.model.borrow_mut().clear();
        self.chosen();
    }

    pub fn select_all(&self) {
        if !self.is_multiple() {
            return;
        }
        {
            let mut model = self.model.borrow_mut();
            for rank in 0..model.shown.len() {
                let item = model.shown[rank];
                model.set(item, true);
            }
        }
        self.chosen();
    }

    pub fn invert_selection(&self) {
        if !self.is_multiple() {
            return;
        }
        {
            let mut model = self.model.borrow_mut();
            for rank in 0..model.shown.len() {
                let item = model.shown[rank];
                let on = !model.items[item].selected;
                model.set(item, on);
            }
        }
        self.chosen();
    }

    pub fn press(&self, index: usize, ctrl: bool, shift: bool) {
        if !self.is_multiple() || (!ctrl && !shift) {
            self.select_only(index);
            return;
        }
        {
            let mut model = self.model.borrow_mut();
            let Some(&item) = model.shown.get(index) else { return };
            if shift {
                if !ctrl {
                    model.clear();
                }
                model.extend(index);
            } else {
                let on = !model.items[item].selected;
                model.set(item, on);
                model.anchor = Some(item);
            }
            model.cursor = Some(item);
        }
        self.chosen();
    }

    /// Flèches, début, fin et pages. `extend` avec Maj, `keep` avec Ctrl.
    pub fn step(&self, by: Step, columns: usize, rows: usize, extend: bool, keep: bool) {
        let count = self.count();
        if count == 0 {
            return;
        }
        let columns = columns.clamp(1, 1000);
        let page = columns * rows.clamp(1, 1000);
        let last = count - 1;
        let next = match (self.cursor(), by) {
            (_, Step::Home) => 0,
            (_, Step::End) => last,
            // Rien n'a encore le clavier : la première touche prend le premier élément.
            (None, _) => 0,
            (Some(at), Step::Left) => at.saturating_sub(1),
            (Some(at), Step::Right) => (at + 1).min(last),
            (Some(at), Step::Up) => at.checked_sub(columns).unwrap_or(at),
            // La dernière ligne est souvent incomplète : on y va quand même.
            (Some(at), Step::Down) if at / columns < last / columns => (at + columns).min(last),
            (Some(at), Step::Down) => at,
            (Some(at), Step::PageUp) => {
                if at >= page {
                    at - page
                } else {
                    at % columns
                }
            }
            (Some(at), Step::PageDown) => (at + page).min(last),
        };
        let extend = extend && self.is_multiple();
        {
            let mut model = self.model.borrow_mut();
            let item = model.shown[next];
            if extend {
                if model.anchor.is_none() {
                    model.anchor = model.cursor.or(Some(item));
                }
                if !keep {
                    model.clear();
                }
                model.extend(next);
            } else if !keep {
                model.clear();
                model.set(item, true);
                model.anchor = Some(item);
            }
            model.cursor = Some(item);
        }
        self.reveal.set(true);
        self.chosen();
    }

    /// Bascule l'élément courant (Ctrl+Espace).
    pub fn toggle_cursor(&self) {
        if let Some(index) = self.cursor() {
            self.press(index, true, false);
        }
    }

    /// Rectangle tracé à la souris, en lignes et colonnes de la vue.
    pub fn band(
        &self,
        start: bool,
        add: bool,
        rows: [usize; 2],
        columns: [usize; 2],
        width: usize,
    ) {
        if !self.is_multiple() {
            return;
        }
        {
            let mut model = self.model.borrow_mut();
            if start {
                let kept = model.shown.iter().copied().filter(|i| add && model.items[*i].selected);
                model.band = kept.collect();
            }
            model.clear();
            for item in std::mem::take(&mut model.band) {
                model.set(item, true);
                model.band.insert(item);
            }
            let width = width.max(1);
            let last_row = model.shown.len() / width;
            for row in rows[0]..=rows[1].min(last_row) {
                for column in columns[0]..=columns[1].min(width - 1) {
                    if let Some(&item) = model.shown.get(row * width + column) {
                        model.set(item, true);
                        model.cursor = Some(item);
                        model.anchor = Some(item);
                    }
                }
            }
        }
        self.chosen();
    }

    /// Double clic, ou clic si les préférences le demandent.
    pub fn open(&self, index: usize, new_tab: bool) {
        let Some(window) = self.window() else { return };
        if new_tab {
            // Clic du milieu : sans toucher à la sélection.
            if let Some(entry) = self.entry_at(index).filter(Entry::is_dir)
                && window.is_manager()
            {
                window.add_tab(crate::location::Location::Folder(entry.file), false);
            }
            return;
        }
        if app::state().config.borrow().single_click || !self.is_selected(index) {
            self.select_only(index);
        }
        actions::run(&window, "open");
    }

    /// Passe à l'élément voisin, pour l'aperçu.
    pub fn select_neighbour(&self, offset: i32) -> Option<Entry> {
        let current = {
            let model = self.model.borrow();
            model.shown.iter().position(|i| model.items[*i].selected).unwrap_or(0)
        };
        let next = current.checked_add_signed(offset as isize).filter(|i| *i < self.count())?;
        self.reveal.set(true);
        self.select_only(next);
        self.entry_at(next)
    }

    /// Prend le premier résultat si rien n'est choisi.
    pub fn select_first(&self) {
        if !self.has_selection() && self.count() > 0 {
            self.reveal.set(true);
            self.select_only(0);
        }
    }

    /// Sélectionne les éléments attendus déjà présents, et amène le premier à l'écran.
    pub(super) fn apply_pending_select(&self) {
        let wanted = self.pending_select.borrow().clone();
        if wanted.is_empty() {
            return;
        }
        let complete = {
            let mut model = self.model.borrow_mut();
            let found: HashSet<usize> =
                wanted.iter().filter_map(|uri| model.by_uri.get(uri).copied()).collect();
            let present: Vec<usize> =
                model.shown.iter().copied().filter(|i| found.contains(i)).collect();
            let Some(&first) = present.first() else { return };
            model.clear();
            let count = if self.is_multiple() { present.len() } else { 1 };
            for item in &present[..count] {
                model.set(*item, true);
            }
            model.cursor = Some(first);
            model.anchor = Some(first);
            present.len() == wanted.len()
        };
        self.reveal.set(true);
        if complete {
            self.pending_select.borrow_mut().clear();
        }
        self.selection_changed();
    }

    /// Sélection des lignes à l'écran, élément courant et résumé.
    pub(super) fn publish_marks(&self) {
        if !self.is_shown() {
            return;
        }
        let (first, count) = self.range.get();
        let model = self.model.borrow();
        let marks: String = model
            .shown
            .iter()
            .skip(first)
            .take(count)
            .map(|i| if model.items[*i].selected { '1' } else { '0' })
            .collect();
        let cursor = model.cursor.and_then(|c| model.position(c));
        let reveal = self.reveal.take();
        self.revealed.set(self.revealed.get() || reveal);
        let message = json!({
            "type": "marks",
            "page": self.id,
            "first": first,
            "marks": marks,
            "cursor": cursor,
            "reveal": reveal,
            "selected": model.selected,
            "summary": self.summary(&model),
        });
        drop(model);
        app::send(&message);
    }

    /// « « note.txt », 2 Kio » ou « 12 éléments sélectionnés, 3 Mio ».
    fn summary(&self, model: &Model) -> String {
        let mut selected = model.shown.iter().map(|i| &model.items[*i]).filter(|i| i.selected);
        match model.selected {
            0 if self.is_searching() && !model.shown.is_empty() => {
                format::count(model.shown.len() as u64, "résultat", "résultats")
            }
            0 => String::new(),
            1 => selected.next().map_or_else(String::new, |item| {
                let name = &item.entry.name;
                match item.children {
                    Some(n) if item.entry.is_dir() => {
                        format!("« {name} », {}", format::count(n, "élément", "éléments"))
                    }
                    _ if item.entry.is_dir() => format!("« {name} » sélectionné"),
                    _ => format!("« {name} », {}", format::size(item.entry.size)),
                }
            }),
            n => format!(
                "{} sélectionnés, {}",
                format::count(n as u64, "élément", "éléments"),
                format::size(selected.map(|i| i.entry.size).sum())
            ),
        }
    }
}
