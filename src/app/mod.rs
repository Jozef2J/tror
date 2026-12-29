use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align, Button, CentralPanel, Color32, FontId, Frame, Key, Layout, Margin, MenuBar,
    Modifiers, Panel, PopupCloseBehavior, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui,
    ViewportCommand,
    containers::menu::{MenuButton, MenuConfig},
};
use egui_stack::{DockArea, DockState, TabViewer};
use encoding_rs::Encoding;

use crate::console::ConsolePanel;
use crate::db::DbPanel;
use crate::text::diff::DiffPanel;
use crate::dock::{self, Pane};
use crate::files::ProjectPanel;
use crate::prefs::{Look, Settings};
use crate::text::preview::{self, Preview};
use crate::remote::panel::{PanelEvent, RemotePanel};
use crate::text::complete::Completion;
use crate::text::document::{Document, Eol};
use crate::text::editor;
use crate::text::highlight::Syntaxes;
use crate::text::search::{Pending, SearchState};
use crate::theme::{self, Palette};

mod actions;
use files::drafts;
mod bars;
mod connections;
mod files;
mod frame;
mod hosts;
mod input;
mod jump;
mod menu;
pub use frame::mcp_bridge;
mod modals;
mod owner;

mod plugins;
mod tabs;
#[cfg(test)]
mod uitest;

use crate::widgets::{
    Icon, dialog, dialog_button, icon_button, size_label, window_header,
};

const DB_SCOPE: usize = usize::MAX - 1;
const SETTINGS_KEY: &str = "tror";
const DOCK_KEY: &str = "tror_dock";

const ENCODINGS: &[(&str, &Encoding, bool)] = &[
    ("UTF-8", encoding_rs::UTF_8, false),
    ("UTF-8 BOM", encoding_rs::UTF_8, true),
    ("Windows-1251", encoding_rs::WINDOWS_1251, false),
    ("KOI8-R", encoding_rs::KOI8_R, false),
    ("CP866", encoding_rs::IBM866, false),
    ("Windows-1252", encoding_rs::WINDOWS_1252, false),
    ("Windows-1250", encoding_rs::WINDOWS_1250, false),
    ("UTF-16 LE", encoding_rs::UTF_16LE, true),
    ("UTF-16 BE", encoding_rs::UTF_16BE, true),
];

fn encoding_label(encoding: &'static Encoding, bom: bool) -> String {
    ENCODINGS
        .iter()
        .find(|(_, e, b)| *e == encoding && (*b == bom || *e != encoding_rs::UTF_8))
        .map(|(name, _, _)| (*name).to_owned())
        .unwrap_or_else(|| encoding.name().to_owned())
}

enum Action {
    Draft(drafts::Task),
    Scm,
    MergeText(PathBuf,String,String),
    ScmPair(PathBuf,String,Option<String>),
    New,
    Open,
    OpenFolder,
    OpenSecondFolder,
    AddHosts,
    OpenPath(PathBuf),
    LocalDefinition(PathBuf,usize),
    OpenSource(PathBuf, String, usize),
    OpenProject(PathBuf),
    ToggleVisual,
    Print,
    Jump(&'static str),
    Navigate(String,bool),
    Travel(bool),
    SourceLine(crate::remote::JournalHost,String,usize),
    CompareServer,
    Save,
    SaveAs,
    SaveAll,
    Activate(usize),
    CloseTab(usize),
    CloseAll,
    Reopen,
    TabCmd(u64, TabCmd),
    Quit,
    Find,
    Replace,
    FindNext,
    FindPrev,
    CloseSearch,
    GotoLine,
    ToggleTheme,
    ToggleWrap,
    ToggleSpaces,
    Zoom(i8),
    Toggle(Pane),
    Show(Pane),
    ApplyLayout,
    ResetLayout,
    Preview,
    Compare,
    CheckUpdates,
    Help(bool),
    FindFiles,
    Related(u64),
    SearchServer(usize),
    MacroRecord,
    MacroPlay,
    MacroDialog(bool),
    MacroLoad(usize, bool),
    MacroDelete(usize),
    Fold(u8),
    Edit(&'static str),
    Goto(u64, usize),
    Plugin(usize),
    PluginCommand(usize, usize),
    PluginPanel(usize, usize),
    PluginSettings(usize),
    Attach(Pane),
    PluginsFolder,
    DisablePlugin(String, u64),
    PluginsReload,
    PluginsManage,
    Agents,
    NextTab,
    PrevTab,
}

enum FileUndo {
    Moved(Vec<(PathBuf, PathBuf)>, bool),
    Trashed(Vec<PathBuf>),
}

#[derive(Default)]
struct Updater {
    rx: Option<std::sync::mpsc::Receiver<crate::system::update::Event>>,
    found: Option<crate::system::update::Release>,
    manual: bool,
    busy: bool,
    installed: Option<PathBuf>,
    restart: bool,
    setup: Option<std::path::PathBuf>,
    error: String,
}

#[derive(Clone, Copy, PartialEq)]
enum TabCmd {
    Close,
    CloseOthers,
    CloseLeft,
    CloseRight,
    Save,
    SaveAs,
    Rename,
    Color(Option<u8>),
    Pin,
    NewGroup(egui_stack::Split),
    OtherGroup,
    Reveal,
    CompareServer,
}

pub const TAB_COLORS: [(&str, u32); 6] = [
    ("Жёлтый", 0xe0b84c),
    ("Зелёный", 0x5fb865),
    ("Синий", 0x4f8fe6),
    ("Оранжевый", 0xe8873a),
    ("Розовый", 0xd9609b),
    ("Фиолетовый", 0x9a6fe0),
];

fn tab_color(index: u8) -> Color32 {
    let (_, hex) = TAB_COLORS[(index as usize).min(TAB_COLORS.len() - 1)];
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

struct Conflict {
    profile: String,
    doc: u64,
    path: String,
    server: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Floats {
    pub spawn: std::collections::HashMap<Pane, [f32; 4]>,
    pub owned: std::collections::HashSet<Pane>,
}

impl Floats {
    pub fn prune(&mut self, detached: &[Pane]) {
        self.spawn.retain(|p, _| detached.contains(p));
        self.owned.retain(|p| detached.contains(p));
    }
}


enum MacroDialog {
    Save(String),
    Run(u32, bool),
}

#[derive(Clone, Copy)]
enum Confirm {
    Tab(u64),
    Quit,
    Missing(u64),
}

#[derive(Default)]
struct Perf {
    frames: u32,
    total: std::time::Duration,
    worst: std::time::Duration,
    since: Option<std::time::Instant>,
    first: bool,
}

impl Perf {
    fn record(&mut self, frame: std::time::Duration) {
        if !std::mem::replace(&mut self.first, true)
            && let Some(started) = crate::STARTED.get()
        {
            eprintln!(
                "первый кадр: {:.0} мс от запуска",
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
        let since = *self.since.get_or_insert_with(std::time::Instant::now);
        self.frames += 1;
        self.total += frame;
        self.worst = self.worst.max(frame);
        if since.elapsed().as_secs() >= 1 {
            eprintln!(
                "кадров: {}, среднее: {:.2} мс, худший: {:.2} мс",
                self.frames,
                self.total.as_secs_f64() * 1000.0 / self.frames as f64,
                self.worst.as_secs_f64() * 1000.0
            );
            *self = Self {
                first: true,
                ..Self::default()
            };
        }
    }
}

pub struct TrorApp {
    history: files::history::Session,
    publish: crate::remote::panel::publish::Publish,
    journal: files::history::journal::Journal,
    git_second: bool,
    perf: Option<Perf>,
    title: String,
    syntaxes: Syntaxes,
    docs: Vec<Document>,
    file_jobs: files::background::Jobs,
    active: usize,
    next_id: u64,
    file_undo: Vec<FileUndo>,
    preview_doc: Option<u64>,
    plugin_check: Option<UpdateCheck>,
    plugin_checked: bool,
    english: bool,
    settings: Settings,
    search: SearchState,
    complete: Completion,
    remotes: Vec<RemotePanel>,
    project: ProjectPanel,
    project2: ProjectPanel,
    sizes: dock::Sizes,
    zoom_acc: f32,
    log: Vec<(String, crate::system::trace::Kind)>,
    console: ConsolePanel,
    term_fonts: Option<Vec<PathBuf>>,
    popups_paused: bool,
    popups: Vec<(String, bool, f64)>,
    closed: Vec<crate::text::file::ClosedTab>,
    close_queue: std::collections::VecDeque<u64>,
    close_after_upload: std::collections::HashMap<u64, u64>,
    rename: Option<(u64, String)>,
    connections: Option<connections::Connections>,
    tab_orders: Vec<Vec<u64>>,
    dock: DockState<Pane>,
    diff: DiffPanel,
    db: DbPanel,
    make: crate::console::make::MakePanel,
    preview: Preview,
    plugins: crate::plugins::Plugins,
    console_shown: bool,
    settings_shown: bool,
    logo: Option<egui::TextureHandle>,
    ctx: egui::Context,
    checked: (u64, bool),
    goto: Option<String>,
    asking: Option<(String, String, bool)>,
    follows: std::collections::HashMap<u64, files::logs::Stream>,
    jump: jump::Jump,
    navigation: files::navigation::Navigation,
    language: plugins::Language,
    plugin_dialog: Option<plugins::PluginDialog>,
    plugin_ask: Option<crate::plugins::gate::Ask>,
    plugin_status: Vec<(usize, String, String, String)>,
    plugin_peek: Option<plugins::Peek>,
    peek_at: Option<(egui::Pos2, usize)>,
    mcp: Option<frame::Server>,
    mcp_error: Option<String>,
    mcp_window: bool,
    plugin_access: plugins::AccessPanel,
    assistant: plugins::Assistant,
    agent_feed: Vec<plugins::Activity>,
    plugin_panels: std::collections::HashMap<u64, plugins::PluginPanel>,
    site: files::site::Site,
    find_files: crate::remote::findfiles::FindFiles,
    find_out: Option<crate::remote::findfiles::Out>,
    update: Updater,
    macros: editor::Macro,
    macro_dialog: Option<MacroDialog>,
    find: FindWindow,
    floats: Floats,
    manager: Option<plugins::Manager>,
    plugin_active: Option<u64>,
    plugin_cursor: Option<((u64, usize, u64, bool, bool), f64)>,
    plugin_seen: std::collections::HashMap<u64, u64>,
    decorations: std::collections::HashMap<u64, Vec<crate::text::editor::Decoration>>,
    plugin_decos:
        std::collections::HashMap<(u64, usize, String), Vec<crate::text::editor::Decoration>>,
    visual: std::collections::HashMap<u64, crate::visual::Visual>,
    drop_hint: Option<Option<(usize, String)>>,
    scale: f32,
    instance: Option<std::sync::mpsc::Receiver<PathBuf>>,
    snippets: editor::snippets::Library,
    drafts: drafts::Drafts,
    recovery: crate::text::recover::Recovery,
    confirm: Option<Confirm>,
    conflicts: std::collections::VecDeque<Conflict>,
    allow_close: bool,
    focus_editor: bool,
    queued: Vec<Action>,
    lang_filter: String,
    toast: Option<(String, f64)>,
    applied: Option<Look>,
    capturing: Option<usize>,
}

impl TrorApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, SETTINGS_KEY))
            .unwrap_or_default();
        let start = settings.startup();
        crate::i18n::set_english(match settings.language.as_str() {
            "ru" => false,
            "en" => true,
            _ => crate::i18n::system_english(),
        });
        crate::remote::vault::set_in_file(settings.passwords_in_file);
        let mut dock = cc
            .storage
            .and_then(|s| eframe::get_value::<DockState<Pane>>(s, DOCK_KEY))
            .unwrap_or_else(|| settings.default_dock());
        dock::translate(&mut dock);
        let previews: Vec<_> = dock.iter_all_tabs().filter_map(|(_, p)| matches!(p, Pane::DraftSource(_)).then_some(*p)).collect();
        for pane in previews {
            dock::hide(&mut dock, pane);
        }
        settings.keep_detached(|p| !matches!(p, Pane::DraftSource(_)));
        dock::hide(&mut dock, Pane::Drafts);
        dock::hide(&mut dock, Pane::Preview);
        dock::hide(&mut dock, Pane::ServerSearch);
        dock::hide(&mut dock, Pane::FindFiles);
        crate::text::preview::forget_webview();
        crate::system::trace::install();
        let hosts = start
            .hosts
            .max(2)
            .max(
                dock.iter_all_tabs()
                    .filter_map(|(_, tab)| tab.host_index())
                    .map(|i| i + 1)
                    .max()
                    .unwrap_or(0),
            )
            .min(16);
        let [first, second] = start.projects;
        let project = ProjectPanel::new(first);
        let project2 = ProjectPanel::new(second);
        let mut app = Self {
            perf: std::env::var_os("TROR_PERF").map(|_| Perf::default()),
            title: String::new(),
            syntaxes: Syntaxes::new(),
            docs: Vec::new(),
            file_jobs: Default::default(),
            active: 0,
            next_id: 1,
            file_undo: Vec::new(),
            preview_doc: None,
            plugin_check: None,
            plugin_checked: false,
            english: crate::i18n::english(),
            settings,
            search: SearchState::default(),
            complete: Completion::default(),
            remotes: (0..hosts).map(|i| RemotePanel::new(i as u8)).collect(),
            project,
            project2,
            sizes: dock::Sizes {
                known: start.panel_sizes,
                ..Default::default()
            },
            zoom_acc: 0.0,
            log: Vec::new(),
            console: ConsolePanel::new(start.console_recent,start.console_book),
            term_fonts: None,
            popups_paused: false,
            popups: Vec::new(),
            closed: Vec::new(),
            close_queue: std::collections::VecDeque::new(),
            close_after_upload: std::collections::HashMap::new(),
            rename: None,
            connections: None,
            tab_orders: Vec::new(),
            dock,
            diff: DiffPanel::default(),
            db: DbPanel::new(),
            make: Default::default(),
            history: Default::default(),
            git_second: false,
            publish: Default::default(),
            journal: Default::default(),
            preview: Preview::default(),
            plugins: crate::plugins::Plugins::new(
                eframe::storage_dir("Tror").map(|dir| dir.join("plugins")),
                start.plugins_off,
            ),
            console_shown: false,
            settings_shown: false,
            logo: eframe::icon_data::from_png_bytes(include_bytes!("../../assets/tror.png"))
                .ok()
                .map(|icon| {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [icon.width as usize, icon.height as usize],
                        &icon.rgba,
                    );
                    cc.egui_ctx
                        .load_texture("tror_logo", image, egui::TextureOptions::LINEAR)
                }),
            ctx: cc.egui_ctx.clone(),
            checked: (0, false),
            goto: None,
            asking: None,
            follows: Default::default(),
            jump: Default::default(),
            navigation: Default::default(),
            language: Default::default(),
            plugin_dialog: None,
            plugin_ask: None,
            plugin_status: Vec::new(),
            plugin_peek: None,
            peek_at: None,
            mcp: None,
            mcp_error: None,
            mcp_window: false,
            plugin_access: Default::default(),
            assistant: cc.storage.and_then(|s|eframe::get_value(s, "assistant_permissions")).unwrap_or_default(),
            agent_feed: Vec::new(),
            plugin_panels: Default::default(),
            site: Default::default(),
            find_files: Default::default(),
            find_out: None,
            update: Default::default(),
            macros: Default::default(),
            macro_dialog: None,
            find: Default::default(),
            floats: Default::default(),
            manager: None,
            plugin_active: None,
            plugin_cursor: None,
            plugin_seen: Default::default(),
            decorations: Default::default(),
            plugin_decos: Default::default(),
            visual: Default::default(),
            drop_hint: None,
            scale: 0.0,
            instance: None,
            recovery: Default::default(),
            snippets: editor::snippets::Library::load(cc.storage),
            drafts: Default::default(),
            confirm: None,
            conflicts: Default::default(),
            allow_close: false,
            focus_editor: true,
            queued: Vec::new(),
            lang_filter: String::new(),
            toast: None,
            applied: None,
            capturing: None,
        };
        let (open, pinned, active) = app.settings.take_session();
        let mut top = 1;
        for (id, path) in &open {
            app.next_id = *id;
            app.open_path(path, 0.0);
            top = top.max(id + 1);
        }
        for doc in &mut app.docs {
            doc.pin_if_listed(&pinned);
        }
        crate::widgets::set_columns(app.settings.columns);
        app.next_id = app.next_id.max(top);
        app.recover();
        crate::system::update::cleanup();
        if app.settings.updates {
            app.update.rx = Some(crate::system::update::check());
        }
        if active < app.docs.len() {
            app.active = active;
        }
        for path in crate::system::instance::args() {
            app.open_arg(path);
        }
        app.instance = crate::system::instance::listen(cc.egui_ctx.clone());
        app.sync_plugin_panels();
        if let Some(report) = crate::system::crash::pending() {
            app.open_path(&report, 0.0);
            app.toast = Some((
                tr!("В прошлый раз TrorPad завершился с ошибкой. Отчёт открыт во вкладке — приложите его к сообщению на GitHub.").to_owned(),
                0.0,
            ));
        }
        app
    }

    pub(super) fn notify(&mut self, text: impl Into<String>, now: f64) {
        self.toast = Some((text.into(), now));
    }

    pub(super) fn new_doc(&mut self) {
        let taken: Vec<u32> = self
            .docs
            .iter()
            .filter(|d| d.is_new())
            .map(|d| d.untitled)
            .collect();
        let number = (1..).find(|n| !taken.contains(n)).unwrap_or(1);
        let mut doc = Document::empty(self.next_id, number);
        doc.start_as(self.settings.edit.new_eol, self.settings.edit.new_encoding == 1);
        self.next_id += 1;
        self.docs.push(doc);
        self.active = self.docs.len() - 1;
        self.focus_editor = true;
    }

    fn command(&self, id: &str) -> Action {
        match id {
            "new" => Action::New,
            "open" => Action::Open,
            "open_folder" => Action::OpenFolder,
            "project" => Action::Toggle(Pane::Project),
            "save" => Action::Save,
            "save_as" => Action::SaveAs,
            "save_all" => Action::SaveAll,
            "print" => Action::Print,
            "symbols" => Action::Navigate(String::new(),false),
            "nav_back" => Action::Travel(false),
            "nav_forward" => Action::Travel(true),
            "quick_open" => Action::Jump(""),
            "palette" => Action::Jump(">"),
            "close_tab" => Action::CloseTab(self.active),
            "reopen" => Action::Reopen,
            "next_tab" => Action::NextTab,
            "prev_tab" => Action::PrevTab,
            "find" => Action::Find,
            "replace" => Action::Replace,
            "find_next" => Action::FindNext,
            "find_prev" => Action::FindPrev,
            "goto" => Action::GotoLine,
            "duplicate_line" => Action::Edit("duplicate_line"),
            "delete_line" => Action::Edit("delete_line"),
            "line_up" => Action::Edit("line_up"),
            "line_down" => Action::Edit("line_down"),
            "upper" => Action::Edit("upper"),
            "lower" => Action::Edit("lower"),
            "trim" => Action::Edit("trim"),
            "bookmark" => Action::Edit("bookmark"),
            "bookmark_next" => Action::Edit("bookmark_next"),
            "bookmark_prev" => Action::Edit("bookmark_prev"),
            "fold" => Action::Fold(0),
            "unfold" => Action::Fold(1),
            "fold_all" => Action::Fold(2),
            "unfold_all" => Action::Fold(3),
            "wrap" => Action::ToggleWrap,
            "visual" => Action::ToggleVisual,
            "theme" => Action::ToggleTheme,
            "settings" => Action::Show(Pane::Settings),
            "hosts" => Action::Toggle(Pane::Hosts),
            "console" => Action::Toggle(Pane::Console),
            "snippets" => Action::Toggle(Pane::Snippets),
            "drafts" => Action::Toggle(Pane::Drafts),
            "plugin_access" => Action::Toggle(Pane::PluginAccess),
            "log" => Action::Toggle(Pane::Log),
            "server_search" => Action::FindFiles,
            "db" => Action::Toggle(Pane::Db),
            "make" => Action::Toggle(Pane::Make),
            "compare" => Action::Compare,
            "help" => Action::Help(false),
            "compare_server" => Action::CompareServer,
            "find_files" => Action::FindFiles,
            "macro_record" => Action::MacroRecord,
            "macro_play" => Action::MacroPlay,
            _ => Action::Preview,
        }
    }

    fn palette(&self) -> Palette {
        self.settings.palette()
    }

    fn modal_open(&self) -> bool {
        self.goto.is_some()
            || self.jump.open
            || self.plugin_dialog.is_some()
            || self.assistant.pending()
            || self.plugin_ask.is_some()
            || self.mcp_window
            || self.macro_dialog.is_some()
            || self.rename.is_some()
            || self.connections.is_some()
            || self.confirm.is_some()
            || self.remotes.iter().any(|r| r.modal_open())
            || self.console.modal_open()
            || self.project.modal_open()
            || self.db.modal_open()
    }
}

struct FindWindow {
    pub scope: usize,
    pub files: bool,
    pub anchor: Option<egui::Rect>,
    pub focus: bool,
    moved: bool,
    height: f32,
    resize_start: Option<f32>,
    content: f32,
    placed: Option<egui::Pos2>,
    alpha: Option<u8>,
    focused: bool,
    on_top: Option<bool>,
    owned: bool,
    tries: u8,
}

impl FindWindow {
    fn window_alpha(focused: bool, transparency: f32) -> u8 {
        if focused {
            return 255;
        }
        ((100.0 - transparency) * 255.0 / 100.0).round() as u8
    }
}

impl Default for FindWindow {
    fn default() -> Self {
        Self {
            scope: 0,
            files: false,
            anchor: None,
            focus: false,
            moved: false,
            height: 460.0,
            resize_start: None,
            content: 0.0,
            placed: None,
            alpha: None,
            focused: false,
            on_top: None,
            owned: false,
            tries: 0,
        }
    }
}

type UpdateCheck = std::sync::mpsc::Receiver<Result<Vec<crate::plugins::catalog::Entry>, String>>;

impl TrorApp {
    fn check_plugin_updates(&mut self, now: f64) {
        if self.plugin_check.is_none() && self.settings.plugin_updates && !self.plugin_checked {
            self.plugin_checked = true;
            self.plugin_check = Some(crate::plugins::catalog::load());
        }
        let Some(rx) = &self.plugin_check else {
            return;
        };
        let Ok(result) = rx.try_recv() else {
            return;
        };
        self.plugin_check = None;
        let Ok(list) = result else {
            return;
        };
        let installed = self
            .plugins
            .dir
            .as_deref()
            .map(crate::plugins::wasm::manifests)
            .unwrap_or_default();
        let names: Vec<String> = list
            .iter()
            .filter(|entry| {
                entry.available() && installed
                    .iter()
                    .filter_map(|(_, m)| m.as_ref().ok())
                    .any(|m| m.id == entry.id && entry.newer_than(&m.version))
            })
            .map(|entry| entry.name.clone())
            .collect();
        if !names.is_empty() {
            self.notify(
                tf!(
                    "Есть обновления плагинов: {} — Плагины → Управление плагинами",
                    "Plugin updates available: {} — Plugins → Manage plugins",
                    names.join(", ")
                ),
                now,
            );
        }
    }

    fn plugin_manager(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(manager) = &mut self.manager else { return };
        let (close, changed, access) = manager.show(ctx, pal, &mut self.plugins, &mut self.settings, &self.log);
        if let Some(folder) = access {
            self.plugin_access.select(folder);
            self.queued.push(Action::Show(Pane::PluginAccess));
        }
        if close {
            self.manager = None;
        }
        if changed {
            self.plugin_decos.clear();
            self.decorations.clear();
            self.plugin_active = None;
            self.sync_plugin_panels();
        }
    }

    fn open_scm(&mut self) {
        let plugin = self.plugins.workers().find(|(_,w)| w.id()=="git").map(|(i,_)| i);
        if let Some(plugin) = plugin {
            self.open_plugin_panel(plugin,0);
        } else {
            self.manager = Some(plugins::Manager::default());
        }
    }
}
