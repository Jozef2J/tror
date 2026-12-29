use super::*;

impl TrorApp {
    pub(super) fn pane_open(&self, pane: Pane) -> bool {
        dock::has(&self.dock, pane) || self.settings.is_detached(pane)
    }

    pub(super) fn panel_tools(&self, ui: &mut Ui, pal: &Palette, actions: &mut Vec<Action>, labels: bool) {
        use crate::widgets::{self, Icon};
        for (pane, icon) in [
            (Pane::Hosts, Icon::Server),
            (Pane::FileHistory, Icon::History),
            (Pane::Db, Icon::Database),
            (Pane::Console, Icon::Terminal),
        ] {
            let title = pane.title();
            let response = if labels {
                widgets::chip(ui, pal, self.pane_open(pane), Some(icon), &title)
            } else {
                widgets::icon_hint(ui, pal, icon, &title)
            };
            if response.clicked() {
                actions.push(Action::Toggle(pane));
            }
        }
        if self.drafts.available()
            && widgets::icon_hint(ui, pal, Icon::Pencil, tr!("Восстановление")).clicked()
        {
            actions.push(Action::Toggle(Pane::Drafts));
        }
    }

    pub(super) fn menu(&mut self, ui: &mut Ui, pal: &Palette, actions: &mut Vec<Action>) {
        let has_doc = !self.docs.is_empty();
        let item = |ui: &mut Ui, label: &str, shortcut: &str, enabled: bool| {
            ui.add_enabled(enabled, Button::new(label).shortcut_text(shortcut))
                .clicked()
        };
        let keys = self.settings.shortcuts();
        let key = |id: &str| keys.label(id);
        let cmd = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
        let fixed = |k: &str| format!("{cmd}{k}");
        MenuBar::new().ui(ui, |ui| {
            if let Some(logo) = &self.logo {
                ui.add(egui::Image::new(logo).fit_to_exact_size(egui::vec2(18.0, 18.0)));
                ui.add_space(2.0);
            }
            ui.menu_button(tr!("Файл"), |ui| {
                ui.set_min_width(240.0);
                if item(ui, tr!("Новый"), &key("new"), true) {
                    actions.push(Action::New);
                }
                if item(ui, tr!("Открыть…"), &key("open"), true) {
                    actions.push(Action::Open);
                }
                if item(ui, tr!("Быстрое открытие…"), &key("quick_open"), true) {
                    actions.push(Action::Jump(""));
                }
                if item(ui, tr!("Открыть папку…"), &key("open_folder"), true) {
                    actions.push(Action::OpenFolder);
                }
                if item(ui, tr!("Открыть вторую папку…"), "", true) {
                    actions.push(Action::OpenSecondFolder);
                }
                ui.menu_button(tr!("Недавние"), |ui| {
                    let recent = self.settings.recent_files();
                    if recent.is_empty() {
                        ui.weak(tr!("пусто"));
                    }
                    for path in &recent {
                        if ui.button(path.display().to_string()).clicked() {
                            actions.push(Action::OpenPath(path.clone()));
                        }
                    }
                });
                let folders = self.settings.recent_projects();
                if !folders.is_empty() {
                    ui.menu_button(tr!("Недавние папки"), |ui| {
                        for path in folders {
                            if ui.button(path.display().to_string()).clicked() && path.is_dir() {
                                self.project.set_root(path);
                                actions.push(Action::Show(Pane::Project));
                            }
                        }
                    });
                }
                ui.separator();
                let current = self.docs.get(self.active);
                let savable =
                    current.is_some_and(|d| d.dirty() || d.is_new());
                if item(ui, tr!("Сохранить"), &key("save"), savable) {
                    actions.push(Action::Save);
                }
                if item(ui, tr!("Сохранить как…"), &key("save_as"), has_doc) {
                    actions.push(Action::SaveAs);
                }
                if item(
                    ui,
                    tr!("Сохранить все"),
                    "",
                    self.docs.iter().any(|d| d.dirty()),
                ) {
                    actions.push(Action::SaveAll);
                }
                if item(ui, tr!("Печать…"), &key("print"), has_doc) {
                    actions.push(Action::Print);
                }
                ui.separator();
                if item(ui, tr!("Закрыть вкладку"), &key("close_tab"), has_doc) {
                    actions.push(Action::CloseTab(self.active));
                }
                if item(ui, tr!("Закрыть все"), "", has_doc) {
                    actions.push(Action::CloseAll);
                }
                if item(
                    ui,
                    tr!("Открыть закрытую вкладку"),
                    &key("reopen"),
                    !self.closed.is_empty(),
                ) {
                    actions.push(Action::Reopen);
                }
                ui.separator();
                if item(ui, tr!("Настройки…"), &key("settings"), true) {
                    actions.push(Action::Show(Pane::Settings));
                }
                if item(ui, tr!("Выход"), "", true) {
                    actions.push(Action::Quit);
                }
            });
            ui.menu_button(tr!("Правка"), |ui| {
                ui.set_min_width(280.0);
                let doc = self.docs.get(self.active);
                let selected = doc.is_some_and(|d| d.has_selection());
                let filled = doc.is_some_and(|d| d.len() > 0);
                let line = doc.map_or(0, |d| d.cursor_line());
                let last = doc.map_or(0, |d| d.line_count().saturating_sub(1));
                let marked = doc.is_some_and(|d| d.has_marks());
                let mut edit =
                    |ui: &mut Ui, label: &str, shortcut: &str, enabled: bool, id: &'static str| {
                        if item(ui, label, shortcut, enabled && has_doc) {
                            actions.push(Action::Edit(id));
                        }
                    };
                edit(
                    ui,
                    tr!("Отменить"),
                    &fixed("Z"),
                    doc.is_some_and(|d| d.can_undo()),
                    "undo",
                );
                edit(
                    ui,
                    tr!("Повторить"),
                    &fixed("Y"),
                    doc.is_some_and(|d| d.can_redo()),
                    "redo",
                );
                ui.separator();
                edit(ui, tr!("Вырезать"), &fixed("X"), selected, "cut");
                edit(ui, tr!("Копировать"), &fixed("C"), selected, "copy");
                edit(ui, tr!("Вставить"), &fixed("V"), true, "paste");
                edit(ui, tr!("Удалить"), "Delete", filled, "delete");
                edit(ui, tr!("Выделить всё"), &fixed("A"), filled, "select_all");
                ui.separator();
                edit(
                    ui,
                    tr!("Дублировать строку"),
                    &key("duplicate_line"),
                    filled,
                    "duplicate_line",
                );
                edit(
                    ui,
                    tr!("Удалить строку"),
                    &key("delete_line"),
                    filled,
                    "delete_line",
                );
                edit(
                    ui,
                    tr!("Переместить строку вверх"),
                    &key("line_up"),
                    line > 0,
                    "line_up",
                );
                edit(
                    ui,
                    tr!("Переместить строку вниз"),
                    &key("line_down"),
                    line < last,
                    "line_down",
                );
                ui.separator();
                edit(
                    ui,
                    tr!("Закомментировать / раскомментировать"),
                    &fixed("/"),
                    filled,
                    "comment",
                );
                edit(ui, tr!("Увеличить отступ"), "Tab", true, "indent");
                edit(ui, tr!("Уменьшить отступ"), "Shift+Tab", filled, "outdent");
                edit(
                    ui,
                    tr!("Удалить пробелы в конце строк"),
                    &key("trim"),
                    filled,
                    "trim",
                );
                ui.menu_button(tr!("Регистр"), |ui| {
                    ui.set_min_width(220.0);
                    edit(ui, tr!("ПРОПИСНЫЕ"), &key("upper"), filled, "upper");
                    edit(ui, tr!("строчные"), &key("lower"), filled, "lower");
                });
                ui.menu_button(tr!("Закладки"), |ui| {
                    ui.set_min_width(240.0);
                    edit(
                        ui,
                        tr!("Поставить или снять"),
                        &key("bookmark"),
                        true,
                        "bookmark",
                    );
                    edit(
                        ui,
                        tr!("Следующая"),
                        &key("bookmark_next"),
                        marked,
                        "bookmark_next",
                    );
                    edit(
                        ui,
                        tr!("Предыдущая"),
                        &key("bookmark_prev"),
                        marked,
                        "bookmark_prev",
                    );
                    edit(
                        ui,
                        tr!("Убрать все"),
                        "",
                        doc.is_some_and(|d| d.has_marks()),
                        "bookmark_clear",
                    );
                });
            });
            ui.menu_button(tr!("Поиск"), |ui| {
                ui.set_min_width(240.0);
                if item(ui, tr!("Найти…"), &key("find"), has_doc) {
                    actions.push(Action::Find);
                }
                if item(ui, tr!("Заменить…"), &key("replace"), has_doc) {
                    actions.push(Action::Replace);
                }
                let queried = has_doc && self.search.has_query();
                if item(ui, tr!("Найти далее"), "F3", queried) {
                    actions.push(Action::FindNext);
                }
                if item(ui, tr!("Найти ранее"), "Shift+F3", queried) {
                    actions.push(Action::FindPrev);
                }
                ui.separator();
                if item(ui,tr!("Навигация по коду"),&key("symbols"),has_doc) {
                    actions.push(Action::Navigate(String::new(),false));
                }
                for (forward,id,label) in [(false,"nav_back",tr!("Назад по переходам")),(true,"nav_forward",tr!("Вперёд по переходам"))] {
                    if item(ui,label,&key(id),has_doc){actions.push(Action::Travel(forward));}
                }
                if item(ui, tr!("Перейти к строке…"), &key("goto"), has_doc) {
                    actions.push(Action::GotoLine);
                }
                ui.separator();
                if item(ui, tr!("Найти в файлах…"), &key("find_files"), true)
                {
                    actions.push(Action::FindFiles);
                }
                if item(ui, tr!("Замена на сайте"), &key("site_replace"), true) {
                    actions.push(Action::SiteReplace);
                }
                if item(ui, tr!("Связанные файлы"), "", has_doc)
                    && let Some(doc) = self.docs.get(self.active) {
                    actions.push(Action::Related(doc.id));
                }
            });
            ui.menu_button(tr!("Вид"), |ui| {
                ui.set_min_width(260.0);
                if item(ui, tr!("Палитра команд…"), &key("palette"), true) {
                    actions.push(Action::Jump(">"));
                }
                ui.separator();
                ui.menu_button(tr!("Тема"), |ui| {
                    ui.set_min_width(180.0);
                    let dark = self.settings.look.dark;
                    if ui.radio(dark, tr!("Тёмная")).clicked() && !dark {
                        actions.push(Action::ToggleTheme);
                    }
                    if ui.radio(!dark, tr!("Светлая")).clicked() && dark {
                        actions.push(Action::ToggleTheme);
                    }
                });
                let wrap = if self.settings.wrap {
                    tr!("Выключить перенос строк")
                } else {
                    tr!("Перенос строк")
                };
                if item(ui, wrap, &key("wrap"), true) {
                    actions.push(Action::ToggleWrap);
                }
                let current = self.docs.get(self.active);
                let visual_ok = current.is_some_and(crate::visual::supports);
                let visual_on = current.is_some_and(|d| self.visual.contains_key(&d.id));
                let visual = if visual_on {
                    tr!("Вернуться к коду")
                } else {
                    tr!("Визуальный редактор")
                };
                if item(ui, visual, &key("visual"), visual_ok) {
                    actions.push(Action::ToggleVisual);
                }
                let spaces = if self.settings.edit.whitespace {
                    tr!("Скрыть пробелы и табуляцию")
                } else {
                    tr!("Показать пробелы и табуляцию")
                };
                if item(ui, spaces, "", true) {
                    actions.push(Action::ToggleSpaces);
                }
                ui.menu_button(tr!("Сворачивание"), |ui| {
                    ui.set_min_width(240.0);
                    let doc = self.docs.get(self.active);
                    let line = doc.map_or(0, |d| d.cursor_line());
                    let foldable =
                        doc.is_some_and(|d| d.block_around(line).is_some_and(|(h, _)| !d.is_folded(h)));
                    let unfoldable =
                        doc.is_some_and(|d| d.folded_at(line));
                    let any_folds = doc.is_some_and(|d| d.has_folds());
                    let blocks = doc.is_some_and(|d| d.has_blocks());
                    for (kind, label, id, enabled) in [
                        (0, tr!("Свернуть блок"), "fold", foldable),
                        (1, tr!("Развернуть блок"), "unfold", unfoldable),
                        (2, tr!("Свернуть всё"), "fold_all", blocks),
                        (3, tr!("Развернуть всё"), "unfold_all", any_folds),
                    ] {
                        if item(ui, label, &key(id), enabled) {
                            actions.push(Action::Fold(kind));
                        }
                    }
                });
                ui.menu_button(tr!("Размер шрифта"), |ui| {
                    ui.set_min_width(220.0);
                    if item(ui, tr!("Увеличить"), &fixed("+"), true) {
                        actions.push(Action::Zoom(1));
                    }
                    if item(ui, tr!("Уменьшить"), &fixed("−"), true) {
                        actions.push(Action::Zoom(-1));
                    }
                    if item(ui, tr!("По умолчанию"), &fixed("0"), true) {
                        actions.push(Action::Zoom(0));
                    }
                });
                ui.separator();
                for (pane, show, hide, shortcut) in [
                    (Pane::Project, tr!("Папка проекта"), tr!("Скрыть папку проекта"), "project"),
                    (Pane::Project2, tr!("Вторая папка проекта"), tr!("Скрыть вторую папку"), ""),
                    (Pane::Log, tr!("Журнал"), tr!("Скрыть журнал"), "log"),
                ] {
                    let label = if self.pane_open(pane) { hide } else { show };
                    if item(ui, label, &key(shortcut), true) {
                        actions.push(Action::Toggle(pane));
                    }
                }
                ui.separator();
                if item(ui, tr!("Git · текущий проект"), "Ctrl+Shift+G", true) {
                    actions.push(Action::Scm);
                }
                for pane in [Pane::FileHistory, Pane::WorkLog, Pane::Publish, Pane::Drafts] {
                    if item(ui, &pane.title(), "", true) {
                        actions.push(Action::Toggle(pane));
                    }
                }
                ui.separator();
                if item(ui, tr!("Сбросить расположение панелей"), "", true) {
                    actions.push(Action::ResetLayout);
                }
            });
            let mut sections = |ui: &mut Ui| {
                ui.menu_button(tr!("Подключения"), |ui| {
                    ui.set_min_width(280.0);
                    if item(ui, tr!("Все подключения…"), "", true) {
                        crate::remote::ask_editor(crate::remote::Section::Hosts, None, false);
                        ui.close();
                    }
                    ui.separator();
                    let label = if self.pane_open(Pane::Hosts) {
                        tr!("Скрыть удалённые хосты")
                    } else {
                        tr!("Удалённые хосты (SFTP/FTP)")
                    };
                    if item(ui, label, &key("hosts"), true) {
                        actions.push(Action::Toggle(Pane::Hosts));
                    }
                    let extra: Vec<(Pane, String, String)> = self
                        .hosts_panes()
                        .into_iter()
                        .skip(1)
                        .filter(|pane| {
                            let i = pane.host_index().unwrap_or(0);
                            self.host_shown(i) || self.remotes[i].in_use()
                        })
                        .map(|pane| {
                            let n = pane.host_index().unwrap_or(0) + 1;
                            (
                                pane,
                                tf!("Подключение {n} (SFTP/FTP)", "Connection {n} (SFTP/FTP)"),
                                tf!("Скрыть подключение {n}", "Hide connection {n}"),
                            )
                        })
                        .collect();
                    for (pane, show, hide) in &extra {
                        let label = if self.pane_open(*pane) { hide } else { show };
                        if item(ui, label, "", true) {
                            actions.push(Action::Toggle(*pane));
                        }
                    }
                    if self.remotes.len() < 16 && item(ui, tr!("Ещё одно подключение"), "", true)
                    {
                        actions.push(Action::AddHosts);
                    }
                    ui.separator();
                    for (pane, show, hide, shortcut) in [
                        (Pane::Console, tr!("Консоль (SSH, Telnet, Mosh)"), tr!("Скрыть консоль"), "console"),
                        (Pane::Db, tr!("База данных"), tr!("Скрыть базу данных"), "db"),
                        (Pane::Make, tr!("Makefile"), tr!("Скрыть Makefile"), "make"),
                    ] {
                        let label = if self.pane_open(pane) { hide } else { show };
                        if item(ui, label, &key(shortcut), true) {
                            actions.push(Action::Toggle(pane));
                        }
                    }
                    ui.separator();
                    let backups = crate::remote::backups_dir().filter(|d| d.is_dir());
                    if item(ui, tr!("Резервные копии с серверов"), "", backups.is_some())
                        && let Some(dir) = backups
                        && let Err(e) = crate::text::preview::open_folder(&dir)
                    {
                        let now = ui.input(|i| i.time);
                        self.notify(
                            tf!(
                                "Не удалось открыть папку: {e}",
                                "Could not open the folder: {e}"
                            ),
                            now,
                        );
                    }
                    if item(ui, tr!("Подключение ИИ-агентов…"), "", true) {
                        actions.push(Action::Agents);
                    }
                });
                ui.menu_button(tr!("Инструменты"), |ui| {
                    ui.set_min_width(260.0);
                    let label = if self.pane_open(Pane::Diff) {
                        tr!("Скрыть сравнение файлов")
                    } else {
                        tr!("Сравнение файлов")
                    };
                    if item(ui, label, "", true) {
                        actions.push(Action::Toggle(Pane::Diff));
                    }
                    if item(
                        ui,
                        tr!("Сравнить с другим файлом"),
                        &key("compare"),
                        has_doc,
                    ) {
                        actions.push(Action::Compare);
                    }
                    if item(ui, tr!("Предпросмотр в браузере"), &key("preview"), has_doc)
                    {
                        actions.push(Action::Preview);
                    }
                    ui.separator();
                    ui.menu_button(tr!("Макросы"), |ui| {
                        ui.set_min_width(260.0);
                        let record = if self.macros.recording {
                            tr!("Остановить запись макроса")
                        } else {
                            tr!("Записать макрос")
                        };
                        if item(ui, record, &key("macro_record"), has_doc) {
                            actions.push(Action::MacroRecord);
                        }
                        let ready = has_doc && !self.macros.recording && !self.macros.events.is_empty();
                        if item(ui, tr!("Выполнить макрос"), &key("macro_play"), ready) {
                            actions.push(Action::MacroPlay);
                        }
                        if item(ui, tr!("Выполнить несколько раз…"), "", ready) {
                            actions.push(Action::MacroDialog(false));
                        }
                        if item(ui, tr!("Сохранить макрос…"), "", ready) {
                            actions.push(Action::MacroDialog(true));
                        }
                        let saved = self.settings.macro_names();
                        if !saved.is_empty() {
                            ui.menu_button(tr!("Сохранённые макросы"), |ui| {
                                ui.set_min_width(220.0);
                                for (index, name) in saved.iter().enumerate() {
                                    ui.menu_button(name, |ui| {
                                        ui.set_min_width(180.0);
                                        if item(ui, tr!("Выполнить"), "", has_doc) {
                                            actions.push(Action::MacroLoad(index, true));
                                        }
                                        if item(ui, tr!("Сделать текущим"), "", true) {
                                            actions.push(Action::MacroLoad(index, false));
                                        }
                                        if item(ui, tr!("Удалить"), "", true) {
                                            actions.push(Action::MacroDelete(index));
                                        }
                                    });
                                }
                            });
                        }
                    });
                });
                ui.menu_button(tr!("Плагины"), |ui| {
                    ui.set_min_width(260.0);
                    for (index, plugin) in self.plugins.external() {
                        let shortcut = crate::system::keys::shortcut_label(&plugin.shortcut);
                        if item(ui, &plugin.name, &shortcut, true) {
                            actions.push(Action::Plugin(index));
                        }
                    }
                    for (index, plugin) in self.plugins.workers() {
                        let enabled = plugin.broken().is_none();
                        let mut entries = |ui: &mut Ui| {
                            for (command, def) in plugin.commands().iter().enumerate() {
                                let shortcut = crate::system::keys::shortcut_label(&def.key);
                                if item(ui, &def.title, &shortcut, enabled) {
                                    actions.push(Action::PluginCommand(index, command));
                                }
                            }
                            for (panel, def) in plugin.panels().iter().enumerate() {
                                if item(ui, &def.title, "", enabled) {
                                    actions.push(Action::PluginPanel(index, panel));
                                }
                            }
                            if !plugin.setting_defs().is_empty() && item(ui, tr!("Настройки…"), "", true)
                            {
                                actions.push(Action::PluginSettings(index));
                            }
                        };
                        let count = plugin.commands().len()
                            + plugin.panels().len()
                            + usize::from(!plugin.setting_defs().is_empty());
                        match count {
                            0 => {}
                            1 if plugin.setting_defs().is_empty() => entries(ui),
                            _ => {
                                ui.menu_button(plugin.name(), |ui| {
                                    ui.set_min_width(240.0);
                                    entries(ui);
                                });
                            }
                        }
                    }
                    if self.plugins.count() == 0 {
                        ui.weak(tr!("Плагинов пока нет"));
                    }
                    ui.separator();
                    if item(ui, tr!("Управление плагинами…"), "", true) {
                        actions.push(Action::PluginsManage);
                    }
                    if item(ui, tr!("Доступ плагинов"), &key("plugin_access"), true) {
                        actions.push(Action::Toggle(Pane::PluginAccess));
                    }
                    if item(ui, tr!("Открыть папку плагинов"), "", true) {
                        actions.push(Action::PluginsFolder);
                    }
                    if item(ui, tr!("Перечитать"), "", true) {
                        actions.push(Action::PluginsReload);
                    }
                });
                ui.menu_button(tr!("Справка"), |ui| {
                    ui.set_min_width(220.0);
                    if item(ui, tr!("Справка TrorPad"), &key("help"), true) {
                        actions.push(Action::Help(false));
                    }
                    if item(ui, tr!("Проверить обновления"), "", true) {
                        actions.push(Action::CheckUpdates);
                    }
                    if item(ui, tr!("Сообщить об ошибке"), "", true) {
                        actions.push(Action::Help(true));
                    }
                });
            };
            if ui.available_width() < 720.0 {
                ui.menu_button(tr!("Ещё"), sections);
            } else {
                sections(ui);
            }
            let layout = self.settings.layout;
            let tools = ui.available_width() > 510.0;
            if tools && layout != dock::Preset::Canvas {
                if layout == dock::Preset::Focus {
                    let labels = ui.available_width() > 866.0;
                    ui.add_space(16.0);
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        self.panel_tools(ui, pal, actions, labels);
                    });
                } else {
                    self.panel_tools(ui, pal, actions, false);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                caption(ui, pal, actions);
                if ui.available_width() < 200.0 {
                    drag_space(ui);
                    return;
                }
                let theme_hint = if self.settings.look.dark {
                    tr!("Светлая тема")
                } else {
                    tr!("Тёмная тема")
                };
                if Self::tool_button(ui, pal, 3, false, theme_hint) {
                    actions.push(Action::ToggleTheme);
                }
                if Self::tool_button(ui, pal, 2, self.settings.wrap, tr!("Перенос строк"))
                {
                    actions.push(Action::ToggleWrap);
                }
                if let Some(doc) = self.docs.get(self.active)
                    && crate::visual::supports(doc)
                {
                    let on = self.visual.contains_key(&doc.id);
                    let hint = if on {
                        tr!("Вернуться к коду")
                    } else {
                        tr!("Визуальный редактор")
                    };
                    if Self::tool_button(ui, pal, 5, on, hint) {
                        actions.push(Action::ToggleVisual);
                    }
                }
                if !tools && ui.available_width() > 164.0 {
                    if Self::tool_button(
                        ui,
                        pal,
                        1,
                        dock::has(&self.dock, Pane::Console),
                        tr!("Консоль"),
                    ) {
                        actions.push(Action::Toggle(Pane::Console));
                    }
                    if Self::tool_button(
                        ui,
                        pal,
                        0,
                        dock::has(&self.dock, Pane::Hosts),
                        tr!("Удалённые хосты"),
                    ) {
                        actions.push(Action::Toggle(Pane::Hosts));
                    }
                }
                if crate::widgets::plus_button(ui, pal, egui::vec2(30.0, 26.0))
                    .on_hover_text(tr!("Новая вкладка"))
                    .clicked()
                {
                    actions.push(Action::New);
                }
                drag_space(ui);
            });
        });
    }
}

fn drag_space(ui: &mut Ui) {
    let area = ui.available_rect_before_wrap();
    if area.width() < 1.0 {
        return;
    }
    let drag = ui.interact(area, ui.scope_id().with("window_drag"), Sense::click_and_drag());
    if drag.double_clicked() {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
    } else if drag.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

fn caption(ui: &mut Ui, pal: &Palette, actions: &mut Vec<Action>) {
    let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    for (n, label) in [
        tr!("Закрыть окно"),
        if max { tr!("Восстановить размер окна") } else { tr!("Развернуть окно") },
        tr!("Свернуть окно"),
    ].into_iter().enumerate() {
        let size = egui::vec2(if ui.max_rect().width() < 480.0 { 28.0 } else { 38.0 }, 26.0);
        let (r, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let hot = response.hovered();
        if hot {
            ui.painter().rect_filled(r, 5., if n == 0 { crate::widgets::DANGER } else { pal.surface });
        }
        let color = if hot { pal.text } else { pal.subtext };
        let stroke = Stroke::new(1.25, color);
        let p = |x, y| r.center() + egui::vec2(x, y);
        let square = |x, y, d| {
            ui.painter().rect_stroke(Rect::from_min_size(p(x,y),egui::vec2(d,d)),1.,stroke,egui::StrokeKind::Inside);
        };
        match n {
            0 => { ui.painter().line_segment([p(-4.,-4.),p(4.,4.)],stroke); ui.painter().line_segment([p(-4.,4.),p(4.,-4.)],stroke); }
            1 if max => {
                square(-5., -3., 8.);
                ui.painter().line_segment([p(-3.,-5.),p(5.,-5.)], stroke);
                ui.painter().line_segment([p(5.,-5.),p(5.,3.)], stroke);
            }
            1 => square(-5., -5., 10.),
            _ => { ui.painter().line_segment([p(-5.,0.),p(5.,0.)],stroke); }
        }
        if response.on_hover_text(label).clicked() {
            match n {
                0 => actions.push(Action::Quit),
                1 => ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max)),
                _ => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
            }
        }
    }
}

#[test]
fn caption_hover_and_maximize_only_on_release_inside() {
    use egui_kittest::{Harness, kittest::Queryable};
    for (width, maximized) in [(380., false), (840., true)] {
        let pal = crate::theme::palette(true, 0, &Default::default());
        let mut h = Harness::builder().with_size(egui::vec2(width, 56.)).build_ui(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                caption(ui, &pal, &mut Vec::new());
                drag_space(ui);
            });
        });
        h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap().maximized = Some(maximized);
        h.run_steps(3);
        let label = if maximized { tr!("Восстановить размер окна") } else { tr!("Развернуть окно") };
        let button = h.get_by_label(label).rect();
        let other = h.get_by_label(tr!("Свернуть окно")).rect();
        let hovered = |h: &Harness<'_>, point| h.output().shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Rect(r) if r.fill == pal.surface && r.rect.contains(point))
        });
        let commands = |h: &Harness<'_>| h.output().viewport_output[&egui::ViewportId::ROOT]
            .commands.iter().filter_map(|cmd| match cmd {
                ViewportCommand::Maximized(value) => Some(*value),
                _ => None,
            }).collect::<Vec<_>>();
        let hold = |h: &mut Harness<'_>, pos, pressed| {
            h.event(egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            });
            h.step();
        };
        h.hover_at(other.center());
        h.run_steps(2);
        assert!(hovered(&h, other.center()));
        assert!(!hovered(&h, button.center()));
        h.hover_at(button.center());
        h.run_steps(2);
        assert!(hovered(&h, button.center()));
        assert!(!hovered(&h, other.center()));
        hold(&mut h, button.center(), true);
        assert!(commands(&h).is_empty());
        h.hover_at(other.center());
        h.step();
        hold(&mut h, other.center(), false);
        assert!(commands(&h).is_empty());
        h.hover_at(button.center());
        h.run_steps(2);
        hold(&mut h, button.center(), true);
        assert!(commands(&h).is_empty());
        hold(&mut h, button.center(), false);
        assert_eq!(commands(&h), [!maximized]);
        h.step();
        assert!(commands(&h).is_empty());
        let drag = egui::pos2(45., button.center().y);
        h.hover_at(drag);
        h.run_steps(2);
        hold(&mut h, drag, true);
        h.hover_at(drag + egui::vec2(30., 0.));
        h.step();
        assert!(h.output().viewport_output[&egui::ViewportId::ROOT].commands.iter()
            .any(|cmd| matches!(cmd, ViewportCommand::StartDrag)));
    }
}
