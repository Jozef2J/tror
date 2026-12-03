use super::*;

impl DbPanel {
    pub fn dialogs(&mut self, ctx: &egui::Context, pal: &Palette) {
        self.reload();
        self.confirm_dialog(ctx, pal);
        self.risky_dialog(ctx, pal);
        self.import_dialog(ctx, pal);
        self.structure_dialogs(ctx, pal);
    }

    pub(super) fn import_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some((name, statements)) = &self.import else {
            return;
        };
        let mut run = false;
        let mut cancel = false;
        let modal = dialog("tror_db_import", pal).show(ctx, |ui| {
            ui.set_width(560.0);
            crate::widgets::title(ui, pal, tf!("Импорт: {name}", "Import: {name}"));
            ui.label(
                RichText::new(tf!(
                    "Запросов: {}. Они выполнятся в одной транзакции: при ошибке ничего не изменится.",
                    "Statements: {}. They run in one transaction: on an error nothing changes.",
                    statements.len()
                ))
                .color(pal.subtext)
                .small(),
            );
            ui.add_space(6.0);
            ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for statement in statements.iter().take(20) {
                    let short: String = statement.chars().take(300).collect();
                    ui.add(egui::Label::new(RichText::new(short).monospace().size(12.0)).wrap());
                    ui.add_space(3.0);
                }
                if statements.len() > 20 {
                    ui.label(
                        RichText::new(tf!("…и ещё {}", "…and {} more", statements.len() - 20)).color(pal.faint),
                    );
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if !statements.is_empty() && dialog_button(ui, pal, tr!("Выполнить"), true) {
                    run = true;
                }
                if dialog_button(ui, pal, tr!("Отмена"), false) {
                    cancel = true;
                }
            });
        });
        if run && let Some((_, statements)) = self.import.take() {
            self.status = tr!("Идёт импорт…").into();
            self.error = false;
            self.send(Cmd::Import(statements));
        } else if cancel || modal.should_close() {
            self.import = None;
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
            crate::widgets::title(ui, pal, tr!("Запрос без WHERE"));
            ui.label(
                RichText::new(tr!("Запрос изменит или удалит все строки таблицы. Выполнить?"))
                    .color(pal.warn),
            );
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
