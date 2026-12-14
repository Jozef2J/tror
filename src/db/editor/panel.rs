use super::{Hints, current, format_sql};
use crate::db::{Cmd, DbPanel, History};
use crate::theme::Palette;
use crate::widgets::{self, Lit};
use eframe::egui::{
    self, FontId, Key, Modifiers, RichText, Stroke, TextEdit, Ui,
    text::{CCursor, CCursorRange},
};

impl Hints {
    fn column_request(&self) -> Option<Cmd> {
        self.table.clone().map(Cmd::Columns)
    }

    fn show(&self, ui: &mut Ui, pal: &Palette) -> Option<&str> {
        let mut chosen = None;
        egui::ScrollArea::horizontal()
            .id_salt("sql_hints")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Ctrl+Space").small().color(pal.faint));
                    if self.items.is_empty() {
                        ui.label(if self.table.is_some() {
                            tr!("Загрузка…")
                        } else {
                            tr!("Ничего не найдено")
                        });
                    }
                    for item in self.items.iter().take(16) {
                        if ui.add(widgets::secondary(item, pal)).clicked() {
                            chosen = Some(item.as_str());
                        }
                    }
                });
            });
        chosen
    }
}

impl DbPanel {
    fn history_menu(&mut self, ui: &mut Ui, pal: &Palette, font: &FontId) {
        let history = self.history.get_or_insert_with(|| {
            History::load(eframe::storage_dir("Tror").map(|d| d.join("db_history.json")))
        });
        let recent: Vec<String> = history
            .recent(&self.session_key)
            .take(40)
            .map(str::to_owned)
            .collect();
        let clock = crate::widgets::icon_button(ui, pal, crate::widgets::Icon::History);
        egui::Popup::menu(&clock)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
            .show(|ui| {
                ui.set_min_width(240.0);
                ui.set_max_width(520.0);
                if recent.is_empty() {
                    ui.label(RichText::new(tr!("История пока пуста")).color(pal.faint));
                }
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        for sql in &recent {
                            let line: String = sql.split_whitespace().collect::<Vec<_>>().join(" ");
                            let short: String = line.chars().take(90).collect();
                            let label = if short.len() < line.len() {
                                format!("{short}…")
                            } else {
                                short
                            };
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(label).font(font.clone()))
                                        .truncate(),
                                )
                                .on_hover_text(sql)
                                .clicked()
                            {
                                self.hints = None;
                                self.sql.clone_from(sql);
                            }
                        }
                    });
            });
    }

    fn open_hints(&mut self, at: usize) {
        let tables = self
            .schemas
            .iter()
            .find(|s| s.name == self.current)
            .and_then(|s| s.tables.as_deref())
            .unwrap_or_default();
        self.hints = Hints::new(self.kind, &self.sql, at, &self.current, tables);
        if let Some(request) = self.hints.as_ref().and_then(Hints::column_request) {
            self.send(request);
        }
    }

    fn hint_row(&mut self, ui: &mut Ui, pal: &Palette) -> Option<usize> {
        let hints = self.hints.as_ref()?;
        let item = hints.show(ui, pal)?;
        let caret = hints.insert(&mut self.sql, item, self.kind);
        self.hints = None;
        Some(caret)
    }

    pub(in crate::db) fn sql_editor(&mut self, ui: &mut Ui, pal: &Palette, font: &FontId) {
        let id = egui::Id::unique("tror_db_sql").with((
            &self.session_key,
            self.active_tab,
            self.editor_epoch,
        ));
        let focus = ui.memory(|m| m.has_focus(id));
        let mut run = focus && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        let mut suggest = focus && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Space));
        let mut one = false;
        let mut format = false;
        let mut query = None;
        let placeholder = RichText::new(tr!(
            "SQL-запрос — Ctrl+Enter для выполнения (выделенный фрагмент выполняется отдельно)"
        ))
        .color(pal.faint);
        egui::Frame::new()
            .fill(pal.crust)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(8.0)
            .inner_margin(egui::Margin {
                left: 8,
                right: 8,
                top: 6,
                bottom: 6,
            })
            .show(ui, |ui| {
                let mut output = egui::ScrollArea::vertical()
                    .id_salt(id)
                    .max_height((ui.available_height() * 0.46).clamp(64.0, 320.0))
                    .show(ui, |ui| {
                        TextEdit::multiline(&mut self.sql)
                            .id(id)
                            .font(font.clone())
                            .frame(egui::Frame::NONE)
                            .hint_text(placeholder)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .show(ui)
                    })
                    .inner;
                let cursor = output
                    .cursor_range
                    .or_else(|| output.state.cursor.char_range())
                    .unwrap_or_default();
                let offset = |index: usize| {
                    self.sql
                        .char_indices()
                        .nth(index)
                        .map_or(self.sql.len(), |(n, _)| n)
                };
                let at = offset(cursor.primary.index.0);
                let range = cursor.as_sorted_char_range();
                let from = offset(range.start.0);
                let to = offset(range.end.0);
                let selected = if from < to {
                    from..to
                } else {
                    0..self.sql.len()
                };
                if output.response.changed()
                    || output.response.clicked()
                    || ui.input(|i| i.key_pressed(Key::Escape))
                {
                    self.hints = None;
                }
                let mut caret = self.hint_row(ui, pal);
                ui.add_space(4.0);
                if let Some((stop, start)) = &self.running
                    && !stop.done()
                {
                    let elapsed = start.elapsed().as_secs_f32();
                    ui.horizontal_wrapped(|ui| {
                        let status = if stop.failed() {
                            tr!("Не удалось отправить остановку")
                        } else if stop.requested() {
                            tr!("Остановка запрошена…")
                        } else {
                            tr!("Выполняется…")
                        };
                        ui.label(tf!(
                            "{status} · {elapsed:.1} с",
                            "{status} · {elapsed:.1} s"
                        ));
                        if ui
                            .add_enabled(
                                !stop.requested(),
                                widgets::secondary(tr!("Остановить"), pal)
                                    .min_size(widgets::ACTION),
                            )
                            .clicked()
                        {
                            stop.request();
                        }
                    });
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    format = ui
                        .add(widgets::secondary(tr!("Формат"), pal).min_size(widgets::ACTION))
                        .clicked();
                    suggest |= ui
                        .add_enabled(
                            !self.busy,
                            widgets::secondary(tr!("Подсказки"), pal).min_size(widgets::ACTION),
                        )
                        .on_hover_text("Ctrl+Space")
                        .clicked();
                    self.history_menu(ui, pal, font);
                    one = ui
                        .add_enabled(
                            !self.busy,
                            widgets::secondary(tr!("Текущий запрос"), pal)
                                .min_size(widgets::ACTION),
                        )
                        .on_hover_text(tr!("Выполнить только запрос под курсором"))
                        .clicked();
                    run |= ui
                        .add_enabled(
                            !self.busy,
                            widgets::primary(tr!("Выполнить"), pal).min_size(widgets::ACTION),
                        )
                        .lit(ui)
                        .on_hover_text(tr!(
                            "Ctrl+Enter — выполнить выделение или весь текст вкладки"
                        ))
                        .clicked();
                });
                if format && let Some(text) = self.sql.get(selected.clone()) {
                    let formatted = format_sql(self.kind, text);
                    let before = self.sql[..selected.start].chars().count();
                    let after = before + formatted.chars().count();
                    self.sql.replace_range(selected, &formatted);
                    self.hints = None;
                    if from < to {
                        output.state.cursor.set_char_range(Some(CCursorRange::two(
                            CCursor::new(before),
                            CCursor::new(after),
                        )));
                        output.state.store(ui.ctx(), id);
                        output.response.request_focus();
                        return;
                    }
                    caret = Some(after);
                } else if suggest && !self.busy {
                    self.open_hints(at);
                    output.response.request_focus();
                } else if !self.busy {
                    if one {
                        query = current(self.kind, &self.sql, at).map(str::to_owned);
                        if query.is_none() {
                            self.status =
                                tr!("Выделите запрос целиком и нажмите Ctrl+Enter.").into();
                            self.error = true;
                        }
                    } else if run {
                        query = self.sql.get(selected).map(str::to_owned);
                    }
                }
                if let Some(pos) = caret {
                    output
                        .state
                        .cursor
                        .set_char_range(Some(CCursorRange::one(CCursor::new(pos))));
                    output.state.store(ui.ctx(), id);
                    output.response.request_focus();
                }
            });
        if let Some(sql) = query {
            self.run(sql);
        }
    }
}
