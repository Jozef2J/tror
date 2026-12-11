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
        ctx: &egui::Context,
    ) {
        let mut connect = None;
        let mut add = false;
        let mut edit = None;
        let list_id = egui::Id::unique("tror_db_profile");
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(24, 20))
            .show(ui, |ui| {
                ui.set_max_width(420.0);
                if self.busy && self.conn.is_some() {
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
                        let turn = (self.now * 3.0) as f32;
                        for i in 0..6 {
                            let a = turn + i as f32 * std::f32::consts::PI / 3.0;
                            let d = egui::vec2(a.cos(), a.sin());
                            ui.painter().line_segment(
                                [rect.center() + d * 1.5, rect.center() + d * 6.0],
                                Stroke::new(2.0, pal.accent),
                            );
                        }
                        ui.label(
                            RichText::new(tf!(
                                "Подключение к «{}»…",
                                "Connecting to \"{}\"…",
                                self.profile
                            ))
                            .color(pal.subtext),
                        );
                    });
                    ui.ctx().request_repaint();
                    return;
                }
                ui.label(
                    RichText::new(if names.is_empty() {
                        tr!("Добавьте подключение к базе данных")
                    } else {
                        tr!("Выберите подключение")
                    })
                    .color(pal.subtext),
                );
                ui.add_space(8.0);
                let mut order: Vec<usize> = (0..names.len()).collect();
                order.sort_by_cached_key(|&i| names[i].0.to_lowercase());
                for index in order {
                    let (name, kind) = &names[index];
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width().min(420.0), 32.0),
                        Sense::click(),
                    );
                    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            tf!("Подключить «{name}»", "Connect \"{name}\""),
                        )
                    });
                    if response.hovered() {
                        ui.painter().rect_filled(rect, 6.0, pal.surface);
                    }
                    crate::widgets::paint_glyph(
                        ui.painter(),
                        egui::pos2(rect.left() + 14.0, rect.center().y),
                        crate::widgets::Icon::Table,
                        pal.accent,
                    );
                    ui.painter().text(
                        egui::pos2(rect.left() + 30.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        name,
                        FontId::proportional(13.5),
                        pal.text,
                    );
                    ui.painter().text(
                        egui::pos2(rect.right() - 10.0, rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        kind,
                        FontId::proportional(12.0),
                        pal.faint,
                    );
                    if response.clicked() {
                        connect = Some(index);
                    }
                    response.context_menu(|ui| {
                        if let Some(crate::widgets::ProfileAction::Edit(i)) = crate::widgets::profile_menu(ui, pal, list_id, index, name) {
                            edit = Some(i);
                        }
                    });
                }
                ui.add_space(6.0);
                let link = ui
                    .add(
                        egui::Button::new(
                            RichText::new(tr!("+ Новое подключение")).color(pal.accent),
                        )
                        .frame(false),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if link.clicked() {
                    add = true;
                }
            });
        if let Some(index) = connect {
            self.selected = index;
            self.connect(ctx);
        }
        if let Some(index) = edit {
            self.selected = index;
            self.open_editor(false);
        }
        if add {
            self.open_editor(true);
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
                title: tr!("Запрос").to_owned(),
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
                table: Some(source),
                sheet: Some(Sheet::default()),
            });
            let index = self.tabs.len() - 1;
            self.switch_tab(index);
        }
        self.sql = sql.clone();
        self.run(sql);
    }

    pub(super) fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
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
        if self.pending_tab == Some(index) {
            self.pending_tab = None;
        } else if let Some(p) = self.pending_tab
            && p > index
        {
            self.pending_tab = Some(p - 1);
        }
    }

    pub(super) fn deliver(
        &mut self,
        table: Table,
        source: Option<Source>,
        keys: Vec<String>,
        now: f64,
    ) {
        let target = self.pending_tab.take().unwrap_or(self.active_tab);
        if target == self.active_tab || target >= self.tabs.len() {
            self.show_result(table, source, keys, now);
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
        self.ensure_tab();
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
