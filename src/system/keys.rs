use std::collections::BTreeMap;

use eframe::egui::{self, Button, Key, KeyboardShortcut, Modifiers, RichText, Ui};

use crate::theme::Palette;

pub struct KeysEdit<'a> {
    pub custom: &'a mut BTreeMap<String, String>,
    pub capturing: &'a mut Option<usize>,
}

pub fn keys_section(ui: &mut Ui, pal: &Palette, keys: KeysEdit, note: &mut Option<String>) {
    let current: Vec<String> = COMMANDS
        .iter()
        .map(|(id, _, default, _)| {
            keys.custom
                .get(*id)
                .cloned()
                .unwrap_or_else(|| (*default).to_owned())
        })
        .collect();
    if let Some(index) = *keys.capturing {
        let pressed = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => Some(egui::KeyboardShortcut::new(*modifiers, *key)),
                _ => None,
            })
        });
        if let Some(shortcut) = pressed {
            *keys.capturing = None;
            if shortcut.logical_key != egui::Key::Escape {
                let text = format_shortcut(&shortcut).replace('⌘', "Ctrl");
                let taken = current
                    .iter()
                    .position(|c| parse_shortcut(c) == parse_shortcut(&text))
                    .filter(|other| *other != index);
                if !usable_shortcut(&shortcut) {
                    *note = Some(tf!(
                        "{text}: нужно сочетание с Ctrl или Alt либо F1–F12",
                        "{text}: a shortcut with Ctrl or Alt or F1–F12 is needed"
                    ));
                } else if let Some(other) = taken {
                    *note = Some(tf!(
                        "{text} уже занято: {}",
                        "{text} is already taken: {}",
                        tr!(COMMANDS[other].1)
                    ));
                } else {
                    keys.custom.insert(COMMANDS[index].0.to_owned(), text);
                }
            }
        }
    }
    egui::Grid::new("tror_prefs_keys")
        .num_columns(2)
        .spacing([22.0, 6.0])
        .show(ui, |ui| {
            for (index, (id, label, default, _)) in COMMANDS.iter().enumerate() {
                ui.label(tr!(*label));
                ui.horizontal(|ui| {
                    let capturing = *keys.capturing == Some(index);
                    let text = if capturing {
                        tr!("нажмите сочетание…").to_owned()
                    } else if current[index].is_empty() {
                        tr!("не задано").to_owned()
                    } else {
                        parse_shortcut(&current[index])
                            .map(|s| format_shortcut(&s))
                            .unwrap_or_else(|| current[index].clone())
                    };
                    let color = if capturing {
                        pal.accent
                    } else if current[index].is_empty() {
                        pal.faint
                    } else {
                        pal.text
                    };
                    let button = Button::new(RichText::new(text).color(color))
                        .min_size(egui::vec2(150.0, 0.0));
                    if ui.add(button).clicked() {
                        *keys.capturing = if capturing { None } else { Some(index) };
                    }
                    if !current[index].is_empty() && ui.button(tr!("Убрать")).clicked() {
                        keys.custom.insert((*id).to_owned(), String::new());
                    }
                    if keys.custom.contains_key(*id)
                        && ui
                            .button("↺")
                            .on_hover_text(if default.is_empty() {
                                tr!("По умолчанию: не задано").to_owned()
                            } else {
                                tf!("По умолчанию: {default}", "Default: {default}")
                            })
                            .clicked()
                    {
                        keys.custom.remove(*id);
                    }
                });
                ui.end_row();
            }
        });
}

pub const COMMANDS: [(&str, &str, &str, bool); 56] = [
    ("new", "Новый файл", "Ctrl+N", true),
    ("open", "Открыть файл", "Ctrl+O", true),
    ("open_folder", "Открыть папку", "Ctrl+Shift+O", true),
    ("save", "Сохранить", "Ctrl+S", true),
    ("save_as", "Сохранить как", "Ctrl+Shift+S", true),
    ("save_all", "Сохранить все", "", true),
    ("print", "Печать", "Ctrl+Alt+Shift+P", true),
    ("symbols", "Навигация по коду", "Ctrl+Shift+J", true),
    ("nav_back", "Назад по переходам", "Alt+Left", true),
    ("nav_forward", "Вперёд по переходам", "Alt+Right", true),
    ("quick_open", "Быстрое открытие файла", "Ctrl+P", false),
    ("palette", "Палитра команд", "F1", false),
    ("close_tab", "Закрыть вкладку", "Ctrl+W", true),
    ("reopen", "Открыть закрытую вкладку", "Ctrl+Shift+T", true),
    ("next_tab", "Следующая вкладка", "Ctrl+Tab", true),
    ("prev_tab", "Предыдущая вкладка", "Ctrl+Shift+Tab", true),
    ("duplicate_line", "Дублировать строку", "Ctrl+Shift+D", true),
    ("delete_line", "Удалить строку", "Ctrl+Shift+K", true),
    ("line_up", "Переместить строку вверх", "Alt+Up", true),
    ("line_down", "Переместить строку вниз", "Alt+Down", true),
    ("upper", "Регистр: ПРОПИСНЫЕ", "Ctrl+Shift+U", true),
    ("lower", "Регистр: строчные", "Ctrl+U", true),
    ("trim", "Удалить пробелы в конце строк", "", true),
    ("bookmark", "Закладка: поставить или снять", "Ctrl+F2", true),
    ("bookmark_next", "Следующая закладка", "F2", true),
    ("bookmark_prev", "Предыдущая закладка", "Shift+F2", true),
    ("find", "Найти", "Ctrl+F", true),
    ("replace", "Заменить", "Ctrl+H", true),
    ("find_next", "Найти далее", "F3", true),
    ("find_prev", "Найти ранее", "Shift+F3", true),
    ("goto", "Перейти к строке", "Ctrl+G", true),
    ("fold", "Свернуть блок", "Ctrl+Alt+F", true),
    ("unfold", "Развернуть блок", "Ctrl+Alt+Shift+F", true),
    ("fold_all", "Свернуть всё", "Alt+0", true),
    ("unfold_all", "Развернуть всё", "", true),
    ("find_files", "Найти в файлах проекта", "Ctrl+Shift+F", true),
    ("site_replace", "Замена на сайте", "Ctrl+Shift+H", true),
    (
        "macro_record",
        "Запись макроса: начать или остановить",
        "Ctrl+Shift+R",
        true,
    ),
    ("macro_play", "Выполнить макрос", "Ctrl+Shift+P", true),
    ("wrap", "Перенос строк", "Alt+Z", false),
    ("visual", "Визуальный редактор", "Ctrl+Shift+E", false),
    ("theme", "Сменить тему", "", false),
    ("settings", "Настройки", "Ctrl+Comma", false),
    ("project", "Папка проекта", "F7", false),
    ("hosts", "Удалённые хосты", "F8", false),
    ("console", "Консоль", "F9", false),
    ("drafts", "Восстановление", "", false),
    ("plugin_access", "Доступ плагинов", "", false),
    ("log", "Журнал", "", false),
    ("server_search", "Поиск на сервере", "", false),
    ("db", "База данных", "", false),
    ("make", "Makefile", "", false),
    ("compare", "Сравнить файлы", "", false),
    ("compare_server", "Сравнить с версией на сервере", "", false),
    ("preview", "Предпросмотр в браузере", "F12", false),
    ("help", "Справка TrorPad", "", false),
];

fn parse_shortcut(text: &str) -> Option<KeyboardShortcut> {
    let mut modifiers = Modifiers::NONE;
    let mut key = None;
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "cmd" | "⌘" => modifiers |= Modifiers::COMMAND,
            "shift" => modifiers |= Modifiers::SHIFT,
            "alt" => modifiers |= Modifiers::ALT,
            _ => key = Some(Key::from_name(part)?),
        }
    }
    Some(KeyboardShortcut::new(modifiers, key?))
}

fn format_shortcut(shortcut: &KeyboardShortcut) -> String {
    let mut parts = Vec::new();
    let m = shortcut.modifiers;
    if m.command || m.ctrl || m.mac_cmd {
        parts.push(if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl"
        });
    }
    if m.alt {
        parts.push("Alt");
    }
    if m.shift {
        parts.push("Shift");
    }
    parts.push(shortcut.logical_key.name());
    parts.join("+")
}

fn usable_shortcut(shortcut: &KeyboardShortcut) -> bool {
    let m = shortcut.modifiers;
    let plain = !(m.command || m.ctrl || m.mac_cmd || m.alt);
    let function =
        shortcut.logical_key.name().starts_with('F') && shortcut.logical_key.name().len() > 1;
    !plain || function
}

fn consume_shortcut(input: &mut egui::InputState, shortcut: &KeyboardShortcut) -> bool {
    let mut found = false;
    input.events.retain(|event| {
        let hit = !found
            && matches!(event, egui::Event::Key { key, pressed: true, modifiers, .. }
                if *key == shortcut.logical_key && modifiers.matches_exact(shortcut.modifiers));
        found |= hit;
        !hit
    });
    found
}

fn shortcut_weight(s: &KeyboardShortcut) -> u8 {
    let m = s.modifiers;
    m.shift as u8 + m.alt as u8 + (m.command || m.ctrl || m.mac_cmd) as u8
}

pub fn shortcut_label(text: &str) -> String {
    parse_shortcut(text)
        .map(|s| format_shortcut(&s))
        .unwrap_or_default()
}

pub struct Keys {
    bound: Vec<(usize, KeyboardShortcut)>,
}

pub enum Pressed<T> {
    Command(&'static str),
    Extra(T),
}

impl Keys {
    pub fn new(custom: &BTreeMap<String, String>) -> Self {
        let mut bound: Vec<(usize, KeyboardShortcut)> = COMMANDS
            .iter()
            .enumerate()
            .filter_map(|(index, (id, _, default, _))| {
                let text = custom.get(*id).map(String::as_str).unwrap_or(default);
                Some((index, parse_shortcut(text)?))
            })
            .collect();
        bound.sort_by_key(|(_, shortcut)| std::cmp::Reverse(shortcut_weight(shortcut)));
        Self { bound }
    }

    pub fn pressed<T>(
        &self,
        input: &mut egui::InputState,
        extra: Vec<(String, T)>,
        skip: impl Fn(bool) -> bool,
    ) -> Vec<Pressed<T>> {
        let mut extra: Vec<(KeyboardShortcut, T)> = extra
            .into_iter()
            .filter_map(|(text, item)| Some((parse_shortcut(&text)?, item)))
            .filter(|(shortcut, _)| usable_shortcut(shortcut))
            .collect();
        extra.sort_by_key(|(shortcut, _)| std::cmp::Reverse(shortcut_weight(shortcut)));
        let mut extra = extra.into_iter().peekable();
        let mut out = Vec::new();
        for (index, shortcut) in &self.bound {
            while let Some((next, _)) = extra.peek()
                && shortcut_weight(next) > shortcut_weight(shortcut)
            {
                if let Some((next, item)) = extra.next()
                    && consume_shortcut(input, &next)
                {
                    out.push(Pressed::Extra(item));
                }
            }
            let (id, _, _, editing) = COMMANDS[*index];
            if skip(editing) || !consume_shortcut(input, shortcut) {
                continue;
            }
            if shortcut.modifiers.alt {
                input.events.retain(|e| !matches!(e, egui::Event::Text(_)));
            }
            out.push(Pressed::Command(id));
        }
        for (shortcut, item) in extra {
            if consume_shortcut(input, &shortcut) {
                out.push(Pressed::Extra(item));
            }
        }
        out
    }

    pub fn label(&self, id: &str) -> String {
        self.bound
            .iter()
            .find(|(index, _)| COMMANDS[*index].0 == id)
            .map(|(_, shortcut)| format_shortcut(shortcut))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Key;

    #[test]
    fn shortcuts_parse_format_and_override() {
        let s = parse_shortcut("Ctrl+Shift+S").unwrap();
        assert!(s.modifiers.command && s.modifiers.shift && !s.modifiers.alt);
        assert_eq!(s.logical_key, Key::S);
        assert_eq!(
            parse_shortcut(&format_shortcut(&s).replace('⌘', "Ctrl")),
            Some(s)
        );
        assert_eq!(parse_shortcut("F8").unwrap().logical_key, Key::F8);
        assert_eq!(
            parse_shortcut("Ctrl+Comma").unwrap().logical_key,
            Key::Comma
        );
        assert_eq!(parse_shortcut(""), None);
        assert_eq!(parse_shortcut("Ctrl+"), None);
        assert_eq!(parse_shortcut("Ctrl+Nonsense"), None);
        assert!(
            usable_shortcut(&parse_shortcut("F5").unwrap())
                && usable_shortcut(&parse_shortcut("Alt+Z").unwrap())
        );
        assert!(
            !usable_shortcut(&parse_shortcut("A").unwrap())
                && !usable_shortcut(&parse_shortcut("Shift+A").unwrap())
        );

        for (id, _, default, _) in COMMANDS {
            assert!(
                default.is_empty() || parse_shortcut(default).is_some(),
                "{id}"
            );
        }
        let mut custom = BTreeMap::new();
        custom.insert("save".to_owned(), "Ctrl+Alt+S".to_owned());
        custom.insert("hosts".to_owned(), String::new());
        custom.insert("db".to_owned(), "F6".to_owned());
        let keys = Keys::new(&custom);
        assert!(keys.label("save").ends_with("+Alt+S"));
        assert_eq!(keys.label("hosts"), "");
        assert_eq!(keys.label("db"), "F6");
        assert_eq!(keys.label("console"), "F9");
        let first = keys.bound[0].1;
        assert!(first.modifiers.shift || first.modifiers.alt);
    }
}
