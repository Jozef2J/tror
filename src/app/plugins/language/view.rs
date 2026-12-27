use super::{Language, model};
use crate::{theme::Palette, widgets};
use eframe::egui::{self, RichText, ScrollArea, Ui};

pub(super) enum Pick {
    Page(&'static str),
    Grant,
    Local(&'static str),
    Refresh,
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
            if self.local {
                for (id, label) in [("settings", tr!("Языки")), ("index", tr!("Индекс проекта"))]
                {
                    if widgets::chip(ui, pal, self.tab == id, None, label).clicked() {
                        pick = Some(Pick::Local(id))
                    }
                }
            } else if widgets::icon_hint(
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
        if self.local && self.local_view(ui, pal, pick) {
            return;
        }
        if !self.local && self.tab == "settings" {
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
        if !self.local && (self.tab == "settings" || self.client.is_none()) {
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
                    if self.selected == i
                        && let Some(c) = &self.fix
                    {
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

impl Language {
    fn local_view(&mut self, ui: &mut Ui, pal: &Palette, pick: &mut Option<Pick>) -> bool {
        if self.tab == "settings" {
            ui.strong(tr!("Языковые пакеты на компьютере"));
            ui.horizontal_wrapped(|ui| {
                for (i, name) in super::local::NAMES.iter().enumerate() {
                    let mut on = !self.disabled[i];
                    if ui.checkbox(&mut on, *name).changed() {
                        self.disabled[i] = !on;
                        *pick = Some(Pick::Refresh)
                    }
                }
            });
            let mut jquery = !self.no_jquery;
            if ui.checkbox(&mut jquery, "jQuery · @types/jquery").changed() {
                self.no_jquery = !jquery;
                *pick = Some(Pick::Refresh)
            }
            if ui
                .add(widgets::secondary(tr!("Отключить плагин"), pal))
                .clicked()
            {
                *pick = Some(Pick::Disable)
            }
            return true;
        }
        let Some(t) = self.target.as_ref() else {
            ui.label(tr!(
                "Откройте файл поддерживаемого языка до 2 МиБ на компьютере или сервере."
            ));
            return true;
        };
        let Some((kind, _)) = super::local::language(&t.path) else {
            return true;
        };
        let active = self
            .grants
            .iter()
            .any(|g| g.target.matches(t) && super::model::path_ok(&t.path, &g.root));
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(pal.accent, super::local::NAMES[kind]);
            ui.label(if t.disk {
                tr!("На компьютере")
            } else {
                &t.host.name
            });
            if active {
                ui.monospace(&self.root);
            }
        });
        if self.disabled[kind] {
            ui.label(tr!("Включите пакет на вкладке «Языки»."));
            return true;
        }
        if !self.error.is_empty() {
            ui.colored_label(pal.warn, &self.error);
        }
        if self.tab == "index" || self.client.is_none() {
            if active {
                ui.label(if self.dirs.is_empty() {
                    tr!("Только открытый файл")
                } else {
                    &self.dirs
                });
                if ui
                    .add(widgets::secondary(
                        tr!("Отозвать доступ и очистить кеш"),
                        pal,
                    ))
                    .clicked()
                {
                    *pick = Some(Pick::Revoke)
                }
                if ui
                    .add(widgets::secondary(tr!("Обновить индекс"), pal))
                    .clicked()
                {
                    *pick = Some(Pick::Refresh)
                }
            } else {
                let label = ui.label(tr!("Корень проекта"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.root)
                        .id_salt("local_root")
                        .char_limit(1024)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label.id);
                let label = ui.label(tr!(
                    "Папки для индекса через запятую. Пусто — только открытый файл."
                ));
                ui.add(
                    egui::TextEdit::singleline(&mut self.dirs)
                        .id_salt("local_dirs")
                        .hint_text("src, local, vendor")
                        .char_limit(1024)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label.id);
                ui.label(tr!("Нужны Node.js 22+ и npm на компьютере. Первый запуск скачает анализаторы. Выбранные исходники временно копируются на компьютер. Разрешайте доступ только к доверенному коду."));
                let valid = model::path_ok(&t.path, &self.root)
                    && super::local::folders(&self.dirs).is_ok();
                if !valid {
                    ui.colored_label(
                        pal.warn,
                        tr!("Проверьте корень проекта и папки исходников."),
                    );
                }
                if ui
                    .add_enabled(
                        valid,
                        widgets::primary(tr!("Разрешить локальный анализ"), pal),
                    )
                    .clicked()
                {
                    *pick = Some(Pick::Grant)
                }
            }
            return true;
        }
        if !self.ready {
            ui.spinner();
            ui.label(tr!("Подготовка локальных анализаторов…"));
            return true;
        }
        false
    }
}
