use super::*;

#[derive(Default)]
pub(super) struct Sheet {
    sql: String,
    last_sql: String,
    result: Option<Table>,
    source: Option<Source>,
    keys: Vec<String>,
    edits: Edits,
    widths: Vec<f32>,
    picked: Option<(usize, usize)>,
    scroll_x: f32,
    shown_at: f64,
}

pub(super) struct Tab {
    pub title: String,
    pub table: Option<Source>,
    sheet: Option<Sheet>,
}

impl DbPanel {
    pub(super) fn chooser(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: &[(String, String)],
        list_id: egui::Id,
    ) -> Option<crate::widgets::ProfileAction> {
        use crate::widgets::{Icon, ProfileAction, icon_hint};
        let mut action = None;
        ui.take_available_width();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr!("Подключения")).strong().color(pal.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::widgets::plus_button(ui, pal, egui::vec2(26.0, 24.0))
                    .on_hover_text(tr!("Добавить подключение…"))
                    .clicked()
                {
                    action = Some(ProfileAction::Add);
                }
            });
        });
        ui.add_space(4.0);
        let field = ui.add(
            TextEdit::singleline(&mut self.profile_filter)
                .id_salt("db_profile_search")
                .hint_text(tr!("Поиск…"))
                .margin(egui::Margin::symmetric(8, 4))
                .min_size(egui::vec2(0.0, 24.0))
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(f32::INFINITY),
        );
        let needle = self.profile_filter.trim().to_lowercase();
        let mut order: Vec<usize> = (0..names.len())
            .filter(|&i| names[i].0.to_lowercase().contains(&needle) || names[i].1.to_lowercase().contains(&needle))
            .collect();
        order.sort_by_cached_key(|&i| names[i].0.to_lowercase());
        if field.has_focus() && !order.is_empty() {
            let (up, down) = ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
            if up || down {
                let at = order.iter().position(|&i| i == self.selected);
                let next = match (at, down) {
                    (Some(at), true) => (at + 1).min(order.len() - 1),
                    (Some(at), false) => at.saturating_sub(1),
                    (None, _) => 0,
                };
                self.selected = order[next];
            }
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !order.is_empty() {
            let index = if order.contains(&self.selected) { self.selected } else { order[0] };
            self.profile_filter.clear();
            return Some(ProfileAction::Select(index));
        }
        if (field.has_focus() || field.lost_focus()) && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.profile_filter.clear();
        }
        ui.add_space(6.0);
        if self.error && !self.status.is_empty() {
            ui.add(egui::Label::new(RichText::new(&self.status).small().color(pal.warn)).wrap());
            ui.add_space(4.0);
        }
        if names.is_empty() {
            ui.label(RichText::new(tr!("Добавьте подключение к базе данных")).small().color(pal.subtext));
            ui.add_space(6.0);
            if ui.add(crate::widgets::secondary(tr!("Создать профиль"), pal)).clicked() {
                action = Some(ProfileAction::Add);
            }
        } else if order.is_empty() {
            ui.label(RichText::new(tr!("Ничего не найдено")).small().color(pal.subtext));
        } else {
            ScrollArea::vertical()
                .id_salt("db_profile_rows")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for index in order {
                        let (name, address) = &names[index];
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 38.0),
                            Sense::click(),
                        );
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                        let selected = index == self.selected;
                        let painter = ui.painter_at(rect);
                        if selected || response.hovered() {
                            painter.rect_filled(rect, 6.0, if selected { pal.surface } else { pal.crust });
                        }
                        crate::widgets::paint_glyph(
                            &painter,
                            egui::pos2(rect.left() + 16.0, rect.center().y),
                            Icon::Database,
                            if selected { pal.accent } else { pal.subtext },
                        );
                        let clip = egui::Rect::from_min_max(
                            egui::pos2(rect.left() + 32.0, rect.top()),
                            egui::pos2((rect.right() - 64.0).max(rect.left() + 32.0), rect.bottom()),
                        );
                        let text = ui.painter_at(clip);
                        text.text(egui::pos2(clip.left(), rect.top() + 11.0), Align2::LEFT_CENTER, name, FontId::proportional(13.0), pal.text);
                        text.text(egui::pos2(clip.left(), rect.top() + 27.0), Align2::LEFT_CENTER, address, FontId::proportional(11.5), pal.faint);
                        if selected || ui.rect_contains_pointer(rect) {
                            let at = egui::Rect::from_min_size(
                                egui::pos2(rect.right() - 30.0, rect.center().y - 12.0),
                                egui::vec2(26.0, 24.0),
                            );
                            let mut slot = ui.new_child(egui::UiBuilder::new().id_salt((index, "db_connect")).max_rect(at));
                            let hint = tf!("Подключить «{name}»", "Connect \"{name}\"");
                            if icon_hint(&mut slot, pal, Icon::Connect, &hint).clicked() {
                                action = Some(ProfileAction::Select(index));
                            }
                            let mut slot = ui.new_child(egui::UiBuilder::new().id_salt((index, "db_edit")).max_rect(at.translate(egui::vec2(-28.0, 0.0))));
                            if icon_hint(&mut slot, pal, Icon::Pencil, tr!("Изменить профиль")).clicked() {
                                action = Some(ProfileAction::Edit(index));
                            }
                        }
                        response.context_menu(|ui| {
                            if let Some(next) = crate::widgets::profile_menu(ui, pal, list_id, index, name) {
                                action = Some(next);
                            }
                        });
                        if response.clicked() && action.is_none() {
                            self.selected = index;
                        }
                        if response.double_clicked() {
                            action = Some(ProfileAction::Select(index));
                        }
                    }
                });
        }
        action
    }

    pub(super) fn enter_profile(&mut self, profile: &DbProfile) {
        self.profile = profile.name.clone();
        self.database = profile.database.clone();
        self.production = profile.production;
        self.read_only = profile.read_only;
        self.session_key = access::scope(profile);
        if !self.read_only
            && let Some((texts, index)) = self.drafts.remove(&self.session_key)
        {
            for sql in texts {
                self.new_query_tab();
                self.sql = sql;
            }
            self.switch_tab(index);
        }
    }

    pub(super) fn save_drafts(&mut self) {
        if self.read_only || self.session_key.is_empty() {
            return;
        }
        let mut texts = Vec::new();
        let mut active = 0;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let (sql, last) = if i == self.active_tab {
                (&mut self.sql, &self.last_sql)
            } else if let Some(sheet) = &mut tab.sheet {
                (&mut sheet.sql, &sheet.last_sql)
            } else {
                continue;
            };
            if sql.is_empty() || (tab.table.is_some() && sql == last) {
                continue;
            }
            if i == self.active_tab {
                active = texts.len();
            }
            texts.push(std::mem::take(sql));
        }
        if !texts.is_empty() {
            self.drafts.insert(self.session_key.clone(), (texts, active));
        }
    }

    fn stash(&mut self) -> Sheet {
        Sheet {
            sql: std::mem::take(&mut self.sql),
            last_sql: std::mem::take(&mut self.last_sql),
            result: self.result.take(),
            source: self.source.take(),
            keys: std::mem::take(&mut self.keys),
            edits: std::mem::take(&mut self.edits),
            widths: std::mem::take(&mut self.widths),
            picked: self.picked.take(),
            scroll_x: std::mem::take(&mut self.scroll_x),
            shown_at: self.shown_at,
        }
    }

    fn restore(&mut self, sheet: Sheet) {
        self.sql = sheet.sql;
        self.last_sql = sheet.last_sql;
        self.result = sheet.result;
        self.source = sheet.source;
        self.keys = sheet.keys;
        self.edits = sheet.edits;
        self.widths = sheet.widths;
        self.picked = sheet.picked;
        self.scroll_x = sheet.scroll_x;
        self.shown_at = sheet.shown_at;
    }

    pub(super) fn ensure_tab(&mut self) {
        if self.tabs.is_empty() {
            self.tabs.push(Tab {
                title: if self.read_only { tr!("Просмотр") } else { tr!("Запрос") }.to_owned(),
                table: None,
                sheet: None,
            });
            self.active_tab = 0;
        }
    }

    pub(super) fn switch_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.mode = Mode::Query;
        if index == self.active_tab {
            return;
        }
        self.hints = None;
        let current = self.stash();
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.sheet = Some(current);
        }
        self.active_tab = index;
        let next = self.tabs[index].sheet.take().unwrap_or_default();
        self.restore(next);
    }

    pub(super) fn new_query_tab(&mut self) {
        let number = self.tabs.iter().filter(|t| t.table.is_none()).count() + 1;
        self.tabs.push(Tab {
            title: tf!("Запрос {number}", "Query {number}"),
            table: None,
            sheet: Some(Sheet::default()),
        });
        let index = self.tabs.len() - 1;
        self.switch_tab(index);
    }

    pub(super) fn open_table_tab(&mut self, source: Source, sql: String) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.table.as_ref() == Some(&source))
        {
            self.switch_tab(index);
        } else {
            self.tabs.push(Tab {
                title: source.table.clone(),
                table: Some(source.clone()),
                sheet: Some(Sheet::default()),
            });
            let index = self.tabs.len() - 1;
            self.switch_tab(index);
        }
        if self.edits.count() > 0 || self.edits.editing.is_some() {
            return;
        }
        self.sql = sql.clone();
        self.last_sql = sql;
        self.send(Cmd::Page(source, Browse::default()));
    }

    pub(super) fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.editor_epoch = self.editor_epoch.wrapping_add(1);
        self.hints = None;
        for slot in &mut self.pending {
            match *slot {
                Some(i) if i == index => *slot = None,
                Some(i) if i > index => *slot = Some(i - 1),
                _ => {}
            }
        }
        if index == self.active_tab {
            let _ = self.stash();
            self.tabs.remove(index);
            if self.tabs.is_empty() {
                self.ensure_tab();
                self.restore(Sheet::default());
                return;
            }
            let next = index.min(self.tabs.len() - 1);
            self.active_tab = next;
            let sheet = self.tabs[next].sheet.take().unwrap_or_default();
            self.restore(sheet);
        } else {
            self.tabs.remove(index);
            if index < self.active_tab {
                self.active_tab -= 1;
            }
        }
    }

    pub(super) fn deliver(
        &mut self,
        target: usize,
        table: Table,
        source: Option<Source>,
        keys: Vec<String>,
        now: f64,
    ) {
        if target == self.active_tab {
            self.show_result(table, source, keys, now);
            return;
        }
        if target >= self.tabs.len() {
            return;
        }
        let active = self.stash();
        let sheet = self.tabs[target].sheet.take().unwrap_or_default();
        self.restore(sheet);
        self.show_result(table, source, keys, now);
        let done = self.stash();
        self.tabs[target].sheet = Some(done);
        self.restore(active);
    }

    pub(super) fn tab_strip(&mut self, ui: &mut Ui, pal: &Palette) {
        if !self.read_only {
            self.ensure_tab();
        }
        let mut pick = None;
        let mut close = None;
        let mut special = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let chip = |ui: &mut Ui, label: &str, active: bool, closable: bool| -> (bool, bool) {
                let galley = ui.painter().layout_no_wrap(
                    label.to_owned(),
                    FontId::proportional(13.0),
                    if active { pal.text } else { pal.subtext },
                );
                let extra = if closable { 22.0 } else { 0.0 };
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(galley.size().x + 20.0 + extra, 26.0),
                    Sense::click(),
                );
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                let hovered = ui.rect_contains_pointer(rect);
                if active || hovered {
                    ui.painter().rect_filled(
                        rect,
                        6.0,
                        if active { pal.surface } else { pal.crust },
                    );
                }
                ui.painter().galley(
                    egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
                    galley,
                    pal.text,
                );
                let mut closed = false;
                if closable && (hovered || active) {
                    let x = egui::Rect::from_center_size(
                        egui::pos2(rect.right() - 13.0, rect.center().y),
                        egui::vec2(16.0, 16.0),
                    );
                    let over = ui
                        .input(|i| i.pointer.hover_pos())
                        .is_some_and(|p| x.contains(p));
                    if over {
                        ui.painter().rect_filled(x, 4.0, pal.surface_hover);
                    }
                    crate::widgets::paint_glyph(
                        ui.painter(),
                        x.center(),
                        crate::widgets::Icon::Close,
                        if over { pal.text } else { pal.faint },
                    );
                    closed = over && response.clicked();
                }
                (response.clicked() && !closed, closed)
            };
            let query = self.mode == Mode::Query;
            for (index, tab) in self.tabs.iter().enumerate() {
                let (clicked, closed) = chip(
                    ui,
                    &tab.title,
                    query && index == self.active_tab,
                    self.tabs.len() > 1 || tab.table.is_some(),
                );
                if clicked {
                    pick = Some(index);
                }
                if closed {
                    close = Some(index);
                }
            }
            if self.search_open {
                let (clicked, closed) = chip(ui, tr!("Поиск"), self.mode == Mode::Search, true);
                if clicked {
                    special = Some(Mode::Search);
                }
                if closed {
                    self.search_open = false;
                    if self.mode == Mode::Search {
                        self.mode = Mode::Query;
                    }
                }
            }
            if let Some(source) = self.structure.data.as_ref().map(|d| d.source.table.clone()) {
                let label = tf!("Структура: {source}", "Structure: {source}");
                let (clicked, closed) = chip(ui, &label, self.mode == Mode::Structure, true);
                if clicked {
                    special = Some(Mode::Structure);
                }
                if closed {
                    self.structure = structure::State::default();
                    if self.mode == Mode::Structure {
                        self.mode = Mode::Query;
                    }
                }
            }
        });
        if let Some(index) = close {
            self.close_tab(index);
        } else if let Some(index) = pick {
            self.switch_tab(index);
        }
        if let Some(mode) = special {
            self.mode = mode;
        }
    }
}
