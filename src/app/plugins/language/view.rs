use super::{Language, model};
use crate::{theme::Palette, widgets};
use eframe::egui::{self, RichText, ScrollArea, Ui};

pub(super) enum Pick {
    Page(&'static str),
    Grant,
    Revoke,
    Disable,
    Issue(usize),
    Insert(usize),
    Fix,
    Open,
    Back,
}

impl Language {
    pub(super) fn show(&mut self, ui: &mut Ui, pal: &Palette) -> Option<Pick> {
        let mut pick = None;
        ui.add_space(4.);
        let narrow = ui.available_width() < 380.;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            for (id, title, short) in [
                ("diagnostics", tr!("Диагностика"), tr!("Ошибки")),
                ("complete", tr!("Подсказки"), tr!("Подсказки")),
                ("define", tr!("Определение"), tr!("Перейти")),
            ] {
                if widgets::chip(
                    ui,
                    pal,
                    self.tab == id,
                    None,
                    if narrow { short } else { title },
                )
                .on_hover_text(title)
                .clicked()
                {
                    pick = Some(Pick::Page(id))
                }
            }
            if widgets::icon_hint(
                ui,
                pal,
                widgets::Icon::More,
                tr!("Настройки языкового сервера"),
            )
            .clicked()
            {
                pick = Some(Pick::Page("settings"))
            }
        });
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("language", &self.tab))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.content(ui, pal, &mut pick);
            });
        pick
    }
    fn content(&mut self, ui: &mut Ui, pal: &Palette, pick: &mut Option<Pick>) {
        ui.set_max_width(ui.available_width());
        if self.tab == "settings" {
            ui.horizontal_wrapped(|ui| {
                ui.strong("PHP · LSP");
                if ui
                    .add(widgets::secondary(tr!("Отключить плагин"), pal))
                    .clicked()
                {
                    *pick = Some(Pick::Disable)
                }
            });
        }
        let Some(t) = self.target.as_ref() else {
            ui.label(tr!(
                "Откройте PHP-файл до 2 МиБ на подключённом хосте SFTP."
            ));
            return;
        };
        if self.tab == "settings" || self.client.is_none() {
            ui.label(RichText::new(format!("{} · SSH", t.host.name)).color(pal.accent));
            if t.host.host != t.host.name {
                ui.label(&t.host.host);
            }
            ui.monospace("intelephense --stdio");
            if !self.error.is_empty() {
                ui.colored_label(pal.warn, &self.error);
            }
            if self.client.is_some()
                || self
                    .grants
                    .iter()
                    .any(|g| g.target.matches(t) && g.root == self.root)
            {
                ui.label(if self.ready {
                    tr!("Подключено")
                } else if self.error.is_empty() {
                    tr!("Подключение…")
                } else {
                    tr!("Нет соединения")
                });
                ui.monospace(&self.root);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(widgets::secondary(tr!("Отозвать доступ"), pal))
                        .clicked()
                    {
                        *pick = Some(Pick::Revoke)
                    }
                    if self.client.is_none()
                        && ui.add(widgets::primary(tr!("Повторить"), pal)).clicked()
                    {
                        *pick = Some(Pick::Grant)
                    }
                });
            } else {
                let label = ui.label(tr!("Корень проекта"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.root)
                        .desired_width(ui.available_width())
                        .char_limit(1024),
                )
                .labelled_by(label.id);
                let valid = model::path_ok(&t.path, &self.root);
                if !valid {
                    ui.colored_label(
                        pal.warn,
                        tr!("Укажите абсолютный путь к папке с текущим файлом."),
                    );
                }
                ui.label(tr!("Разрешить запуск через SSH до отключения от хоста? Intelephense получит текст открываемых PHP-файлов этого проекта, включая несохранённые правки."));
                if ui
                    .add_enabled(valid, widgets::primary(tr!("Разрешить запуск"), pal))
                    .clicked()
                {
                    *pick = Some(Pick::Grant)
                }
            }
            return;
        }
        if !self.ready {
            ui.spinner();
            ui.label(tr!("Подключение…"));
            return;
        }
        if self.waiting {
            ui.spinner();
        }
        match self.tab.as_str() {
            "complete" => {
                if self.changes.is_empty() && !self.waiting {
                    ui.label(tr!("Нет подсказок в этой позиции."));
                }
                for (i, c) in self.changes.iter().enumerate() {
                    let label = if c.detail.is_empty() {
                        c.label.clone()
                    } else {
                        format!("{}   {}", c.label, c.detail)
                    };
                    if ui
                        .add_sized(
                            [ui.available_width(), 26.],
                            egui::Button::selectable(i == 0, RichText::new(&label).monospace())
                                .truncate(),
                        )
                        .on_hover_text(label)
                        .clicked()
                    {
                        *pick = Some(Pick::Insert(i))
                    }
                }
            }
            "define" => {
                if let Some((file, line)) = &self.definition {
                    ui.strong(crate::remote::file_name(file));
                    ui.monospace(file);
                    ui.label(tf!("Строка {line}", "Line {line}"));
                    if !self.signature.is_empty() {
                        egui::Frame::new()
                            .fill(pal.crust)
                            .inner_margin(7.)
                            .corner_radius(5.)
                            .show(ui, |ui| {
                                ui.monospace(&self.signature);
                            });
                    }
                    if ui.add(widgets::primary(tr!("Открыть файл"), pal)).clicked() {
                        *pick = Some(Pick::Open)
                    }
                } else if !self.waiting {
                    ui.label(tr!("В проекте нет определения для этой позиции."));
                }
                if let Some((path, line)) = &self.back {
                    ui.separator();
                    ui.label(format!("{} · {line}", crate::remote::file_name(path)));
                    if ui
                        .add(widgets::secondary(tr!("Назад к вызову"), pal))
                        .clicked()
                    {
                        *pick = Some(Pick::Back)
                    }
                }
            }
            _ => {
                if self.issues.is_empty() {
                    ui.label(tr!("Нет сообщений от сервера языка."));
                }
                for (i, issue) in self.issues.iter().enumerate() {
                    let color = if issue.severity == 1 {
                        widgets::DANGER
                    } else {
                        pal.warn
                    };
                    let label = format!(
                        "{}   ·   {}",
                        crate::remote::file_name(&t.path),
                        issue.line + 1
                    );
                    if ui
                        .add_sized(
                            [ui.available_width(), 26.],
                            egui::Button::new(RichText::new(label).color(pal.text))
                                .fill(if i == self.selected {
                                    pal.accent.gamma_multiply(0.18)
                                } else {
                                    pal.surface
                                })
                                .truncate(),
                        )
                        .on_hover_text(&issue.message)
                        .clicked()
                    {
                        *pick = Some(Pick::Issue(i))
                    }
                    ui.colored_label(color, &issue.message);
                    if self.selected == i {
                        if let Some(c) = &self.fix {
                            for (prefix, word, tint) in [
                                ("−", &self.previous, color),
                                ("+", &c.insert, widgets::ok_color(ui)),
                            ] {
                                egui::Frame::new()
                                    .fill(tint.gamma_multiply(0.12))
                                    .inner_margin(6.)
                                    .corner_radius(4.)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.label(
                                            RichText::new(format!("{prefix}  {word}"))
                                                .monospace()
                                                .color(tint),
                                        );
                                    });
                            }
                            ui.add_space(5.);
                            if ui.add(widgets::primary(tr!("Исправить"), pal)).clicked() {
                                *pick = Some(Pick::Fix)
                            }
                        }
                    }
                }
            }
        }
    }
}
