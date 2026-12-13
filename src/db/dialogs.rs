use super::*;

impl DbPanel {
    pub fn dialogs(&mut self, ctx: &egui::Context, pal: &Palette) {
        self.reload();
        if self.read_only {
            return;
        }
        self.confirm_dialog(ctx, pal);
        self.risky_dialog(ctx, pal);
        self.import_dialog(ctx, pal);
        self.structure_dialogs(ctx, pal);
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
            if unguarded(sql) {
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
                        egui::Label::new(RichText::new(statement).monospace().size(12.0)).wrap(),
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
            let source = self.source.clone();
            self.send(Cmd::Batch(statements, refresh, source));
        } else if cancel || modal.should_close() {
            self.edits.confirm = None;
        }
    }
}
