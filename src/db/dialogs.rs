use super::*;

impl DbPanel {
    pub fn dialogs(&mut self, ctx: &egui::Context, pal: &Palette) {
        self.reload();
        if self.import_stop.is_some() {
            self.import_dialog(ctx, pal);
            return;
        }
        if self.edits.field.is_some() {
            self.field_dialog(ctx, pal);
            return;
        }
        if let Some(diff) = &mut self.comparison {
            if diff.show(ctx, pal) {
                self.comparison = None;
            }
            return;
        }
        if self.read_only {
            return;
        }
        if self.parameters.is_some() {
            self.parameter_dialog(ctx, pal);
            return;
        }
        self.confirm_dialog(ctx, pal);
        self.risky_dialog(ctx, pal);
        self.import_dialog(ctx, pal);
        self.structure_dialogs(ctx, pal);
    }

    fn parameter_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(sql) = &self.parameters else {
            return;
        };
        let mut run = false;
        let mut cancel = false;
        let confirm = self.production || (self.guard && editor::risky(self.kind, sql));
        let label = self.production_label();
        let modal = dialog("tror_db_parameters", pal).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 60.0).clamp(220.0, 500.0));
            crate::widgets::title(ui, pal, tr!("Параметры запроса"));
            if let Some(label) = label {
                ui.colored_label(pal.warn, label);
            }
            ui.add_space(6.0);
            ScrollArea::vertical().id_salt("sql").max_height(115.0).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(sql).monospace()).wrap());
            });
            ui.add_space(8.0);
            ScrollArea::vertical().id_salt("values").max_height(210.0).show(ui, |ui| {
                for (i, (name, value)) in self.values.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let label = format!(":{name}");
                        let width = (ui.available_width() * 0.32).min(150.0);
                        let caption = ui.add_sized([width, 27.0], egui::Label::new(RichText::new(&label).monospace()).truncate()).on_hover_text(label);
                        let mut null = value.is_none();
                        let mut blank = String::new();
                        let field = TextEdit::singleline(value.as_mut().unwrap_or(&mut blank))
                            .id_salt(("parameter", self.editor_epoch, self.parameter_epoch, i))
                            .desired_width((ui.available_width() - 77.0).max(50.0));
                        ui.add_enabled(!null, field).labelled_by(caption.id);
                        if ui.checkbox(&mut null, "NULL").changed() {
                            *value = (!null).then(String::new);
                        }
                    });
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new(tr!("Значения параметров не сохраняются в истории.")).small().color(pal.subtext));
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                run = dialog_button(ui, pal, if confirm { tr!("Далее") } else { tr!("Выполнить") }, true);
                cancel = dialog_button(ui, pal, tr!("Отмена"), false);
            });
        });
        if run && let Some(sql) = self.parameters.take() {
            self.confirm_sql(sql);
        } else if cancel || modal.should_close() {
            self.parameters = None;
            self.values.clear();
        }
    }

    fn risky_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(sql) = &self.risky else {
            return;
        };
        let mut run = false;
        let mut cancel = false;
        let modal = dialog("tror_db_risky", pal).show(ctx, |ui| {
            ui.set_width(520.0);
            if let Some(label) = self.production_label() {
                ui.colored_label(pal.warn, label);
                ui.label(tr!("Выполнить запрос в рабочей базе?"));
            } else {
                crate::widgets::title(ui, pal, tr!("Запрос без WHERE"));
            }
            if editor::risky(self.kind, sql) {
                ui.colored_label(pal.warn, tr!("Запрос изменит или удалит все строки таблицы. Выполнить?"));
            }
            ui.add_space(6.0);
            ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(sql).monospace().size(12.0)).wrap());
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if dialog_button(ui, pal, tr!("Выполнить"), true) {
                    run = true;
                }
                if dialog_button(ui, pal, tr!("Отмена"), false) {
                    cancel = true;
                }
            });
        });
        if run && let Some(sql) = self.risky.take() {
            self.run_now(sql);
        } else if cancel || modal.should_close() {
            self.values.clear();
            self.risky = None;
        }
    }

    pub(super) fn confirm_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(statements) = &self.edits.confirm else {
            return;
        };
        let mut run = false;
        let mut cancel = false;
        let modal = dialog("tror_db_apply", pal).show(ctx, |ui| {
            ui.set_width(560.0);
            if let Some(label) = self.production_label() {
                ui.colored_label(pal.warn, label);
            }
            crate::widgets::title(ui, pal, tr!("Применить изменения"));
            ui.label(
                RichText::new(tr!("Будут выполнены запросы, в одной транзакции:"))
                    .color(pal.subtext)
                    .small(),
            );
            ui.add_space(6.0);
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for statement in statements {
                    ui.add(
                        egui::Label::new(RichText::new(clip(statement.clone())).monospace().size(12.0)).wrap(),
                    );
                    ui.add_space(3.0);
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if dialog_button(ui, pal, tr!("Выполнить"), true) {
                    run = true;
                }
                if dialog_button(ui, pal, tr!("Отмена"), false) {
                    cancel = true;
                }
            });
        });
        if run && let Some(statements) = self.edits.confirm.take() {
            let refresh = self.last_sql.clone();
            let Some(source) = self.source.clone() else { return };
            let page = self.result.as_ref().and_then(|t| t.page.as_ref()).map(|p| p.spec.clone());
            self.send(Cmd::Batch(statements, refresh, source, page, self.keys.clone()));
        } else if cancel || modal.should_close() {
            self.edits.confirm = None;
        }
    }
}
