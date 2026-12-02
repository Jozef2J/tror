use std::collections::BTreeMap;
use std::path::PathBuf;

use eframe::egui::{
    self, Button, Color32, ComboBox, Key, KeyboardShortcut, Modifiers, RichText, ScrollArea, Sense, Stroke, Ui,
};
use serde::{Deserialize, Serialize};

use egui_stack::DockState;

use crate::dock::Pane;
use crate::text::editor::Edit;
use crate::text::highlight::{self, SYNTAX_PARTS};
use crate::theme::{self, PARTS, Palette};

type Colors = BTreeMap<String, [u8; 3]>;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Look {
    pub dark: bool,
    pub accent: usize,
    pub colors_dark: Colors,
    pub colors_light: Colors,
    pub syntax_dark: String,
    pub syntax_light: String,
    pub code_dark: Colors,
    pub code_light: Colors,
    pub ui_font: Option<PathBuf>,
    pub code_font: Option<PathBuf>,
    pub ui_size: f32,
    pub font_size: f32,
    pub line_spacing: f32,
    pub radius: u8,
    pub tab_width: u8,
    pub log_dark: Colors,
    pub log_light: Colors,
}

pub const LOG_PARTS: [(&str, &str, u32, u32); 4] = [
    ("server", "Ответы сервера", 0x5fcf80, 0x1e8a3c),
    ("client", "Команды клиента", 0x6fa8ff, 0x1f5fd1),
    ("error", "Ошибки", 0xff6b6b, 0xd02b2b),
    ("info", "Служебные сообщения", 0xa0a7b4, 0x5c6370),
];

impl Default for Look {
    fn default() -> Self {
        Self {
            dark: true,
            accent: 0,
            colors_dark: Colors::new(),
            colors_light: Colors::new(),
            syntax_dark: highlight::DEFAULT_DARK.into(),
            syntax_light: highlight::DEFAULT_LIGHT.into(),
            code_dark: Colors::new(),
            code_light: Colors::new(),
            ui_font: None,
            code_font: None,
            ui_size: 13.5,
            font_size: 14.0,
            line_spacing: 1.5,
            radius: 7,
            tab_width: 4,
            log_dark: Colors::new(),
            log_light: Colors::new(),
        }
    }
}

impl Look {
    pub fn palette(&self) -> Palette {
        let colors = if self.dark {
            &self.colors_dark
        } else {
            &self.colors_light
        };
        theme::palette(self.dark, self.accent, colors)
    }

    pub fn syntax(&self) -> (&str, &Colors) {
        if self.dark {
            (&self.syntax_dark, &self.code_dark)
        } else {
            (&self.syntax_light, &self.code_light)
        }
    }

    pub fn log_colors(&self) -> [Color32; 4] {
        let custom = if self.dark {
            &self.log_dark
        } else {
            &self.log_light
        };
        LOG_PARTS.map(|(key, _, dark, light)| match custom.get(key) {
            Some([r, g, b]) => Color32::from_rgb(*r, *g, *b),
            None => {
                let hex = if self.dark { dark } else { light };
                Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
            }
        })
    }

    pub fn clamp(&mut self) {
        self.ui_size = self.ui_size.clamp(10.0, 20.0);
        self.font_size = self.font_size.clamp(8.0, 40.0);
        self.line_spacing = self.line_spacing.clamp(1.0, 3.0);
        self.radius = self.radius.min(16);
        self.tab_width = self.tab_width.clamp(1, 16);
        self.accent = self.accent.min(theme::ACCENTS.len() - 1);
    }
}

pub type View = (PathBuf, Vec<usize>, Vec<(usize, usize)>);

pub const MAX_RECENT: usize = 12;

pub type Session = (Vec<(u64, PathBuf)>, Vec<PathBuf>, usize);

pub struct Startup {
    pub plugins_off: Vec<String>,
    pub panel_sizes: Vec<(Pane, bool, f32)>,
    pub projects: [Option<PathBuf>; 2],
    pub hosts: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub plugins_off: Vec<String>,
    pub look: Look,
    pub wrap: bool,
    pub recent: Vec<PathBuf>,
    pub open: Vec<(u64, PathBuf)>,
    pub active: usize,
    pub floats: crate::dock::Floats,
    pub keys: BTreeMap<String, String>,
    pub detached: Vec<crate::dock::Pane>,
    pub homes: Vec<(crate::dock::Pane, crate::dock::Home)>,
    pub panel_sizes: Vec<(crate::dock::Pane, bool, f32)>,
    pub project: Option<PathBuf>,
    pub project2: Option<PathBuf>,
    pub recent_projects: Vec<PathBuf>,
    pub project_tree: bool,
    pub remote_tree: bool,
    pub project_size: bool,
    pub project_date: bool,
    pub dictionaries: BTreeMap<String, String>,
    pub hosts: usize,
    pub tab_colors: BTreeMap<String, u8>,
    pub edit: Edit,
    pub restore: bool,
    pub autosave: bool,
    pub keep_session: bool,
    pub updates: bool,
    pub mcp: bool,
    pub passwords_in_file: bool,
    pub language: String,
    pub macros: Vec<(String, Vec<egui::Event>)>,
    pub views: Vec<View>,
    pub scrollback: u32,
    pub db_rows: u32,
    pub columns: [f32; 3],
    pub pinned: Vec<PathBuf>,
    pub section: usize,
    migrated: bool,
    session: Vec<PathBuf>,
    dark: bool,
    accent: usize,
    font_size: f32,
    line_spacing: f32,
}

impl Default for Settings {
    fn default() -> Self {
        let look = Look::default();
        Self {
            plugins_off: Vec::new(),
            wrap: false,
            recent: Vec::new(),
            open: Vec::new(),
            active: 0,
            floats: Vec::new(),
            keys: BTreeMap::new(),
            detached: Vec::new(),
            homes: Vec::new(),
            panel_sizes: Vec::new(),
            project: None,
            project2: None,
            recent_projects: Vec::new(),
            project_tree: true,
            remote_tree: false,
            project_size: false,
            project_date: false,
            dictionaries: BTreeMap::new(),
            hosts: 1,
            tab_colors: BTreeMap::new(),
            edit: Edit::default(),
            restore: true,
            autosave: true,
            keep_session: true,
            updates: true,
            mcp: false,
            passwords_in_file: false,
            language: String::new(),
            macros: Vec::new(),
            views: Vec::new(),
            scrollback: 5000,
            db_rows: 5000,
            columns: crate::widgets::COLUMN_DEFAULTS,
            pinned: Vec::new(),
            section: 0,
            migrated: false,
            session: Vec::new(),
            dark: look.dark,
            accent: look.accent,
            font_size: look.font_size,
            line_spacing: look.line_spacing,
            look,
        }
    }
}

impl Settings {
    pub fn migrate(&mut self) {
        if !self.migrated {
            self.migrated = true;
            self.look.dark = self.dark;
            self.look.accent = self.accent;
            self.look.font_size = self.font_size;
            self.look.line_spacing = self.line_spacing;
            for (i, path) in std::mem::take(&mut self.session).into_iter().enumerate() {
                self.open.push((i as u64 + 1, path));
            }
        }
        self.look.clamp();
        self.scrollback = self.scrollback.clamp(500, 100_000);
        self.db_rows = self.db_rows.clamp(100, 100_000);
        self.edit.indent = self.edit.indent.clamp(1, 8);
    }

    pub fn startup(&mut self) -> Startup {
        self.migrate();
        crate::dock::set_homes(self.homes.clone());
        self.detached
            .retain(|p| !matches!(p, Pane::Preview | Pane::ServerSearch));
        Startup {
            plugins_off: self.plugins_off.clone(),
            panel_sizes: self.panel_sizes.clone(),
            projects: [self.project.clone(), self.project2.clone()],
            hosts: self.hosts.max(
                self.detached
                    .iter()
                    .filter_map(|p| p.host_index())
                    .map(|i| i + 1)
                    .max()
                    .unwrap_or(0),
            ),
        }
    }

    pub fn agents_switch(&mut self, ui: &mut Ui, pal: &Palette) -> bool {
        crate::widgets::switch(ui, pal, &mut self.mcp, tr!("Разрешить подключение"))
    }

    pub fn remember_hosts(&mut self, count: usize) {
        self.hosts = count.max(1);
    }

    pub fn view_as_tree(&mut self, remote: bool, tree: bool) -> bool {
        let slot = if remote {
            &mut self.remote_tree
        } else {
            &mut self.project_tree
        };
        let changed = *slot != tree;
        *slot = tree;
        changed
    }

    pub fn remember_project_columns(&mut self, size: bool, date: bool) {
        if (size, date) != (self.project_size, self.project_date) {
            self.project_size = size;
            self.project_date = date;
        }
    }

    pub fn remember_widths(&mut self) {
        self.columns = crate::widgets::columns();
    }

    pub fn is_detached(&self, pane: Pane) -> bool {
        self.detached.contains(&pane)
    }

    pub fn detached_panes(&self) -> Vec<Pane> {
        self.detached.clone()
    }

    pub fn detach(&mut self, pane: Pane, rect: Option<[f32; 4]>) {
        if !self.detached.contains(&pane) {
            self.detached.push(pane);
        }
        if let Some(rect) = rect {
            self.remember_float(pane, rect);
        }
    }

    pub fn attach(&mut self, pane: Pane) {
        self.detached.retain(|p| *p != pane);
    }

    pub fn keep_detached(&mut self, keep: impl Fn(&Pane) -> bool) {
        self.detached.retain(keep);
    }

    pub fn show(&self, dock: &mut DockState<Pane>, pane: Pane) {
        crate::dock::show(dock, pane, &self.floats);
    }

    pub fn show_attached(&self, dock: &mut DockState<Pane>, pane: Pane) {
        if !self.is_detached(pane) {
            self.show(dock, pane);
        }
    }

    pub fn toggle(&mut self, dock: &mut DockState<Pane>, pane: Pane) {
        if self.is_detached(pane) {
            self.attach(pane);
        } else {
            crate::dock::toggle(dock, pane, &self.floats);
        }
    }

    pub fn float_of(&self, pane: Pane) -> Option<[f32; 4]> {
        self.floats.iter().find(|(p, _)| *p == pane).map(|(_, rect)| *rect)
    }

    pub fn remember_float(&mut self, pane: Pane, rect: [f32; 4]) {
        self.floats.retain(|(p, _)| *p != pane);
        self.floats.push((pane, rect));
    }

    pub fn reset_layout(&mut self) {
        self.panel_sizes.clear();
        self.homes.clear();
        crate::dock::set_homes(Vec::new());
    }

    pub fn remember_sizes(&mut self, sizes: &crate::dock::Sizes) {
        self.panel_sizes = sizes.known.clone();
    }

    pub fn remember_homes(&mut self) {
        self.homes = crate::dock::homes();
    }

    pub fn macro_at(&self, index: usize) -> Option<(&str, &[egui::Event])> {
        self.macros.get(index).map(|(name, events)| (name.as_str(), events.as_slice()))
    }

    pub fn macro_names(&self) -> Vec<String> {
        self.macros.iter().map(|(name, _)| name.clone()).collect()
    }

    pub fn save_macro(&mut self, name: String, events: Vec<egui::Event>) {
        match self.macros.iter_mut().find(|m| m.0 == name) {
            Some(slot) => slot.1 = events,
            None => self.macros.push((name, events)),
        }
    }

    pub fn remove_macro(&mut self, index: usize) {
        if index < self.macros.len() {
            self.macros.remove(index);
        }
    }

    pub fn recent_files(&self) -> Vec<PathBuf> {
        self.recent.clone()
    }

    pub fn remember_file(&mut self, path: &std::path::Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(MAX_RECENT);
    }

    pub fn recent_projects(&self) -> Vec<PathBuf> {
        self.recent_projects.clone()
    }

    pub fn remember_project(&mut self, path: PathBuf, second: bool) {
        self.recent_projects.retain(|p| *p != path);
        self.recent_projects.insert(0, path.clone());
        self.recent_projects.truncate(MAX_RECENT);
        if second {
            self.project2 = Some(path);
        } else {
            self.project = Some(path);
        }
    }

    pub fn forget_project(&mut self, second: bool) {
        if second {
            self.project2 = None;
        } else {
            self.project = None;
        }
    }

    pub fn view_of(&self, path: &std::path::Path) -> Option<View> {
        self.views.iter().find(|v| v.0 == path).cloned()
    }

    pub fn remember_view(&mut self, path: PathBuf, marks: Vec<usize>, folds: Vec<(usize, usize)>) {
        self.views.retain(|v| v.0 != path);
        if !marks.is_empty() || !folds.is_empty() {
            self.views.push((path, marks, folds));
        }
        let extra = self.views.len().saturating_sub(300);
        self.views.drain(..extra);
    }

    pub fn tab_color(&self, key: &str) -> Option<u8> {
        self.tab_colors.get(key).copied()
    }

    pub fn set_tab_color(&mut self, key: String, color: Option<u8>) {
        match color {
            Some(color) => self.tab_colors.insert(key, color),
            None => self.tab_colors.remove(&key),
        };
    }

    pub fn move_tab_color(&mut self, old: &str, new: String) {
        if let Some(color) = self.tab_colors.remove(old) {
            self.tab_colors.insert(new, color);
        }
    }

    pub fn shortcuts(&self) -> Keys {
        Keys::new(&self.keys)
    }

    pub fn look(&self) -> Look {
        self.look.clone()
    }

    pub fn same_look(&self, other: Option<&Look>) -> bool {
        other == Some(&self.look)
    }

    pub fn log_colors(&self) -> [Color32; 4] {
        self.look.log_colors()
    }

    pub fn palette(&self) -> Palette {
        self.look.palette()
    }

    pub fn toggle_theme(&mut self) {
        self.look.dark = !self.look.dark;
    }

    pub fn toggle_spaces(&mut self) {
        self.edit.whitespace = !self.edit.whitespace;
    }

    pub fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
    }

    pub fn reset_zoom(&mut self) {
        self.look.font_size = Look::default().font_size;
    }

    pub fn zoom(&mut self, step: f32) -> f32 {
        self.look.font_size = (self.look.font_size + step).clamp(7.0, 48.0);
        self.look.font_size
    }

    pub fn remember_open(&mut self, docs: &[crate::text::document::Document], active: usize) {
        self.open = docs
            .iter()
            .filter_map(|d| Some((d.id, d.path.clone()?)))
            .collect();
        self.pinned = docs
            .iter()
            .filter(|d| d.pinned)
            .filter_map(|d| d.path.clone())
            .collect();
        self.active = active;
        for doc in docs {
            if let Some(path) = doc.path.clone() {
                let (marks, folds) = doc.view_state();
                self.remember_view(path, marks, folds);
            }
        }
    }

    pub fn apply_editing(&self) {
        crate::text::complete::set_custom(&self.dictionaries);
        crate::text::document::set_indent(self.edit.unit());
    }

    pub fn take_session(&mut self) -> Session {
        let restore = self.restore;
        let open = std::mem::take(&mut self.open)
            .into_iter()
            .filter(|(_, path)| restore && path.is_file())
            .collect();
        (open, std::mem::take(&mut self.pinned), self.active)
    }

    pub fn end_session(&mut self) {
        self.keep_session = false;
    }

    pub fn switch_plugin(&mut self, id: String, on: bool) -> Vec<String> {
        self.plugins_off.retain(|x| *x != id);
        if !on {
            self.plugins_off.push(id);
        }
        self.plugins_off.clone()
    }
}

pub fn parse_color(text: &str) -> Option<[u8; 3]> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    if let Some(body) = lower
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<u8> = body
            .split([',', ' '])
            .filter(|p| !p.is_empty())
            .map(|p| p.parse::<u8>())
            .collect::<Result<_, _>>()
            .ok()?;
        return <[u8; 3]>::try_from(parts).ok();
    }
    let hex = lower.strip_prefix('#').unwrap_or(&lower);
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = |s: &str| u8::from_str_radix(s, 16).ok();
    match hex.len() {
        3 => {
            let mut out = [0; 3];
            for (i, c) in hex.chars().enumerate() {
                out[i] = value(&format!("{c}{c}"))?;
            }
            Some(out)
        }
        6 => Some([value(&hex[0..2])?, value(&hex[2..4])?, value(&hex[4..6])?]),
        _ => None,
    }
}

fn color_field(ui: &mut Ui, key: &str, color: &mut [u8; 3]) -> bool {
    let mut changed = ui.color_edit_button_srgb(color).changed();
    let id = ui.scope_id().with(("tror_hex", key));
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2]));
    let field = ui
        .add(
            egui::TextEdit::singleline(&mut text)
                .desired_width(92.0)
                .font(egui::TextStyle::Monospace),
        )
        .on_hover_text(tr!("#rrggbb, #rgb или rgb(r, g, b)"));
    if field.changed()
        && let Some(parsed) = parse_color(&text)
    {
        *color = parsed;
        changed = true;
    }
    if field.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    changed
}

fn heading(ui: &mut Ui, pal: &Palette, text: &str, hint: &str) {
    ui.add_space(18.0);
    ui.label(
        RichText::new(text)
            .family(theme::medium())
            .size(crate::widgets::TITLE),
    );
    if !hint.is_empty() {
        ui.label(RichText::new(hint).small().color(pal.faint));
    }
    ui.add_space(6.0);
}

fn font_row(ui: &mut Ui, pal: &Palette, label: &str, builtin: &str, font: &mut Option<PathBuf>) {
    ui.label(label);
    ui.horizontal(|ui| {
        let name = font
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tf!("{builtin} (встроенный)", "{builtin} (built-in)"));
        ui.label(RichText::new(name).color(pal.subtext));
        if ui
            .add(Button::new(tr!("Выбрать файл…")))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter(tr!("Шрифты"), &["ttf", "otf", "ttc"])
                .pick_file()
        {
            *font = Some(path);
        }
        if font.is_some() && ui.button(tr!("Сбросить")).clicked() {
            *font = None;
        }
    });
    ui.end_row();
}

pub struct KeysEdit<'a> {
    pub custom: &'a mut BTreeMap<String, String>,
    pub capturing: &'a mut Option<usize>,
}

const SECTIONS: [&str; 9] = [
    "Тема и цвета",
    "Шрифты и размеры",
    "Подсветка кода",
    "Редактор",
    "Общие",
    "Файлы и хосты",
    "Консоль и журнал",
    "База данных",
    "Горячие клавиши",
];

const KEYWORDS: [&str; 9] = [
    "тема режим тёмная светлая акцент цвета интерфейса цветовая схема фон кнопки поля наведение",
    "шрифт интерфейса кода размер текста межстрочный интервал масштаб окна скругление углов оформление экспорт импорт сбросить",
    "подсветка кода синтаксис схема цвета ключевые слова строки комментарии",
    "редактор перенос строк номера строк подсветка строки курсор мигающий парная скобка пробелы табуляция отступы ширина tab автодополнение подсказки параметров",
    "общие язык интерфейса english русский language вкладки сеанс восстановление закреплённые сохранение при выходе обновления панели",
    "файлы хосты структура проект дерево список колонки размер дата пароли подключений хранить пароли",
    "консоль строк истории сеанс журнал цвета журнала html twig",
    "база данных строк результата sql запрос",
    "горячие клавиши сочетание клавиш shortcut",
];

fn matches_query(index: usize, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || tr!(SECTIONS[index]).to_lowercase().contains(&query)
        || query.split_whitespace().all(|word| {
            let count = word.chars().count();
            let stem: String = word.chars().take(if count > 4 { count - 1 } else { count }).collect();
            KEYWORDS[index].contains(&stem) || tr!(KEYWORDS[index]).contains(&stem)
        })
}

impl Settings {
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        capturing: &mut Option<usize>,
    ) -> Option<String> {
        let mut note = None;
        let ctx = ui.ctx().clone();
        self.section = self.section.min(SECTIONS.len() - 1);
        let query_id = egui::Id::unique("tror_prefs_query");
        let mut query: String = ctx.data_mut(|d| d.get_temp(query_id)).unwrap_or_default();
        let shown: Vec<usize> = (0..SECTIONS.len())
            .filter(|i| matches_query(*i, &query))
            .collect();
        if !shown.is_empty() && !shown.contains(&self.section) {
            self.section = shown[0];
        }
        let wide = ui.available_width() >= 560.0;
        let mut page = |ui: &mut Ui, this: &mut Settings| {
            ScrollArea::vertical()
                .id_salt(("tror_prefs", this.section))
                .auto_shrink(false)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(22, 4))
                        .show(ui, |ui| {
                            ui.set_max_width(ui.available_width().min(680.0));
                            match this.section {
                                0..=2 => body(
                                    ui,
                                    pal,
                                    this.section,
                                    &mut this.look,
                                    &ctx,
                                    &mut note,
                                ),
                                3 => this.editor_section(ui, pal),
                                4 => this.tabs_section(ui, pal),
                                5 => this.files_section(ui, pal),
                                6 => {
                                    this.console_section(ui, pal);
                                    log_section(ui, pal, &mut this.look);
                                }
                                7 => this.db_section(ui, pal),
                                _ => keys_section(
                                    ui,
                                    pal,
                                    KeysEdit {
                                        custom: &mut this.keys,
                                        capturing,
                                    },
                                    &mut note,
                                ),
                            }
                            ui.add_space(24.0);
                        });
                });
        };
        if wide {
            ui.horizontal_top(|ui| {
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(190.0, ui.available_height()),
                    egui::Layout::top_down_justified(egui::Align::Min),
                    |ui| {
                        ui.add_space(14.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut query)
                                .hint_text(tr!("Поиск настроек"))
                                .margin(egui::Margin::symmetric(8, 5)),
                        );
                        ui.add_space(8.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                        for &index in &shown {
                            let on = self.section == index;
                            let text = RichText::new(tr!(SECTIONS[index]))
                                .color(if on { pal.text } else { pal.subtext });
                            let mut button = Button::new(text).frame_when_inactive(on);
                            if on {
                                button = button.fill(pal.surface);
                            }
                            if ui.add(button).clicked() {
                                self.section = index;
                            }
                        }
                        if shown.is_empty() {
                            ui.label(RichText::new(tr!("Ничего не найдено")).color(pal.subtext));
                        }
                    },
                );
                ui.vertical(|ui| page(ui, self));
            });
        } else {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(22.0);
                ComboBox::from_id_salt("tror_prefs_section")
                    .width(220.0)
                    .selected_text(tr!(SECTIONS[self.section]))
                    .show_ui(ui, |ui| {
                        for &index in &shown {
                            ui.selectable_value(&mut self.section, index, tr!(SECTIONS[index]));
                        }
                    });
                ui.add(
                    egui::TextEdit::singleline(&mut query)
                        .hint_text(tr!("Поиск настроек"))
                        .desired_width(180.0),
                );
            });
            page(ui, self);
        }
        ctx.data_mut(|d| d.insert_temp(query_id, query));
        note
    }

    fn editor_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, tr!("Редактор"), "");
        toggle_row(
            ui,
            pal,
            &mut self.wrap,
            tr!("Переносить длинные строки (Alt+Z)"),
            "",
        );
        toggle_row(ui, pal, &mut self.edit.line_numbers, tr!("Номера строк"), "");
        toggle_row(
            ui,
            pal,
            &mut self.edit.current_line,
            tr!("Подсвечивать строку с курсором"),
            "",
        );
        toggle_row(
            ui,
            pal,
            &mut self.edit.blink,
            tr!("Мигающий курсор"),
            tr!("Без мигания окно в покое не перерисовывается совсем."),
        );
        toggle_row(
            ui,
            pal,
            &mut self.edit.brackets,
            tr!("Подсвечивать парную скобку"),
            "",
        );
        toggle_row(
            ui,
            pal,
            &mut self.edit.whitespace,
            tr!("Показывать пробелы и табуляции"),
            tr!("Пробел — точка, табуляция — стрелка."),
        );
        heading(ui, pal, tr!("Отступы"), "");
        ui.horizontal(|ui| {
            ui.label(tr!("Ширина табуляции, в пробелах"));
            let mut value = self.look.tab_width as f32;
            if crate::widgets::stepper(ui, pal, "tab_width", &mut value, (1.0, 16.0), 1.0, "") {
                self.look.tab_width = value as u8;
            }
        });
        ui.add_space(4.0);
        toggle_row(
            ui,
            pal,
            &mut self.edit.spaces,
            tr!("Клавиша Tab вставляет пробелы"),
            tr!("Иначе вставляется символ табуляции."),
        );
        if self.edit.spaces {
            ui.horizontal(|ui| {
                ui.label(tr!("Пробелов в отступе"));
                let mut value = self.edit.indent as f32;
                if crate::widgets::stepper(ui, pal, "indent", &mut value, (1.0, 8.0), 1.0, "") {
                    self.edit.indent = value as u8;
                }
            });
        }
        heading(ui, pal, tr!("Подсказки"), "");
        toggle_row(
            ui,
            pal,
            &mut self.edit.suggest,
            tr!("Автодополнение при наборе"),
            "",
        );
        toggle_row(
            ui,
            pal,
            &mut self.edit.hints,
            tr!("Подсказка параметров функции"),
            tr!("Появляется после открывающей скобки."),
        );
        dictionaries_section(ui, pal, &mut self.dictionaries);
    }

    fn tabs_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, "Язык интерфейса · Interface language", "");
        let options = [("", tr!("Как в системе")), ("ru", "Русский"), ("en", "English")];
        let current = options
            .iter()
            .find(|(code, _)| *code == self.language)
            .map_or(options[0].1, |(_, label)| *label);
        ComboBox::from_id_salt("tror_language")
            .width(220.0)
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (code, label) in options {
                    if ui.selectable_label(self.language == code, label).clicked() {
                        self.language = code.to_owned();
                        crate::i18n::set_english(match code {
                            "ru" => false,
                            "en" => true,
                            _ => crate::i18n::system_english(),
                        });
                    }
                }
            });
        ui.label(
            RichText::new(tr!("Меню, окна и сообщения переключаются сразу; заголовки уже открытых окон — после перезапуска."))
                .small()
                .color(pal.faint),
        );
        heading(ui, pal, tr!("Вкладки"), "");
        toggle_row(
            ui,
            pal,
            &mut self.restore,
            tr!("Открывать при запуске файлы прошлого сеанса"),
            tr!("Закреплённые вкладки и их порядок тоже восстанавливаются."),
        );
        toggle_row(
            ui,
            pal,
            &mut self.autosave,
            tr!("Сохранять несохранённые правки для восстановления после сбоя"),
            tr!("Раз в 10 секунд, в служебную папку программы. Сами файлы при этом не перезаписываются."),
        );
        toggle_row(
            ui,
            pal,
            &mut self.keep_session,
            tr!("Не спрашивать о сохранении при выходе — запоминать правки"),
            tr!("Несохранённые изменения всех вкладок сохраняются при закрытии программы и открываются при следующем запуске. Сами файлы не перезаписываются."),
        );
        toggle_row(
            ui,
            pal,
            &mut self.updates,
            tr!("Проверять обновления при запуске"),
            &tf!(
                "Один запрос к github.com о последнем выпуске. Ничего не скачивается без вашего согласия. Установлена версия {}.",
                "One request to github.com about the latest release. Nothing is downloaded without your consent. Installed version: {}.",
                env!("CARGO_PKG_VERSION")
            ),
        );
        toggle_row(
            ui,
            pal,
            &mut self.mcp,
            tr!("Подключение ИИ-агентов (MCP)"),
            tr!("Claude Code, Cursor и другие агенты смогут читать открытые файлы и проект. Правки, серверы, базы, команды и изменения в Git — только после вашего подтверждения. Как подключить: Инструменты → Подключение ИИ-агентов…"),
        );
        ui.label(
            RichText::new(
                tr!("Вкладку можно перетащить по панели вкладок — соседние сразу расступаются. \
                 Закреплённые вкладки стоят в начале и меняются местами только между собой. \
                 Закрепить, покрасить или вынести вкладку в новую область можно из её меню по правому щелчку."),
            )
            .small()
            .color(pal.faint),
        );
        heading(
            ui,
            pal,
            tr!("Панели"),
            tr!("Любую панель можно перетащить за заголовок: к краю окна или другой панели — она прилипнет и разделит место, \
             на заголовок — станет соседней вкладкой, в сторону — превратится в отдельное окно. Расположение запоминается."),
        );
    }

    fn console_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(
            ui,
            pal,
            tr!("Консоль"),
            tr!("Цветовая схема и шрифт задаются в профиле подключения и в меню сеанса «⋯ → Оформление сеанса»."),
        );
        ui.horizontal(|ui| {
            ui.label(tr!("Строк истории в сеансе"));
            let mut value = self.scrollback as f32;
            if crate::widgets::stepper(
                ui,
                pal,
                "scrollback",
                &mut value,
                (500.0, 100_000.0),
                500.0,
                "",
            ) {
                self.scrollback = value as u32;
            }
        });
        ui.label(
            RichText::new(tr!("Действует для сеансов, открытых после изменения."))
                .small()
                .color(pal.faint),
        );
    }

    fn db_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(
            ui,
            pal,
            tr!("База данных"),
            tr!("Сколько строк результата запроса загружать в таблицу. Чем больше, тем больше памяти."),
        );
        ui.horizontal(|ui| {
            ui.label(tr!("Строк результата"));
            let mut value = self.db_rows as f32;
            if crate::widgets::stepper(
                ui,
                pal,
                "db_rows",
                &mut value,
                (100.0, 100_000.0),
                100.0,
                "",
            ) {
                self.db_rows = value as u32;
            }
        });
    }

    fn files_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(
            ui,
            pal,
            tr!("Структура файлов"),
            tr!("Как показывать папки: деревом с раскрывающимися папками или списком одной папки, как в обычном файловом менеджере."),
        );
        egui::Grid::new("tror_prefs_files")
            .num_columns(2)
            .spacing([22.0, 8.0])
            .show(ui, |ui| {
                for (label, value) in [
                    (tr!("Папка проекта"), &mut self.project_tree),
                    (tr!("Удалённые хосты"), &mut self.remote_tree),
                ] {
                    ui.label(label);
                    ui.horizontal(|ui| {
                        for (tree, text) in [(true, tr!("Дерево")), (false, tr!("Список"))] {
                            let mut button = Button::new(text);
                            if *value == tree {
                                button = button.fill(pal.selection);
                            }
                            if ui.add(button).clicked() {
                                *value = tree;
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        heading(
            ui,
            pal,
            tr!("Колонки"),
            tr!("Ширину колонки меняют перетаскиванием границы в заголовке списка; двойной щелчок по границе возвращает исходную. Колонки удалённых хостов включаются в меню панели (кнопка с тремя точками)."),
        );
        toggle_row(
            ui,
            pal,
            &mut self.project_size,
            tr!("Проект: показывать размер"),
            "",
        );
        toggle_row(
            ui,
            pal,
            &mut self.project_date,
            tr!("Проект: показывать дату изменения"),
            "",
        );
        if self.columns != crate::widgets::COLUMN_DEFAULTS
            && ui
                .add(Button::new(tr!("Сбросить ширину колонок")))
                .clicked()
        {
            self.columns = crate::widgets::COLUMN_DEFAULTS;
            crate::widgets::set_columns(self.columns);
        }
        heading(
            ui,
            pal,
            tr!("Пароли подключений"),
            tr!("Пароли хостов, консоли и баз хранятся в системном хранилище: Диспетчер учётных данных Windows, Связка ключей macOS, Secret Service в Linux. В файле настроек остаются только адреса и имена."),
        );
        let mut in_file = self.passwords_in_file;
        toggle_row(
            ui,
            pal,
            &mut in_file,
            tr!("Хранить пароли в файле настроек"),
            tr!("Для переносной версии на флешке. Пароли в файле замаскированы, но не зашифрованы."),
        );
        if in_file != self.passwords_in_file {
            let path = eframe::storage_dir("Tror").map(|dir| dir.join("connections.json"));
            match crate::remote::Store::switch_vault(path, in_file) {
                Ok(()) => self.passwords_in_file = in_file,
                Err(e) => {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("tror_vault_note"), e));
                }
            }
        }
        let problem = ui
            .ctx()
            .data(|d| d.get_temp::<String>(egui::Id::unique("tror_vault_note")))
            .or_else(|| (!self.passwords_in_file).then(crate::remote::vault::last_error).flatten());
        if let Some(problem) = problem {
            ui.label(
                RichText::new(tf!("Системное хранилище недоступно, пароли остаются в файле: {problem}", "The system store is not available, passwords stay in the file: {problem}"
                ))
                .small()
                .color(pal.warn),
            );
        }
    }
}

fn toggle_row(ui: &mut Ui, pal: &Palette, value: &mut bool, label: &str, hint: &str) {
    ui.checkbox(value, label);
    if !hint.is_empty() {
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 26,
                ..Default::default()
            })
            .show(ui, |ui| {
                ui.label(RichText::new(hint).small().color(pal.faint));
            });
    }
    ui.add_space(4.0);
}

fn log_section(ui: &mut Ui, pal: &Palette, look: &mut Look) {
    let mode = if look.dark {
        tr!("тёмной")
    } else {
        tr!("светлой")
    };
    heading(
        ui,
        pal,
        tr!("Цвета журнала"),
        &tf!("Подсветка строк в журнале обмена с сервером. Для {mode} темы.", "Highlighting of lines in the server exchange log. For the {mode} theme."),
    );
    let current = look.log_colors();
    let colors = if look.dark {
        &mut look.log_dark
    } else {
        &mut look.log_light
    };
    egui::Grid::new("tror_prefs_log")
        .num_columns(2)
        .spacing([22.0, 7.0])
        .show(ui, |ui| {
            for (index, (key, label, _, _)) in LOG_PARTS.iter().enumerate() {
                ui.label(tr!(*label));
                ui.horizontal(|ui| {
                    let c = current[index];
                    let mut value = [c.r(), c.g(), c.b()];
                    if color_field(ui, &format!("log:{key}"), &mut value) {
                        colors.insert((*key).to_owned(), value);
                    }
                    if colors.contains_key(*key)
                        && ui.button("↺").on_hover_text(tr!("Цвет по умолчанию")).clicked()
                    {
                        colors.remove(*key);
                    }
                });
                ui.end_row();
            }
        });
}

const DICTIONARY_LANGS: [(&str, &str); 8] = [
    ("all", "Все языки"),
    ("php", "PHP"),
    ("js", "JavaScript"),
    ("css", "CSS"),
    ("html", "HTML и Twig"),
    ("python", "Python"),
    ("rust", "Rust"),
    ("sql", "SQL"),
];

fn dictionaries_section(ui: &mut Ui, pal: &Palette, dictionaries: &mut BTreeMap<String, String>) {
    heading(
        ui,
        pal,
        tr!("Словари подсказок"),
        tr!("Свои слова для автодополнения — по одному в строке. Строка вида «имя(параметры)» добавляет и сигнатуру: она появится в подсказке, когда вы наберёте «имя(». После сигнатуры через « — » можно дописать описание."),
    );
    let id = ui.scope_id().with("tror_dict_lang");
    let mut lang: String = ui
        .data(|d| d.get_temp(id))
        .unwrap_or_else(|| "php".to_owned());
    ui.horizontal(|ui| {
        ui.label(tr!("Язык"));
        ComboBox::from_id_salt("tror_dict_combo")
            .width(180.0)
            .selected_text(
                DICTIONARY_LANGS
                    .iter()
                    .find(|(key, _)| *key == lang)
                    .map_or("", |(_, label)| tr!(*label)),
            )
            .show_ui(ui, |ui| {
                for (key, label) in DICTIONARY_LANGS {
                    let label = tr!(label);
                    let count = dictionaries
                        .get(key)
                        .map_or(0, |t| t.lines().filter(|l| !l.trim().is_empty()).count());
                    let text = if count > 0 {
                        format!("{label} ({count})")
                    } else {
                        label.to_owned()
                    };
                    ui.selectable_value(&mut lang, key.to_owned(), text);
                }
            });
    });
    ui.data_mut(|d| d.insert_temp(id, lang.clone()));
    let text = dictionaries.entry(lang.clone()).or_default();
    ui.add(
        egui::TextEdit::multiline(text)
            .font(egui::TextStyle::Monospace)
            .desired_rows(6)
            .desired_width(f32::INFINITY)
            .hint_text(tr!("CIBlockElement::GetList($arOrder, $arFilter, $arGroupBy, $arNavStartParams, $arSelectFields) — элементы инфоблока\nLocalRedirect($url)\nmyHelper")),
    );
    if dictionaries.get(&lang).is_some_and(|t| t.is_empty()) {
        dictionaries.remove(&lang);
    }
}

fn keys_section(ui: &mut Ui, pal: &Palette, keys: KeysEdit, note: &mut Option<String>) {
        heading(
        ui,
        pal,
        tr!("Горячие клавиши"),
        tr!("Нажмите на сочетание и введите новое. Esc — отмена. Подходят сочетания с Ctrl или Alt и клавиши F1–F12."),
    );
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
                    *note = Some(tf!("{text}: нужно сочетание с Ctrl или Alt либо F1–F12", "{text}: a shortcut with Ctrl or Alt or F1–F12 is needed"
                    ));
                } else if let Some(other) = taken {
                    *note = Some(tf!("{text} уже занято: {}", "{text} is already taken: {}", tr!(COMMANDS[other].1)));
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

fn body(
    ui: &mut Ui,
    pal: &Palette,
    section: usize,
    look: &mut Look,
    ctx: &egui::Context,
    note: &mut Option<String>,
) {
    let dark = look.dark;
    let mode = if dark {
        tr!("тёмной")
    } else {
        tr!("светлой")
    };

    if section == 0 {
        heading(ui, pal, tr!("Тема"), "");
        egui::Grid::new("tror_prefs_theme")
            .num_columns(2)
            .spacing([22.0, 10.0])
            .show(ui, |ui| {
                ui.label(tr!("Режим"));
                ui.horizontal(|ui| {
                    for (value, label) in [(true, tr!("Тёмная")), (false, tr!("Светлая"))] {
                        let mut button = Button::new(label);
                        if look.dark == value {
                            button = button.fill(pal.selection);
                        }
                        if ui.add(button).clicked() {
                            look.dark = value;
                        }
                    }
                });
                ui.end_row();
                ui.label(tr!("Готовые акценты"));
                ui.horizontal(|ui| {
                    for (i, (name, on_dark, on_light)) in theme::ACCENTS.iter().enumerate() {
                        let hex = if dark { *on_dark } else { *on_light };
                        let color =
                            Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(26.0, 26.0), Sense::click());
                        ui.painter().circle_filled(rect.center(), 9.0, color);
                        let colors = if dark {
                            &mut look.colors_dark
                        } else {
                            &mut look.colors_light
                        };
                        if look.accent == i && !colors.contains_key("accent") {
                            ui.painter().circle_stroke(
                                rect.center(),
                                12.0,
                                Stroke::new(1.5, pal.text),
                            );
                        }
                        if response.on_hover_text(tr!(*name)).clicked() {
                            look.accent = i;
                            colors.remove("accent");
                        }
                    }
                });
                ui.end_row();
                ui.label(tr!("Цвета по умолчанию"));
                let base = Look {
                    dark: look.dark,
                    ..Look::default()
                };
                let custom = look.accent != base.accent
                    || look.colors_dark != base.colors_dark
                    || look.colors_light != base.colors_light
                    || look.syntax_dark != base.syntax_dark
                    || look.syntax_light != base.syntax_light
                    || look.code_dark != base.code_dark
                    || look.code_light != base.code_light
                    || look.log_dark != base.log_dark
                    || look.log_light != base.log_light;
                if ui
                    .add_enabled(custom, Button::new(tr!("Сбросить цветовую схему")))
                    .on_hover_text(tr!("Акцент, цвета интерфейса, подсветка кода и журнал — как после установки, для обеих тем"))
                    .clicked()
                {
                    look.accent = base.accent;
                    look.colors_dark = base.colors_dark;
                    look.colors_light = base.colors_light;
                    look.syntax_dark = base.syntax_dark;
                    look.syntax_light = base.syntax_light;
                    look.code_dark = base.code_dark;
                    look.code_light = base.code_light;
                    look.log_dark = base.log_dark;
                    look.log_light = base.log_light;
                }
                ui.end_row();
            });

        heading(
            ui,
            pal,
            tr!("Цвета интерфейса"),
            &tf!("Настраиваются отдельно для {mode} темы. Цвет можно выбрать в палитре или ввести: #rrggbb, #rgb, rgb(r, g, b).", "Set separately for the {mode} theme. Pick a color in the palette or type it: #rrggbb, #rgb, rgb(r, g, b)."
            ),
        );
        let mut current = *pal;
        let colors = if dark {
            &mut look.colors_dark
        } else {
            &mut look.colors_light
        };
        egui::Grid::new("tror_prefs_colors")
            .num_columns(2)
            .spacing([22.0, 7.0])
            .show(ui, |ui| {
                for (index, (key, label)) in PARTS.iter().enumerate() {
                    ui.label(tr!(*label));
                    ui.horizontal(|ui| {
                        let c = *current.part(index);
                        let mut value = [c.r(), c.g(), c.b()];
                        if color_field(ui, key, &mut value) {
                            colors.insert((*key).to_owned(), value);
                        }
                        if colors.contains_key(*key)
                            && ui.button("↺").on_hover_text(tr!("Вернуть цвет темы")).clicked()
                        {
                            colors.remove(*key);
                        }
                    });
                    ui.end_row();
                }
            });
        if !colors.is_empty() && ui.button(tr!("Сбросить все цвета интерфейса")).clicked()
        {
            colors.clear();
        }
    }
    if section == 2 {
        heading(
            ui,
            pal,
            tr!("Подсветка кода"),
            &tf!("Схема и собственные цвета для {mode} темы.", "Scheme and custom colors for the {mode} theme."),
        );
        let (scheme, code) = if dark {
            (&mut look.syntax_dark, &mut look.code_dark)
        } else {
            (&mut look.syntax_light, &mut look.code_light)
        };
        egui::Grid::new("tror_prefs_code")
            .num_columns(2)
            .spacing([22.0, 7.0])
            .show(ui, |ui| {
                ui.label(tr!("Цветовая схема"));
                ui.horizontal(|ui| {
                    ComboBox::from_id_salt("tror_prefs_scheme")
                        .width(240.0)
                        .selected_text(scheme.as_str())
                        .show_ui(ui, |ui| {
                            for name in highlight::theme_names() {
                                ui.selectable_value(scheme, name.to_owned(), name);
                            }
                        });
                    let default = if dark {
                        highlight::DEFAULT_DARK
                    } else {
                        highlight::DEFAULT_LIGHT
                    };
                    let custom = scheme.as_str() != default || !code.is_empty();
                    if ui
                        .add_enabled(custom, Button::new(tr!("Сбросить")))
                        .on_hover_text(tf!("Схема «{default}» без собственных цветов, только для {mode} темы", "Scheme \"{default}\" without custom colors, for the {mode} theme only"
                        ))
                        .clicked()
                    {
                        *scheme = default.to_owned();
                        code.clear();
                    }
                });
                ui.end_row();
                for (key, label) in SYNTAX_PARTS {
                    ui.label(tr!(label));
                    ui.horizontal(|ui| match code.get(key).copied() {
                        Some(mut value) => {
                            if color_field(ui, &format!("code:{key}"), &mut value) {
                                code.insert(key.to_owned(), value);
                            }
                            if ui.button("↺").on_hover_text(tr!("Как в схеме")).clicked() {
                                code.remove(key);
                            }
                        }
                        None => {
                            ui.label(RichText::new(tr!("как в схеме")).color(pal.faint));
                            if ui.button(tr!("Задать цвет")).clicked() {
                                code.insert(
                                    key.to_owned(),
                                    [pal.text.r(), pal.text.g(), pal.text.b()],
                                );
                            }
                        }
                    });
                    ui.end_row();
                }
            });
    }
    if section == 1 {
        heading(
            ui,
            pal,
            tr!("Шрифты и размеры"),
            tr!("Подойдёт любой файл TTF или OTF. Для кода лучше моноширинный шрифт."),
        );
        egui::Grid::new("tror_prefs_fonts")
            .num_columns(2)
            .spacing([22.0, 10.0])
            .show(ui, |ui| {
                font_row(ui, pal, tr!("Шрифт интерфейса"), "Inter", &mut look.ui_font);
                font_row(ui, pal, tr!("Шрифт кода"), "JetBrains Mono", &mut look.code_font);
                ui.label(tr!("Размер текста интерфейса"));
                crate::widgets::stepper(
                    ui,
                    pal,
                    "ui_size",
                    &mut look.ui_size,
                    (11.0, 18.0),
                    0.5,
                    "px",
                );
                ui.end_row();
                ui.label(tr!("Размер шрифта кода"));
                crate::widgets::stepper(
                    ui,
                    pal,
                    "font_size",
                    &mut look.font_size,
                    (9.0, 28.0),
                    1.0,
                    "px",
                );
                ui.end_row();
                ui.label(tr!("Межстрочный интервал"));
                crate::widgets::stepper(
                    ui,
                    pal,
                    "line_spacing",
                    &mut look.line_spacing,
                    (1.1, 2.2),
                    0.05,
                    "",
                );
                ui.end_row();
                ui.label(tr!("Масштаб всего окна"));
                let mut zoom = ctx.zoom_factor();
                if crate::widgets::stepper(ui, pal, "zoom", &mut zoom, (0.7, 2.0), 0.05, "") {
                    ctx.set_zoom_factor(zoom);
                }
                ui.end_row();
                ui.label(tr!("Скругление углов"));
                let mut radius = look.radius as f32;
                if crate::widgets::stepper(ui, pal, "radius", &mut radius, (0.0, 14.0), 1.0, "px") {
                    look.radius = radius as u8;
                }
                ui.end_row();
            });
    }
    if section == 0 {
        heading(ui, pal, tr!("Оформление целиком"), "");
        ui.horizontal(|ui| {
            if ui
                .add(Button::new(tr!("Экспорт в файл…")))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_file_name("tror-theme.json")
                    .save_file()
            {
                let result = serde_json::to_string_pretty(look)
                    .map_err(|e| e.to_string())
                    .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()));
                *note = Some(match result {
                    Ok(()) => tf!("Оформление сохранено: {}", "Appearance saved: {}", path.display()),
                    Err(e) => tf!("Не удалось сохранить оформление: {e}", "Could not save the appearance: {e}"),
                });
            }
            if ui
                .add(Button::new(tr!("Импорт из файла…")))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter(tr!("Оформление TrorPad"), &["json"])
                    .pick_file()
            {
                let loaded = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|text| {
                        serde_json::from_str::<Look>(&text).map_err(|e| e.to_string())
                    });
                *note = Some(match loaded {
                    Ok(mut loaded) => {
                        loaded.clamp();
                        *look = loaded;
                        tr!("Оформление загружено").to_owned()
                    }
                    Err(e) => tf!("Не удалось прочитать оформление: {e}", "Could not read the appearance: {e}"),
                });
            }
            if ui
                .add(Button::new(tr!("Сбросить всё оформление")))
                .clicked()
            {
                *look = Look {
                    dark: look.dark,
                    ..Look::default()
                };
                ctx.set_zoom_factor(1.0);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_parse_from_hex_and_rgb() {
        assert_eq!(parse_color("#8ea6ff"), Some([0x8e, 0xa6, 0xff]));
        assert_eq!(parse_color("8EA6FF"), Some([0x8e, 0xa6, 0xff]));
        assert_eq!(parse_color("#fa0"), Some([0xff, 0xaa, 0x00]));
        assert_eq!(parse_color("rgb(12, 200,7)"), Some([12, 200, 7]));
        assert_eq!(parse_color("RGB(1 2 3)"), Some([1, 2, 3]));
        assert_eq!(parse_color("rgb(1,2)"), None);
        assert_eq!(parse_color("rgb(1,2,300)"), None);
        assert_eq!(parse_color("#12"), None);
        assert_eq!(parse_color("#ggg"), None);
        assert_eq!(parse_color("#ёёё"), None);
    }

    #[test]
    fn overrides_change_palette_and_look_roundtrips() {
        let mut look = Look::default();
        let before = look.palette();
        look.colors_dark.insert("base".into(), [1, 2, 3]);
        look.colors_dark.insert("accent".into(), [9, 8, 7]);
        look.colors_light.insert("base".into(), [200, 200, 200]);
        let after = look.palette();
        assert_eq!(after.base, Color32::from_rgb(1, 2, 3));
        assert_eq!(after.accent, Color32::from_rgb(9, 8, 7));
        assert_eq!(after.text, before.text);
        look.dark = false;
        assert_eq!(look.palette().base, Color32::from_rgb(200, 200, 200));
        let text = serde_json::to_string(&look).unwrap();
        assert!(serde_json::from_str::<Look>(&text).unwrap() == look);
    }

    #[test]
    fn old_flat_settings_are_migrated() {
        let old = r#"(dark:false,accent:3,font_size:17.0,line_spacing:1.8,wrap:true,remote_panel:true,terminal_panel:false,recent:["/tmp/r.css"],session:["/tmp/a.php","/tmp/b.js"],active:1)"#;
        let mut settings: Settings = ron::from_str(old).unwrap();
        settings.migrate();
        assert!(!settings.look.dark && settings.wrap);
        assert_eq!(settings.look.accent, 3);
        assert_eq!(settings.look.font_size, 17.0);
        assert_eq!(settings.look.line_spacing, 1.8);
        assert_eq!(settings.recent, [PathBuf::from("/tmp/r.css")]);
        assert_eq!(settings.open.len(), 2);
        assert_eq!(settings.open[1], (2, PathBuf::from("/tmp/b.js")));

        settings.look.dark = true;
        settings.look.colors_dark.insert("base".into(), [1, 2, 3]);
        settings.look.ui_font = Some(PathBuf::from("/fonts/My.ttf"));
        let saved = ron::ser::to_string(&settings).unwrap();
        let mut again: Settings = ron::from_str(&saved).unwrap();
        again.migrate();
        assert!(again.look == settings.look);
        assert_eq!(again.open, settings.open);

        let mut fresh = Settings::default();
        fresh.migrate();
        assert!(fresh.look == Look::default());
    }

    #[test]
    fn shortcuts_parse_format_and_override() {
        let s = parse_shortcut("Ctrl+Shift+S").unwrap();
        assert!(s.modifiers.command && s.modifiers.shift && !s.modifiers.alt);
        assert_eq!(s.logical_key, Key::S);
        assert_eq!(parse_shortcut(&format_shortcut(&s).replace('⌘', "Ctrl")), Some(s));
        assert_eq!(parse_shortcut("F8").unwrap().logical_key, Key::F8);
        assert_eq!(parse_shortcut("Ctrl+Comma").unwrap().logical_key, Key::Comma);
        assert_eq!(parse_shortcut(""), None);
        assert_eq!(parse_shortcut("Ctrl+"), None);
        assert_eq!(parse_shortcut("Ctrl+Nonsense"), None);
        assert!(usable_shortcut(&parse_shortcut("F5").unwrap()) && usable_shortcut(&parse_shortcut("Alt+Z").unwrap()));
        assert!(!usable_shortcut(&parse_shortcut("A").unwrap()) && !usable_shortcut(&parse_shortcut("Shift+A").unwrap()));

        for (id, _, default, _) in COMMANDS {
            assert!(default.is_empty() || parse_shortcut(default).is_some(), "{id}");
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
        let first = keys.bound()[0].1;
        assert!(first.modifiers.shift || first.modifiers.alt);
    }
}

pub const COMMANDS: [(&str, &str, &str, bool); 49] = [
    ("new", "Новый файл", "Ctrl+N", true),
    ("open", "Открыть файл", "Ctrl+O", true),
    ("open_folder", "Открыть папку", "Ctrl+Shift+O", true),
    ("save", "Сохранить", "Ctrl+S", true),
    ("save_as", "Сохранить как", "Ctrl+Shift+S", true),
    ("save_all", "Сохранить все", "", true),
    ("print", "Печать", "Ctrl+Alt+Shift+P", true),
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
    ("macro_record", "Запись макроса: начать или остановить", "Ctrl+Shift+R", true),
    ("macro_play", "Выполнить макрос", "Ctrl+Shift+P", true),
    ("wrap", "Перенос строк", "Alt+Z", false),
    ("visual", "Визуальный редактор", "Ctrl+Shift+E", false),
    ("theme", "Сменить тему", "", false),
    ("settings", "Настройки", "Ctrl+Comma", false),
    ("project", "Папка проекта", "F7", false),
    ("hosts", "Удалённые хосты", "F8", false),
    ("console", "Консоль", "F9", false),
    ("log", "Журнал", "", false),
    ("server_search", "Поиск на сервере", "", false),
    ("db", "База данных", "", false),
    ("compare", "Сравнить файлы", "", false),
    ("compare_server", "Сравнить с версией на сервере", "", false),
    ("preview", "Предпросмотр в браузере", "F12", false),
    ("help", "Справка TrorPad", "", false),
];

pub fn parse_shortcut(text: &str) -> Option<KeyboardShortcut> {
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

pub fn format_shortcut(shortcut: &KeyboardShortcut) -> String {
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

pub fn usable_shortcut(shortcut: &KeyboardShortcut) -> bool {
    let m = shortcut.modifiers;
    let plain = !(m.command || m.ctrl || m.mac_cmd || m.alt);
    let function =
        shortcut.logical_key.name().starts_with('F') && shortcut.logical_key.name().len() > 1;
    !plain || function
}

pub fn consume_shortcut(input: &mut egui::InputState, shortcut: &KeyboardShortcut) -> bool {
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

pub fn shortcut_weight(s: &KeyboardShortcut) -> u8 {
    let m = s.modifiers;
    m.shift as u8 + m.alt as u8 + (m.command || m.ctrl || m.mac_cmd) as u8
}

pub struct Keys {
    bound: Vec<(usize, KeyboardShortcut)>,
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

    pub fn bound(&self) -> &[(usize, KeyboardShortcut)] {
        &self.bound
    }

    pub fn label(&self, id: &str) -> String {
        self.bound
            .iter()
            .find(|(index, _)| COMMANDS[*index].0 == id)
            .map(|(_, shortcut)| format_shortcut(shortcut))
            .unwrap_or_default()
    }
}
