use std::collections::BTreeMap;
use std::path::PathBuf;

use eframe::egui::{
    self, Button, Color32, ComboBox, RichText, ScrollArea, Sense, Stroke, Ui,
};
use serde::{Deserialize, Serialize};

use egui_stack::DockState;

use crate::dock::{Pane, Preset};
use crate::text::editor::Edit;
use crate::text::highlight::{self, SYNTAX_PARTS};
use crate::theme::{self, PARTS, Palette};

use crate::system::keys::{Keys, KeysEdit, keys_section};

type Colors = BTreeMap<String, [u8; 3]>;

pub enum Flip {
    Theme,
    Wrap,
    Spaces,
}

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
    pub console_recent: Vec<String>,
    pub console_book: crate::console::CommandBook,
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
    pub layout: Preset,
    #[serde(skip)]
    layout_requested: bool,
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
    pub console_recent: Vec<String>,
    pub console_book: crate::console::CommandBook,
    pub tab_colors: BTreeMap<String, u8>,
    pub edit: Edit,
    pub search_transparency: f32,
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
    pub middle_close: bool,
    pub open_mode: u8,
    pub project_hidden: bool,
    pub trash: bool,
    pub diff_ignore_ws: bool,
    pub diff_context: u8,
    pub remote_hidden: bool,
    pub connect_timeout: u32,
    pub reconnect: bool,
    pub file_mode: String,
    pub dir_mode: String,
    pub backups: u32,
    pub copy_select: bool,
    pub confirm_paste: bool,
    pub term_theme: String,
    pub term_font: String,
    pub db_warn: bool,
    pub db_timeout: u32,
    pub null_text: String,
    pub plugin_updates: bool,
    pub git_path: String,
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
            layout: Preset::default(),
            layout_requested: false,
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
            console_recent: Vec::new(),
            console_book:Default::default(),
            tab_colors: BTreeMap::new(),
            edit: Edit::default(),
            search_transparency: SEARCH_TRANSPARENCY,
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
            middle_close: true,
            open_mode: 0,
            project_hidden: true,
            trash: true,
            diff_ignore_ws: false,
            diff_context: 3,
            remote_hidden: true,
            connect_timeout: 12,
            reconnect: true,
            file_mode: String::new(),
            dir_mode: String::new(),
            backups: 10,
            copy_select: false,
            confirm_paste: true,
            term_theme: String::new(),
            term_font: String::new(),
            db_warn: true,
            db_timeout: 0,
            null_text: "NULL".into(),
            plugin_updates: true,
            git_path: String::new(),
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

const SEARCH_TRANSPARENCY: f32 = 72.5;
const MAX_TRANSPARENCY: f32 = 90.0;

impl Settings {
    fn normalize_search_transparency(&mut self) {
        self.search_transparency = if self.search_transparency.is_finite() {
            self.search_transparency.clamp(0.0, MAX_TRANSPARENCY)
        } else {
            SEARCH_TRANSPARENCY
        };
    }

    fn migrate(&mut self) {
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
        self.normalize_search_transparency();
        self.scrollback = self.scrollback.clamp(500, 100_000);
        self.db_rows = self.db_rows.clamp(100, 100_000);
        self.connect_timeout = self.connect_timeout.clamp(3, 120);
        self.backups = self.backups.min(100);
        self.diff_context = self.diff_context.min(20);
        self.db_timeout = self.db_timeout.min(3600);
        self.edit.indent = self.edit.indent.clamp(1, 8);
    }

    pub fn startup(&mut self) -> Startup {
        self.migrate();
        crate::dock::set_homes(self.homes.clone());
        self.detached
            .retain(|p| !matches!(p, Pane::Preview | Pane::ServerSearch | Pane::FindFiles));
        Startup {
            plugins_off: self.plugins_off.clone(),
            panel_sizes: self.panel_sizes.clone(),
            projects: [self.project.clone(), self.project2.clone()],
            console_recent: self.console_recent.clone(),
            console_book:self.console_book.clone(),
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

    pub fn remember_console(&mut self,console:&crate::console::ConsolePanel) {
        console.remember_book(&mut self.console_book);
        let recent=console.recent();
        if self.console_recent != recent {
            self.console_recent = recent.to_vec();
        }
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

    pub fn default_dock(&self) -> DockState<Pane> {
        let mut dock = crate::dock::new();
        for pane in [Pane::Hosts, Pane::Console, Pane::Welcome] {
            self.show_attached(&mut dock, pane);
        }
        dock
    }

    pub fn show(&self, dock: &mut DockState<Pane>, pane: Pane) {
        crate::dock::show(dock, pane, self.layout);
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
            crate::dock::toggle(dock, pane, self.layout);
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

    pub fn flip(&mut self, what: Flip) {
        let value = match what {
            Flip::Theme => &mut self.look.dark,
            Flip::Wrap => &mut self.wrap,
            Flip::Spaces => &mut self.edit.whitespace,
        };
        *value = !*value;
    }

    pub fn zoom(&mut self, step: f32) -> f32 {
        self.look.font_size = if step == 0.0 {
            Look::default().font_size
        } else {
            (self.look.font_size + step).clamp(7.0, 48.0)
        };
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
        crate::text::indent::set_behavior(self.edit.smart_indent, self.edit.autoclose);
        crate::plugins::gate::set_git(&self.git_path);
        crate::remote::set_options(self.connect_timeout, self.reconnect, self.backups, &self.file_mode, &self.dir_mode);
    }

    pub fn indent_menu(&mut self, ui: &mut Ui, pal: &Palette) {
        let edit = &mut self.edit;
        let label = if edit.spaces {
            tf!("Пробелы: {}", "Spaces: {}", edit.indent)
        } else {
            tf!("Табы: {}", "Tabs: {}", edit.indent)
        };
        ui.menu_button(RichText::new(label).small().color(pal.subtext), |ui| {
            ui.weak(tr!("Отступ"));
            if ui.selectable_label(edit.spaces, tr!("Пробелами")).clicked() {
                edit.spaces = true;
            }
            if ui.selectable_label(!edit.spaces, tr!("Табуляцией")).clicked() {
                edit.spaces = false;
            }
            ui.separator();
            for width in [2u8, 4, 8] {
                if ui.selectable_label(edit.indent == width, tf!("Ширина {width}", "Width {width}")).clicked() {
                    edit.indent = width;
                }
            }
        });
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


thread_local! {
    static FIND: std::cell::RefCell<Find> = std::cell::RefCell::new(Find::default());
}

#[derive(Default)]
struct Find {
    words: Vec<String>,
    heading: Option<(String, String)>,
    hits: usize,
}

fn stems(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split_whitespace()
        .map(|word| {
            let count = word.chars().count();
            word.chars().take(if count > 4 { count - 1 } else { count }).collect()
        })
        .collect()
}

fn filtering() -> bool {
    FIND.with(|f| !f.borrow().words.is_empty())
}

fn shown(ui: &mut Ui, pal: &Palette, label: &str, hint: &str) -> bool {
    let pending = FIND.with(|f| {
        let mut find = f.borrow_mut();
        if find.words.is_empty() {
            return Some(None);
        }
        let text = format!("{} {}", label.to_lowercase(), hint.to_lowercase());
        if !find.words.iter().all(|w| text.contains(w.as_str())) {
            return None;
        }
        find.hits += 1;
        Some(find.heading.take())
    });
    match pending {
        None => false,
        Some(heading) => {
            if let Some((text, hint)) = heading {
                draw_heading(ui, pal, &text, &hint);
            }
            true
        }
    }
}

fn marked(ui: &Ui, pal: &Palette, label: &str) -> egui::WidgetText {
    let words = FIND.with(|f| f.borrow().words.clone());
    let lower: Vec<char> = label.chars().flat_map(char::to_lowercase).collect();
    let chars: Vec<char> = label.chars().collect();
    let mut hit = vec![false; chars.len()];
    if lower.len() == chars.len() {
        for word in &words {
            let needle: Vec<char> = word.chars().collect();
            if needle.is_empty() || needle.len() > lower.len() {
                continue;
            }
            if let Some(at) = (0..=lower.len() - needle.len()).find(|&i| lower[i..].starts_with(&needle)) {
                hit[at..at + needle.len()].iter_mut().for_each(|h| *h = true);
            }
        }
    }
    if !hit.contains(&true) {
        return label.into();
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    for (ch, on) in chars.iter().zip(&hit) {
        job.append(
            &ch.to_string(),
            0.0,
            egui::TextFormat {
                font_id: font.clone(),
                color: pal.text,
                background: if *on { pal.match_bg } else { Color32::TRANSPARENT },
                ..Default::default()
            },
        );
    }
    job.into()
}

fn grid_gate(ui: &mut Ui, pal: &Palette, labels: &[&str]) -> Vec<bool> {
    let (show, heading) = FIND.with(|f| {
        let mut find = f.borrow_mut();
        if find.words.is_empty() {
            return (vec![true; labels.len()], None);
        }
        let show: Vec<bool> = labels
            .iter()
            .map(|l| {
                let text = l.to_lowercase();
                find.words.iter().all(|w| text.contains(w.as_str()))
            })
            .collect();
        let count = show.iter().filter(|s| **s).count();
        find.hits += count;
        let heading = if count > 0 { find.heading.take() } else { None };
        (show, heading)
    });
    if let Some((text, hint)) = heading {
        draw_heading(ui, pal, &text, &hint);
    }
    show
}

fn heading(ui: &mut Ui, pal: &Palette, text: &str, hint: &str) {
    let stored = FIND.with(|f| {
        let mut find = f.borrow_mut();
        if find.words.is_empty() {
            return false;
        }
        find.heading = Some((text.to_owned(), hint.to_owned()));
        true
    });
    if !stored {
        draw_heading(ui, pal, text, hint);
    }
}

fn draw_heading(ui: &mut Ui, pal: &Palette, text: &str, hint: &str) {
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

const SECTIONS: [&str; 13] = [
    "Тема и цвета",
    "Шрифты и размеры",
    "Подсветка кода",
    "Редактор",
    "Вкладки и сеанс",
    "Проект",
    "Хосты",
    "Консоль и журнал",
    "База данных",
    "Сравнение файлов",
    "ИИ и плагины",
    "Обновления и язык",
    "Горячие клавиши",
];

const KEYWORDS: [&str; 13] = [
    "тема режим тёмная светлая акцент цвета интерфейса цветовая схема фон кнопки поля наведение",
    "шрифт интерфейса кода размер текста межстрочный интервал масштаб окна скругление углов оформление экспорт импорт сбросить",
    "подсветка кода синтаксис схема цвета ключевые слова строки комментарии",
    "",
    "",
    "",
    "",
    "консоль журнал цвета журнала",
    "",
    "",
    "",
    "язык interface language english русский",
    "горячие клавиши сочетание клавиш shortcut",
];

fn keyword_match(index: usize, words: &[String]) -> bool {
    let title = tr!(SECTIONS[index]).to_lowercase();
    !words.is_empty()
        && words.iter().all(|w| {
            title.contains(w.as_str()) || KEYWORDS[index].contains(w.as_str()) || tr!(KEYWORDS[index]).contains(w.as_str())
        })
}

fn row_label(ui: &mut Ui, pal: &Palette, label: &str) {
    ui.label(marked(ui, pal, label));
}

fn number_row(
    ui: &mut Ui,
    pal: &Palette,
    label: &str,
    hint: &str,
    value: &mut f32,
    range: (f32, f32),
    step: f32,
) -> bool {
    if !shown(ui, pal, label, hint) {
        return false;
    }
    let changed = ui
        .horizontal(|ui| {
            row_label(ui, pal, label);
            crate::widgets::stepper(ui, pal, label, value, range, step, "")
        })
        .inner;
    if !hint.is_empty() {
        ui.label(RichText::new(hint).small().color(pal.faint));
    }
    ui.add_space(4.0);
    changed
}

fn choice_row<T: PartialEq + Copy>(ui: &mut Ui, pal: &Palette, label: &str, hint: &str, value: &mut T, options: &[(T, &str)]) {
    if !shown(ui, pal, label, hint) {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        row_label(ui, pal, label);
        ui.add_space(6.0);
        for (option, text) in options {
            let mut button = Button::new(*text);
            if *value == *option {
                button = button.fill(pal.selection);
            }
            if ui.add(button).clicked() {
                *value = *option;
            }
        }
    });
    if !hint.is_empty() {
        ui.label(RichText::new(hint).small().color(pal.faint));
    }
    ui.add_space(4.0);
}

fn text_row(ui: &mut Ui, pal: &Palette, label: &str, hint: &str, value: &mut String, placeholder: &str) {
    if !shown(ui, pal, label, hint) {
        return;
    }
    ui.horizontal(|ui| {
        row_label(ui, pal, label);
        ui.add(egui::TextEdit::singleline(value).hint_text(placeholder).desired_width(200.0));
    });
    if !hint.is_empty() {
        ui.label(RichText::new(hint).small().color(pal.faint));
    }
    ui.add_space(4.0);
}

fn note_row(ui: &mut Ui, pal: &Palette, text: &str) {
    if !filtering() {
        ui.label(RichText::new(text).small().color(pal.faint));
    }
}

impl Settings {
    fn section(
        &mut self,
        index: usize,
        ui: &mut Ui,
        pal: &Palette,
        capturing: &mut Option<usize>,
        note: &mut Option<String>,
    ) {
        let ctx = ui.ctx().clone();
        match index {
            0..=2 => body(ui, pal, index, &mut self.look, &ctx, note),
            3 => self.editor_section(ui, pal),
            4 => self.tabs_section(ui, pal),
            5 => self.project_section(ui, pal),
            6 => self.hosts_section(ui, pal),
            7 => {
                self.console_section(ui, pal);
                log_section(ui, pal, &mut self.look);
            }
            8 => self.db_section(ui, pal),
            9 => self.diff_section(ui, pal),
            10 => self.agents_section(ui, pal),
            11 => self.updates_section(ui, pal),
            _ => {
                heading(
                    ui,
                    pal,
                    tr!("Горячие клавиши"),
                    tr!("Нажмите на сочетание и введите новое. Esc — отмена. Подходят сочетания с Ctrl или Alt и клавиши F1–F12."),
                );
                keys_section(
                ui,
                pal,
                KeysEdit {
                    custom: &mut self.keys,
                    capturing,
                },
                note,
            )
            }
        }
    }

    fn hits(&mut self, ui: &mut Ui, pal: &Palette, words: &[String], capturing: &mut Option<usize>) -> Vec<usize> {
        let mut counts = Vec::new();
        let mut note = None;
        let mut idle = None;
        for index in 0..SECTIONS.len() {
            FIND.with(|f| {
                let mut find = f.borrow_mut();
                find.words = words.to_vec();
                find.hits = 0;
                find.heading = None;
            });
            let mut ghost = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("tror_prefs_ghost", index))
                    .invisible()
                    .max_rect(ui.max_rect()),
            );
            let keys = if index == 12 { &mut idle } else { &mut *capturing };
            self.section(index, &mut ghost, pal, keys, &mut note);
            counts.push(FIND.with(|f| f.borrow().hits));
        }
        counts
    }

    pub fn ui(&mut self, ui: &mut Ui, pal: &Palette, capturing: &mut Option<usize>) -> (Option<String>, bool) {
        let mut note = None;
        let ctx = ui.ctx().clone();
        self.section = self.section.min(SECTIONS.len() - 1);
        let query_id = egui::Id::unique("tror_prefs_query");
        let mut query: String = ctx.data_mut(|d| d.get_temp(query_id)).unwrap_or_default();
        let words = stems(&query);
        let counts = if words.is_empty() {
            vec![0; SECTIONS.len()]
        } else {
            self.hits(ui, pal, &words, capturing)
        };
        let shown_sections: Vec<usize> = (0..SECTIONS.len())
            .filter(|&i| words.is_empty() || counts[i] > 0 || keyword_match(i, &words))
            .collect();
        if !shown_sections.is_empty() && !shown_sections.contains(&self.section) {
            self.section = shown_sections[0];
        }
        let filter = !words.is_empty() && counts[self.section] > 0;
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
                            FIND.with(|f| {
                                let mut find = f.borrow_mut();
                                find.words = if filter { words.clone() } else { Vec::new() };
                                find.heading = None;
                                find.hits = 0;
                            });
                            if !shown_sections.is_empty() {
                                this.section(this.section, ui, pal, capturing, &mut note);
                            }
                            FIND.with(|f| f.borrow_mut().words.clear());
                            ui.add_space(24.0);
                        });
                });
        };
        let label = |index: usize| {
            let title = tr!(SECTIONS[index]).to_owned();
            if counts[index] > 0 { format!("{title} · {}", counts[index]) } else { title }
        };
        if wide {
            ui.horizontal_top(|ui| {
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(200.0, ui.available_height()),
                    egui::Layout::top_down_justified(egui::Align::Min),
                    |ui| {
                        ui.add_space(14.0);
                        ui.add(
                            crate::widgets::search_field(&mut query)
                                .id_salt("tror_prefs_search")
                                .hint_text(tr!("Поиск настроек"))
                                .margin(egui::Margin::symmetric(8, 5)),
                        );
                        ui.add_space(8.0);
                        if !words.is_empty() && !shown_sections.is_empty() {
                            let total: usize = counts.iter().sum();
                            ui.label(
                                RichText::new(tf!("Найдено: {total}", "Found: {total}"))
                                    .small()
                                    .color(pal.faint),
                            );
                            ui.add_space(4.0);
                        }
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                        for &index in &shown_sections {
                            let on = self.section == index;
                            let text = RichText::new(label(index)).color(if on { pal.text } else { pal.subtext });
                            let mut button = Button::new(text).frame_when_inactive(on);
                            if on {
                                button = button.fill(pal.surface);
                            }
                            if ui.add(button).clicked() {
                                self.section = index;
                            }
                        }
                        if shown_sections.is_empty() {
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
                    .selected_text(label(self.section))
                    .show_ui(ui, |ui| {
                        for &index in &shown_sections {
                            ui.selectable_value(&mut self.section, index, label(index));
                        }
                    });
                ui.add(
                    crate::widgets::search_field(&mut query)
                        .id_salt("tror_prefs_search")
                        .hint_text(tr!("Поиск настроек"))
                        .desired_width(180.0),
                );
            });
            page(ui, self);
        }
        ctx.data_mut(|d| d.insert_temp(query_id, query));
        (note, std::mem::take(&mut self.layout_requested))
    }

    fn editor_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, tr!("Редактор"), "");
        toggle_row(ui, pal, &mut self.wrap, tr!("Переносить длинные строки (Alt+Z)"), "");
        choice_row(
            ui,
            pal,
            tr!("Отступ перенесённых строк"),
            "",
            &mut self.edit.wrap_indent,
            &[(0, tr!("Как у строки")), (2, tr!("Без отступа"))],
        );
        toggle_row(ui, pal, &mut self.edit.line_numbers, tr!("Номера строк"), "");
        toggle_row(ui, pal, &mut self.edit.minimap, tr!("Мини-карта кода"), tr!("Перетаскивайте рамку или нажмите на нужный участок кода. Карта скрывается в узком редакторе и когда весь текст помещается на экране."));
        toggle_row(ui, pal, &mut self.edit.current_line, tr!("Подсвечивать строку с курсором"), "");
        toggle_row(ui, pal, &mut self.edit.blink, tr!("Мигающий курсор"), tr!("Без мигания окно в покое не перерисовывается совсем."));
        toggle_row(ui, pal, &mut self.edit.block_cursor, tr!("Курсор-блок вместо черты"), "");
        toggle_row(ui, pal, &mut self.edit.brackets, tr!("Подсвечивать парную скобку"), "");
        toggle_row(ui, pal, &mut self.edit.whitespace, tr!("Показывать пробелы и табуляции"), tr!("Пробел — точка, табуляция — стрелка."));
        toggle_row(ui, pal, &mut self.edit.guides, tr!("Линии отступов"), tr!("Вертикальные линии на каждом уровне отступа."));
        toggle_row(ui, pal, &mut self.edit.fold_marks, tr!("Значки сворачивания блоков"), "");
        toggle_row(ui, pal, &mut self.edit.past_end, tr!("Прокрутка дальше последней строки"), tr!("Последнюю строку можно поднять к верху окна."));
        let mut ruler = self.edit.ruler as f32;
        if number_row(ui, pal, tr!("Вертикальная линейка, столбец"),
            tr!("0 — линейки нет. Без переноса строк."),
            &mut ruler,
            (0.0, 200.0),
            10.0,
        ) {
            self.edit.ruler = ruler as u16;
        }
        number_row(ui, pal, tr!("Прозрачность окна поиска, %"),
            tr!("Без фокуса от 0 до 90%. При 0 окно всегда непрозрачно."),
            &mut self.search_transparency, (0.0, MAX_TRANSPARENCY), 0.5,
        );
        heading(ui, pal, tr!("Отступы"), "");
        let mut tab = self.look.tab_width as f32;
        if number_row(ui, pal, tr!("Ширина табуляции, в пробелах"), "", &mut tab, (1.0, 16.0), 1.0) {
            self.look.tab_width = tab as u8;
        }
        toggle_row(
            ui,
            pal,
            &mut self.edit.spaces,
            tr!("Клавиша Tab вставляет пробелы"),
            tr!("Иначе вставляется символ табуляции."),
        );
        if self.edit.spaces {
            let mut indent = self.edit.indent as f32;
            if number_row(ui, pal, tr!("Пробелов в отступе"), "", &mut indent, (1.0, 8.0), 1.0) {
                self.edit.indent = indent as u8;
            }
        }
        toggle_row(
            ui,
            pal,
            &mut self.edit.smart_indent,
            tr!("Умные отступы"),
            tr!("Tab в начале строки выравнивает код по соседним строкам. Enter учитывает вложенность, закрывающие скобки и теги выравниваются по блоку."),
        );
        toggle_row(
            ui,
            pal,
            &mut self.edit.autoclose,
            tr!("Закрывать скобки и кавычки"),
            tr!("( [ { \" ' ` вставляются парой; Backspace между пустой парой удаляет обе."),
        );
        heading(ui, pal, tr!("Сохранение"), "");
        toggle_row(ui, pal, &mut self.edit.trim_on_save, tr!("Удалять пробелы в конце строк при сохранении"), "");
        toggle_row(ui, pal, &mut self.edit.final_newline, tr!("Добавлять пустую строку в конце файла"), "");
        heading(ui, pal, tr!("Новые файлы"), "");
        choice_row(
            ui,
            pal,
            tr!("Конец строки"),
            "",
            &mut self.edit.new_eol,
            &[(0, tr!("Как в системе")), (1, "LF"), (2, "CRLF")],
        );
        choice_row(
            ui,
            pal,
            tr!("Кодировка"),
            "",
            &mut self.edit.new_encoding,
            &[(0, "UTF-8"), (1, "Windows-1251")],
        );
        heading(ui, pal, tr!("Подсказки"), "");
        toggle_row(ui, pal, &mut self.edit.suggest, tr!("Автодополнение при наборе"), "");
        toggle_row(
            ui,
            pal,
            &mut self.edit.hints,
            tr!("Подсказка параметров функции"),
            tr!("Появляется после открывающей скобки."),
        );
        if !filtering() {
            heading(
                ui,
                pal,
                tr!("Словари подсказок"),
                tr!(
                    "Свои слова для автодополнения — по одному в строке. Строка вида «имя(параметры)» добавляет и сигнатуру: она появится в подсказке, когда вы наберёте «имя(». После сигнатуры через « — » можно дописать описание."
                ),
            );
            crate::text::complete::dictionaries_ui(ui, &mut self.dictionaries);
        }
    }

    fn tabs_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, tr!("Раскладка панелей"), tr!("Можно перемещать панели и менять их размеры после выбора раскладки."));
        let choices = [
            (Preset::Focus, tr!("Фокус"), tr!("Редактор на всю высоту, хосты и консоль справа.")),
            (Preset::Canvas, tr!("Холст"), tr!("Хосты слева, консоль под редактором.")),
            (Preset::Server, tr!("Сервер"), tr!("Хосты справа, консоль на всю ширину окна.")),
        ];
        let labels = choices.map(|(_, name, hint)| format!("{} {name} {hint}", tr!("Раскладка панелей")));
        let visible = grid_gate(ui, pal, &labels.each_ref().map(String::as_str));
        for ((preset, title, hint), shown) in choices.into_iter().zip(visible) {
            if shown {
                ui.horizontal_wrapped(|ui| {
                    self.layout_requested |= ui.radio_value(&mut self.layout, preset, title).clicked();
                    ui.label(RichText::new(hint).small().color(pal.subtext));
                });
            }
        }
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
        toggle_row(ui, pal, &mut self.middle_close, tr!("Закрывать вкладку средней кнопкой мыши"), "");
        note_row(
            ui,
            pal,
            tr!("Вкладку можно перетащить по панели вкладок — соседние сразу расступаются. \
             Закреплённые вкладки стоят в начале и меняются местами только между собой. \
             Закрепить, покрасить или вынести вкладку в новую область можно из её меню по правому щелчку."),
        );
        heading(
            ui,
            pal,
            tr!("Панели"),
            tr!("Любую панель можно перетащить за заголовок: к краю окна или другой панели — она прилипнет и разделит место, \
             на заголовок — станет соседней вкладкой, в сторону — превратится в отдельное окно. Расположение запоминается."),
        );
    }

    fn project_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, tr!("Папка проекта"), "");
        choice_row(
            ui,
            pal,
            tr!("Вид папок проекта"),
            "",
            &mut self.project_tree,
            &[(true, tr!("Дерево")), (false, tr!("Список"))],
        );
        choice_row(
            ui,
            pal,
            tr!("Открывать файл"),
            tr!("Во временной вкладке название курсивом; её заменяет следующий файл, пока вы не начнёте править или не щёлкнете по вкладке дважды."),
            &mut self.open_mode,
            &[
                (0, tr!("Двойным щелчком")),
                (1, tr!("Одним щелчком")),
                (2, tr!("Одним щелчком во временной вкладке")),
            ],
        );
        toggle_row(ui, pal, &mut self.project_hidden, tr!("Показывать скрытые файлы проекта"), tr!("Имена, начинающиеся с точки: .git, .htaccess, .env."));
        toggle_row(
            ui,
            pal,
            &mut self.trash,
            tr!("Удалять в корзину"),
            tr!("Удалённое можно вернуть через Ctrl+Z в списке файлов или из корзины системы."),
        );
        heading(
            ui,
            pal,
            tr!("Колонки"),
            tr!("Ширину колонки меняют перетаскиванием границы в заголовке списка; двойной щелчок по границе возвращает исходную."),
        );
        toggle_row(ui, pal, &mut self.project_size, tr!("Проект: показывать размер"), "");
        toggle_row(ui, pal, &mut self.project_date, tr!("Проект: показывать дату изменения"), "");
        if !filtering()
            && self.columns != crate::widgets::COLUMN_DEFAULTS
            && ui.add(Button::new(tr!("Сбросить ширину колонок"))).clicked()
        {
            self.columns = crate::widgets::COLUMN_DEFAULTS;
            crate::widgets::set_columns(self.columns);
        }
    }

    fn hosts_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, tr!("Удалённые хосты"), tr!("Колонки списка включаются в меню панели (кнопка с тремя точками)."));
        choice_row(
            ui,
            pal,
            tr!("Вид папок на хостах"),
            "",
            &mut self.remote_tree,
            &[(true, tr!("Дерево")), (false, tr!("Список"))],
        );
        toggle_row(ui, pal, &mut self.remote_hidden, tr!("Показывать скрытые файлы на хостах"), tr!("Имена, начинающиеся с точки: .htaccess, .env, .git."));
        heading(ui, pal, tr!("Соединение"), "");
        let mut value = self.connect_timeout as f32;
        if number_row(ui, pal, tr!("Время ожидания подключения, секунд"), "", &mut value, (3.0, 120.0), 1.0) {
            self.connect_timeout = value as u32;
        }
        toggle_row(
            ui,
            pal,
            &mut self.reconnect,
            tr!("Переподключаться автоматически"),
            tr!("Если связь пропала посреди действия, TrorPad подключается заново и повторяет его."),
        );
        heading(ui, pal, tr!("Файлы на сервере"), "");
        text_row(
            ui,
            pal,
            tr!("Права новых файлов"),
            tr!("Восьмеричные, например 644. Пусто — как решит сервер."),
            &mut self.file_mode,
            "644",
        );
        text_row(ui, pal, tr!("Права новых папок"), tr!("Например 755."), &mut self.dir_mode, "755");
        let mut value = self.backups as f32;
        if number_row(
            ui,
            pal,
            tr!("Резервных копий на файл"),
            tr!("Перед перезаписью файла на сервере TrorPad сохраняет его прежнюю версию у себя. 0 — не сохранять."),
            &mut value,
            (0.0, 100.0),
            1.0,
        ) {
            self.backups = value as u32;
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

    fn console_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(
            ui,
            pal,
            tr!("Консоль"),
            tr!("Цветовая схема и шрифт задаются в профиле подключения и в меню сеанса «⋯ → Оформление сеанса»."),
        );
        let mut value = self.scrollback as f32;
        if number_row(ui, pal, tr!("Строк истории в сеансе"),
            tr!("Действует для сеансов, открытых после изменения."),
            &mut value,
            (500.0, 100_000.0),
            500.0,
        ) {
            self.scrollback = value as u32;
        }
        toggle_row(ui, pal, &mut self.copy_select, tr!("Копировать при выделении"), tr!("Выделенный мышью текст сразу попадает в буфер обмена."));
        toggle_row(
            ui,
            pal,
            &mut self.confirm_paste,
            tr!("Спрашивать перед вставкой нескольких строк"),
            tr!("Каждая строка в консоли — это команда; так случайная вставка не выполнит лишнего."),
        );
        if shown(ui, pal, tr!("Тема консоли по умолчанию"), "") {
            ui.horizontal(|ui| {
                row_label(ui, pal, tr!("Тема консоли по умолчанию"));
                let current = if self.term_theme.is_empty() { tr!("Как у приложения").to_owned() } else { self.term_theme.clone() };
                ComboBox::from_id_salt("tror_prefs_term_theme")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.term_theme, String::new(), tr!("Как у приложения"));
                        for scheme in crate::theme::SCHEMES {
                            ui.selectable_value(&mut self.term_theme, scheme.name.to_owned(), scheme.name);
                        }
                    });
            });
            ui.add_space(4.0);
        }
        text_row(
            ui,
            pal,
            tr!("Шрифт консоли по умолчанию"),
            tr!("Название шрифта, установленного в системе. Пусто — шрифт кода."),
            &mut self.term_font,
            "JetBrains Mono",
        );
        note_row(ui, pal, tr!("Тема и шрифт, заданные в профиле подключения, важнее этих."));
    }

    fn db_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, tr!("База данных"), "");
        let mut value = self.db_rows as f32;
        if number_row(ui, pal, tr!("Строк результата"),
            tr!("Сколько строк результата запроса загружать в таблицу. Чем больше, тем больше памяти."),
            &mut value,
            (100.0, 100_000.0),
            100.0,
        ) {
            self.db_rows = value as u32;
        }
        let mut value = self.db_timeout as f32;
        if number_row(
            ui,
            pal,
            tr!("Время ожидания запроса, секунд"),
            tr!("0 — без ограничения. MySQL, MariaDB и PostgreSQL; действует для подключений после изменения."),
            &mut value,
            (0.0, 3600.0),
            10.0,
        ) {
            self.db_timeout = value as u32;
        }
        toggle_row(
            ui,
            pal,
            &mut self.db_warn,
            tr!("Предупреждать об UPDATE и DELETE без WHERE"),
            tr!("Такой запрос меняет или удаляет все строки таблицы."),
        );
        text_row(ui, pal, tr!("Как показывать NULL"), "", &mut self.null_text, "NULL");
    }

    fn diff_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, tr!("Сравнение файлов"), "");
        toggle_row(
            ui,
            pal,
            &mut self.diff_ignore_ws,
            tr!("Не учитывать пробелы"),
            tr!("Строки, которые отличаются только пробелами и табуляцией, считаются одинаковыми."),
        );
        let mut value = self.diff_context as f32;
        if number_row(ui, pal, tr!("Строк вокруг отличия"),
            tr!("Сколько одинаковых строк показывать вокруг изменения в режиме «Только отличия»."),
            &mut value,
            (0.0, 20.0),
            1.0,
        ) {
            self.diff_context = value as u8;
        }
    }

    fn agents_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, tr!("ИИ-агенты"), "");
        toggle_row(
            ui,
            pal,
            &mut self.mcp,
            tr!("Подключение ИИ-агентов (MCP)"),
            tr!("Claude Code, Cursor и другие агенты смогут читать открытые файлы и проект. Правки, серверы, базы, команды и изменения в Git — только после вашего подтверждения. Как подключить: Подключения → Подключение ИИ-агентов…"),
        );
        heading(ui, pal, tr!("Плагины"), "");
        toggle_row(
            ui,
            pal,
            &mut self.plugin_updates,
            tr!("Проверять обновления плагинов при запуске"),
            tr!("Один запрос к каталогу плагинов на GitHub. Обновляются плагины только по вашей команде."),
        );
        text_row(
            ui,
            pal,
            tr!("Путь к git"),
            tr!("Пусто — git из системного PATH. Нужен плагину Git."),
            &mut self.git_path,
            "C:\\Program Files\\Git\\cmd\\git.exe",
        );
        note_row(ui, pal, tr!("Включить, выключить и удалить плагины: Плагины → Управление плагинами…"));
    }

    fn updates_section(&mut self, ui: &mut Ui, pal: &Palette) {
        heading(ui, pal, "Язык интерфейса · Interface language", "");
        if shown(ui, pal, "Язык интерфейса Interface language English Русский", "") {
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
        }
        heading(ui, pal, tr!("Обновления"), "");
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
    }
}

fn toggle_row(ui: &mut Ui, pal: &Palette, value: &mut bool, label: &str, hint: &str) {
    if !shown(ui, pal, label, hint) {
        return;
    }
    ui.checkbox(value, marked(ui, pal, label));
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


fn font_row(ui: &mut Ui, pal: &Palette, label: &str, builtin: &str, font: &mut Option<PathBuf>) {
    ui.label(marked(ui, pal, label));
    ui.horizontal(|ui| {
        let name = font
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tf!("{builtin} (встроенный)", "{builtin} (built-in)"));
        ui.label(RichText::new(name).color(pal.subtext));
        if ui.add(Button::new(tr!("Выбрать файл…"))).clicked()
            && let Some(path) = crate::system::picker::files()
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
        &tf!(
            "Подсветка строк в журнале обмена с сервером. Для {mode} темы.",
            "Highlighting of lines in the server exchange log. For the {mode} theme."
        ),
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
                    if crate::theme::color_field(ui, &format!("log:{key}"), &mut value) {
                        colors.insert((*key).to_owned(), value);
                    }
                    if colors.contains_key(*key)
                        && ui
                            .button("↺")
                            .on_hover_text(tr!("Цвет по умолчанию"))
                            .clicked()
                    {
                        colors.remove(*key);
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
        let show = grid_gate(ui, pal, &[tr!("Режим"), tr!("Готовые акценты"), tr!("Цвета по умолчанию")]);
        egui::Grid::new("tror_prefs_theme")
            .num_columns(2)
            .spacing([22.0, 10.0])
            .show(ui, |ui| {
                if show[0] {
                ui.label(marked(ui, pal, tr!("Режим")));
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
                }
                if show[1] {
                ui.label(marked(ui, pal, tr!("Готовые акценты")));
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
                }
                if show[2] {
                ui.label(marked(ui, pal, tr!("Цвета по умолчанию")));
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
                }
            });

        heading(
            ui,
            pal,
            tr!("Цвета интерфейса"),
            &tf!(
                "Настраиваются отдельно для {mode} темы. Цвет можно выбрать в палитре или ввести: #rrggbb, #rgb, rgb(r, g, b).",
                "Set separately for the {mode} theme. Pick a color in the palette or type it: #rrggbb, #rgb, rgb(r, g, b)."
            ),
        );
        let mut current = *pal;
        let colors = if dark {
            &mut look.colors_dark
        } else {
            &mut look.colors_light
        };
        let labels: Vec<&str> = PARTS.iter().map(|(_, l)| tr!(*l)).collect();
        let show = grid_gate(ui, pal, &labels);
        egui::Grid::new("tror_prefs_colors")
            .num_columns(2)
            .spacing([22.0, 7.0])
            .show(ui, |ui| {
                for (index, (key, label)) in PARTS.iter().enumerate() {
                    if !show[index] {
                        continue;
                    }
                    ui.label(marked(ui, pal, tr!(*label)));
                    ui.horizontal(|ui| {
                        let c = *current.part(index);
                        let mut value = [c.r(), c.g(), c.b()];
                        if crate::theme::color_field(ui, key, &mut value) {
                            colors.insert((*key).to_owned(), value);
                        }
                        if colors.contains_key(*key)
                            && ui
                                .button("↺")
                                .on_hover_text(tr!("Вернуть цвет темы"))
                                .clicked()
                        {
                            colors.remove(*key);
                        }
                    });
                    ui.end_row();
                }
            });
        if !filtering() && !colors.is_empty() && ui.button(tr!("Сбросить все цвета интерфейса")).clicked()
        {
            colors.clear();
        }
    }
    if section == 2 {
        heading(
            ui,
            pal,
            tr!("Подсветка кода"),
            &tf!(
                "Схема и собственные цвета для {mode} темы.",
                "Scheme and custom colors for the {mode} theme."
            ),
        );
        let (scheme, code) = if dark {
            (&mut look.syntax_dark, &mut look.code_dark)
        } else {
            (&mut look.syntax_light, &mut look.code_light)
        };
        let mut labels = vec![tr!("Цветовая схема")];
        labels.extend(SYNTAX_PARTS.iter().map(|(_, l)| tr!(*l)));
        let show = grid_gate(ui, pal, &labels);
        egui::Grid::new("tror_prefs_code")
            .num_columns(2)
            .spacing([22.0, 7.0])
            .show(ui, |ui| {
                if show[0] {
                ui.label(marked(ui, pal, tr!("Цветовая схема")));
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
                        .on_hover_text(tf!(
                            "Схема «{default}» без собственных цветов, только для {mode} темы",
                            "Scheme \"{default}\" without custom colors, for the {mode} theme only"
                        ))
                        .clicked()
                    {
                        *scheme = default.to_owned();
                        code.clear();
                    }
                });
                ui.end_row();
                }
                for (index, (key, label)) in SYNTAX_PARTS.iter().enumerate() {
                    if !show[index + 1] {
                        continue;
                    }
                    let key = *key;
                    ui.label(marked(ui, pal, tr!(*label)));
                    ui.horizontal(|ui| match code.get(key).copied() {
                        Some(mut value) => {
                            if crate::theme::color_field(ui, &format!("code:{key}"), &mut value) {
                                code.insert(key.to_owned(), value);
                            }
                            if ui.button("↺").on_hover_text(tr!("Как в схеме")).clicked()
                            {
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
        let labels = [
            tr!("Шрифт интерфейса"),
            tr!("Шрифт кода"),
            tr!("Размер текста интерфейса"),
            tr!("Размер шрифта кода"),
            tr!("Межстрочный интервал"),
            tr!("Масштаб всего окна"),
            tr!("Скругление углов"),
        ];
        let show = grid_gate(ui, pal, &labels);
        egui::Grid::new("tror_prefs_fonts")
            .num_columns(2)
            .spacing([22.0, 10.0])
            .show(ui, |ui| {
                if show[0] {
                    font_row(ui, pal, labels[0], "Inter", &mut look.ui_font);
                }
                if show[1] {
                    font_row(ui, pal, labels[1], "JetBrains Mono", &mut look.code_font);
                }
                let steps = [
                    ("ui_size", &mut look.ui_size, (11.0, 18.0), 0.5, "px"),
                    ("font_size", &mut look.font_size, (9.0, 28.0), 1.0, "px"),
                    ("line_spacing", &mut look.line_spacing, (1.1, 2.2), 0.05, ""),
                ];
                for (index, (id, value, range, step, unit)) in steps.into_iter().enumerate() {
                    if show[index + 2] {
                        ui.label(marked(ui, pal, labels[index + 2]));
                        crate::widgets::stepper(ui, pal, id, value, range, step, unit);
                        ui.end_row();
                    }
                }
                if show[5] {
                    ui.label(marked(ui, pal, labels[5]));
                    let mut zoom = ctx.zoom_factor();
                    if crate::widgets::stepper(ui, pal, "zoom", &mut zoom, (0.7, 2.0), 0.05, "") {
                        ctx.set_zoom_factor(zoom);
                    }
                    ui.end_row();
                }
                if show[6] {
                    ui.label(marked(ui, pal, labels[6]));
                    let mut radius = look.radius as f32;
                    if crate::widgets::stepper(ui, pal, "radius", &mut radius, (0.0, 14.0), 1.0, "px") {
                        look.radius = radius as u8;
                    }
                    ui.end_row();
                }
            });
    }
    if section == 0 {
        heading(ui, pal, tr!("Оформление целиком"), "");
        let shown = grid_gate(ui, pal, &[tr!("Экспорт в файл…"), tr!("Импорт из файла…"), tr!("Сбросить всё оформление")]);
        if shown.contains(&true) {
        ui.horizontal(|ui| {
            if ui.add(Button::new(tr!("Экспорт в файл…"))).clicked()
                && let Some(path) = crate::system::picker::files()
                    .set_file_name("tror-theme.json")
                    .save_file()
            {
                let result = serde_json::to_string_pretty(look)
                    .map_err(|e| e.to_string())
                    .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()));
                *note = Some(match result {
                    Ok(()) => tf!(
                        "Оформление сохранено: {}",
                        "Appearance saved: {}",
                        path.display()
                    ),
                    Err(e) => tf!(
                        "Не удалось сохранить оформление: {e}",
                        "Could not save the appearance: {e}"
                    ),
                });
            }
            if ui.add(Button::new(tr!("Импорт из файла…"))).clicked()
                && let Some(path) = crate::system::picker::files()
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
                    Err(e) => tf!(
                        "Не удалось прочитать оформление: {e}",
                        "Could not read the appearance: {e}"
                    ),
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
}

#[cfg(test)]
mod tests;
