pub mod terminal;
pub mod telnet;
pub mod mosh;
pub mod local;
pub mod make;
mod echo;
mod commands;
pub use commands::CommandBook;
use commands::Prompt;
mod view;

use std::path::PathBuf;

use eframe::egui::{
    self, Button, Color32, FontId, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit,
    Ui,
};

use crate::widgets::{dialog, dialog_button};
use crate::remote::{self, Profile, Shell, ShellCmd, ShellEvent, Store, TermProfile, TermProtocol};
use terminal::Screen;
use crate::theme::Palette;

pub struct Prefs {
    pub theme: String,
    pub font: String,
    pub copy_select: bool,
    pub confirm_paste: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Split {
    Single,
    Columns,
    Rows,
    Grid,
}

impl Split {
    fn label(self) -> &'static str {
        match self {
            Split::Single => tr!("Один сеанс"),
            Split::Columns => tr!("Рядом"),
            Split::Rows => tr!("Друг под другом"),
            Split::Grid => tr!("Сетка 2×2"),
        }
    }
}

struct Session {
    id: u64,
    profile: TermProfile,
    shell: Option<Shell>,
    connected: bool,
    host_key: Option<(String, bool)>,
    status: String,
    screen: Screen,
}

impl Session {
    fn send(&self, bytes: Vec<u8>) {
        if let Some(shell) = &self.shell
            && self.connected
        {
            let _ = shell.tx.send(ShellCmd::Input(bytes));
        }
    }

    fn title(&self) -> String {
        if self.profile.name.trim().is_empty() {
            self.profile.host.trim().to_owned()
        } else {
            self.profile.name.trim().to_owned()
        }
    }
}

pub struct ConsolePanel {
    pub store: Store,
    store_seen: u64,
    sessions: Vec<Session>,
    book: CommandBook,
    prompt: Option<Prompt>,

    active: usize,
    split: Split,
    next_id: u64,
    focused: bool,
    tabs_scroll: Option<f32>,
    tabs_overflow: bool,
    pub cwd: Option<std::path::PathBuf>,
    recent: Vec<String>,
    launch_query: String,
    launch_focus: bool,
    find: Option<String>,
    find_focus: bool,
    find_keep: bool,
    find_miss: bool,
}


fn split_icon(ui: &mut Ui, pal: &Palette, split: Split, hint: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(26.0, 24.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.hovered() {
        ui.painter().rect_filled(rect, 5.0, if response.is_pointer_button_down_on() { pal.surface_hover } else { pal.surface });
    }
    let color = if split != Split::Single {
        pal.accent
    } else if response.hovered() {
        pal.text
    } else {
        pal.subtext
    };
    let stroke = Stroke::new(1.3, color);
    let frame = Rect::from_center_size(rect.center(), egui::vec2(15.0, 12.0));
    let p = ui.painter();
    p.rect_stroke(frame, 2.0, stroke, egui::StrokeKind::Inside);
    let c = frame.center();
    match split {
        Split::Single => {}
        Split::Columns => {
            p.line_segment(
                [
                    egui::pos2(c.x, frame.top()),
                    egui::pos2(c.x, frame.bottom()),
                ],
                stroke,
            );
        }
        Split::Rows => {
            p.line_segment(
                [
                    egui::pos2(frame.left(), c.y),
                    egui::pos2(frame.right(), c.y),
                ],
                stroke,
            );
        }
        Split::Grid => {
            p.line_segment(
                [
                    egui::pos2(c.x, frame.top()),
                    egui::pos2(c.x, frame.bottom()),
                ],
                stroke,
            );
            p.line_segment(
                [
                    egui::pos2(frame.left(), c.y),
                    egui::pos2(frame.right(), c.y),
                ],
                stroke,
            );
        }
    }
    response.on_hover_text(hint)
}

impl ConsolePanel {
    pub fn follow(&mut self, root: Option<&std::path::Path>) {
        if self.cwd.as_deref() != root {
            self.cwd = root.map(|r| r.to_path_buf());
        }
    }

    pub fn new(recent: Vec<String>,book:CommandBook) -> Self {
        let path = eframe::storage_dir("Tror").map(|dir| dir.join("connections.json"));
        Self {
            store: Store::load(path),
            store_seen: Store::generation(),
            sessions: Vec::new(),
            book, prompt:None,
            active: 0,
            split: Split::Single,
            next_id: 1,
            focused: false,
            tabs_scroll: None,
            tabs_overflow: false,
            cwd: None,
            recent,
            launch_query: String::new(),
            launch_focus: false,
            find: None,
            find_focus: false,
            find_keep: false,
            find_miss: false,
        }
    }

    pub fn remember_book(&self,book:&mut CommandBook) {
        if book!=&self.book{book.clone_from(&self.book)}
    }

    pub fn recent(&self) -> &[String] {
        &self.recent
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    pub fn unfocus(&mut self) {
        self.focused = false;
        for session in &mut self.sessions {
            session.screen.blur();
        }
    }

    pub fn modal_open(&self) -> bool {
        self.prompt.is_some() || self.sessions.iter().any(|s| s.host_key.is_some())
    }

    pub fn fonts(&self) -> Vec<PathBuf> {
        let mut fonts: Vec<PathBuf> = self
            .store
            .iter::<TermProfile>()
            .chain(self.sessions.iter().map(|s| &s.profile))
            .map(|p| p.font.trim())
            .chain(self.store.iter::<Profile>().map(|p| p.term_font.trim()))
            .filter(|f| !f.is_empty())
            .map(PathBuf::from)
            .collect();
        fonts.sort();
        fonts.dedup();
        fonts
    }

    fn known(&self, profile: &TermProfile) -> Option<String> {
        self.store.known_host(&profile.address())
    }

    pub fn open_here(&mut self, profile: TermProfile, ctx: &egui::Context) {
        let same = |s: &Session| {
            s.connected
                && s.profile.protocol == profile.protocol
                && s.profile.origin == profile.origin
                && s.profile.host.trim() == profile.host.trim()
                && s.profile.port == profile.port
                && s.profile.user.trim() == profile.user.trim()
                && s.profile.jump == profile.jump
        };
        let at = self.sessions.get(self.active).filter(|s| same(s)).map(|_| self.active);
        match at.or_else(|| self.sessions.iter().position(same)) {
            Some(index) if !profile.startup.trim().is_empty() => {
                self.active = index;
                self.sessions[index].send(format!("{}\r", profile.startup.trim()).into_bytes());
            }
            _ => self.open(profile, ctx),
        }
    }

    pub fn open(&mut self, profile: TermProfile, ctx: &egui::Context) {
        self.remember(&profile);
        let id = self.next_id;
        self.next_id += 1;
        let mut session = Session {
            id,
            profile,
            shell: None,
            connected: false,
            host_key: None,
            status: String::new(),
            screen: Screen::new(),
        };
        if let Some(current) = self.sessions.get(self.active) {
            let (cols, rows) = current.screen.size();
            session.screen.resize(cols, rows);
        }
        self.connect(&mut session, ctx);
        self.sessions.push(session);
        self.active = self.sessions.len() - 1;
    }

    fn connect(&self, session: &mut Session, ctx: &egui::Context) {
        let wake = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let known = self.known(&session.profile);
        let size = session.screen.size();
        session.screen.reset();
        let place = if session.profile.protocol == TermProtocol::Local {
            format!("{} · {}", crate::console::local::program(), session.profile.host)
        } else {
            session.profile.address()
        };
        session.screen.process(
            format!(
                "\x1b[90m{} {place}…\x1b[0m\r\n",
                session.profile.protocol.label()
            )
            .as_bytes(),
        );
        session.shell = Some(match session.profile.protocol {
            TermProtocol::Ssh => remote::open_shell(
                &session.profile.ssh(),
                known,
                size,
                std::mem::take(&mut session.profile.startup),
                wake,
            ),
            TermProtocol::Telnet => crate::console::telnet::open(&session.profile, size, wake),
            TermProtocol::Mosh => crate::console::mosh::open(&session.profile, known, size, wake),
            TermProtocol::Local => crate::console::local::open(
                (!session.profile.host.is_empty()).then(|| std::path::PathBuf::from(&session.profile.host)),
                size,
                wake,
            ),
        });
        session.connected = false;
        session.host_key = None;
        session.status = tr!("подключение…").into();
    }

    fn close(&mut self, index: usize) {
        if index < self.sessions.len() {
            self.sessions.remove(index);
            if self.active >= index && self.active > 0 {
                self.active -= 1;
            }
        }
    }

    pub fn poll(&mut self) -> Vec<String> {
        if self.store_seen != Store::generation() {
            self.store_seen = Store::generation();
            self.store = Store::load(self.store.path().map(|p| p.to_path_buf()));
            self.sync_looks();
        }
        let mut notes = Vec::new();
        let mut trusted = Vec::new();
        let focus_id=self.sessions.get(self.active).map(|s|s.id);
        for session in &mut self.sessions {
            let mut events = Vec::new();
            if let Some(shell) = &session.shell {
                while let Ok(event) = shell.rx.try_recv() {
                    events.push(event);
                }
            }
            for event in events {
                match event {
                    ShellEvent::HostKey {
                        fingerprint,
                        changed,
                    } => session.host_key = Some((fingerprint, changed)),
                    ShellEvent::Connected { fingerprint } => {
                        session.connected = true;
                        if focus_id==Some(session.id) {session.screen.ask_focus();}
                        session.status.clear();
                        if let Some(fingerprint) = fingerprint {
                            trusted.push((session.profile.address(), fingerprint));
                        }
                    }
                    ShellEvent::Output(bytes) => {
                        let reply = session.screen.process(&bytes);
                        if !reply.is_empty() {
                            session.send(reply);
                        }
                    }
                    ShellEvent::Status(text) => session.status = text,
                    ShellEvent::Closed(message) => {
                        session.shell = None;
                        session.connected = false;
                        session.host_key = None;
                        session
                            .screen
                            .process(format!("\r\n\x1b[90m[{message}]\x1b[0m\r\n").as_bytes());
                        session.status = message;
                    }
                }
            }
        }
        if !trusted.is_empty() {
            let saved: Result<(), String> = trusted
                .into_iter()
                .try_for_each(|(host, print)| self.store.trust_host(host, print));
            if let Err(e) = saved {
                notes.push(tf!("Не удалось сохранить ключ: {e}", "Could not save the key: {e}"));
            }
        }
        notes
    }

    fn local_profile(&self) -> TermProfile {
        TermProfile {
            name: tr!("Локальный терминал").into(),
            protocol: TermProtocol::Local,
            host: self
                .cwd
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            ..Default::default()
        }
    }

    fn profile_action(&mut self, action: crate::widgets::ProfileAction, ctx: &egui::Context) {
        use crate::widgets::ProfileAction;
        match action {
            ProfileAction::Select(i) => {
                if let Some(profile) = self.store.get::<TermProfile>(i).cloned() {
                    self.open(profile, ctx);
                }
            }
            ProfileAction::Edit(i) => {
                let name = self.store.get::<TermProfile>(i).map(|p| p.name.clone());
                remote::ask_editor(remote::Section::Consoles, name, false);
            }
            ProfileAction::Rename(i, name) => {
                let _ = self.store.rename::<TermProfile>(i, name);
            }
            ProfileAction::Delete(i) => {
                let _ = self.store.remove::<TermProfile>(i);
            }
            ProfileAction::Add => self.open_editor(true),
        }
    }

    fn open_editor(&mut self, new: bool) {
        let current = self.sessions.get(self.active).map(|s| (s.profile.origin.clone(), s.profile.name.clone()));
        match current {
            Some((Some(host), _)) if !new => remote::ask_editor(remote::Section::Hosts, Some(host), false),
            Some((None, name)) if !new && self.store.find::<TermProfile>(&name).is_some() => {
                remote::ask_editor(remote::Section::Consoles, Some(name), false)
            }
            _ => remote::ask_editor(remote::Section::Consoles, None, new),
        }
    }

    pub fn open_named(&mut self, ctx: &egui::Context, name: &str) {
        let profile = self
            .store
            .find::<TermProfile>(name)
            .cloned()
            .or_else(|| self.store.find::<Profile>(name).map(TermProfile::from_host));
        if let Some(profile) = profile {
            self.open(profile, ctx);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, pal: &Palette, dark: bool, font_size: f32, prefs: &Prefs) -> Option<(remote::JournalHost,String,usize)> {
        let mut location=None;
        let ctx = ui.ctx().clone();
        let names: Vec<(String, String)> = self
            .store
            .iter::<TermProfile>()
            .map(|p| (p.name.clone(), p.protocol.label().to_owned()))
            .collect();
        if let Some(action) =
            crate::widgets::profile_dialogs(&ctx, pal, egui::Id::unique("tror_term_profiles"), &names)
        {
            self.profile_action(action, &ctx);
        }
        ui.add_space(4.0);
        let mut close = None;
        let mut reconnect: Option<usize> = None;
        let mut disconnect = false;
        let mut clear = false;
        let mut activate = None;
        let mut look: Option<(String, f32)> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let wide=ui.available_width()>=420.;
            let reserve = if self.tabs_overflow { 186.0 } else { 144.0 } + if wide{120.}else{0.};
            let strip_w = (ui.available_width() - reserve).max(40.0);
            let mut strip = ScrollArea::horizontal()
                .id_salt("tror_console_tabs")
                .max_width(strip_w);
            if let Some(offset) = self.tabs_scroll.take() {
                strip = strip.horizontal_scroll_offset(offset);
            }
            let strip = strip
                .auto_shrink([true, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        for (index, session) in self.sessions.iter().enumerate() {
                            let active = index == self.active;
                            let env=self.environment(&session.profile);
                            let title = if env.is_empty(){session.title()}else{format!("{env} · {}",session.title())};
                            let font = FontId::proportional(12.5);
                            let text_w = ui.fonts_mut(|f| {
                                f.layout_no_wrap(title.clone(), font.clone(), pal.text)
                                    .size()
                                    .x
                            });
                            let size = egui::vec2(text_w + 62.0, 24.0);
                            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                            let fill = if active {
                                pal.surface
                            } else if response.hovered() {
                                pal.crust
                            } else {
                                Color32::TRANSPARENT
                            };
                            ui.painter().rect_filled(rect, 6.0, fill);
                            let dot = if session.connected && env=="PROD" {crate::widgets::DANGER}
                            else if session.connected && env=="TEST" {pal.warn}
                            else if session.connected {
                                crate::widgets::ok_color(ui)
                            } else if session.shell.is_some() {
                                pal.warn
                            } else {
                                pal.faint
                            };
                            ui.painter().circle_filled(
                                egui::pos2(rect.left() + 11.0, rect.center().y),
                                3.5,
                                dot,
                            );
                            crate::widgets::paint_glyph(
                                ui.painter(),
                                egui::pos2(rect.left() + 27.0, rect.center().y),
                                if session.profile.protocol == TermProtocol::Local {
                                    crate::widgets::Icon::Desktop
                                } else {
                                    crate::widgets::Icon::Server
                                },
                                if active { pal.accent } else { pal.faint },
                            );
                            ui.painter().text(
                                egui::pos2(rect.left() + 38.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                &title,
                                font,
                                if active { pal.text } else { pal.subtext },
                            );
                            let x_rect = Rect::from_center_size(
                                egui::pos2(rect.right() - 12.0, rect.center().y),
                                egui::vec2(16.0, 16.0),
                            );
                            let x = ui.interact(
                                x_rect,
                                ui.scope_id().with(("tror_term_close", session.id)),
                                Sense::click(),
                            );
                            if x.hovered() {
                                ui.painter().rect_filled(x_rect, 4.0, pal.surface_hover);
                            }
                            let d = 3.5;
                            let c = x_rect.center();
                            let stroke =
                                Stroke::new(1.2, if x.hovered() { pal.text } else { pal.faint });
                            ui.painter().line_segment(
                                [c + egui::vec2(-d, -d), c + egui::vec2(d, d)],
                                stroke,
                            );
                            ui.painter().line_segment(
                                [c + egui::vec2(d, -d), c + egui::vec2(-d, d)],
                                stroke,
                            );
                            if x.clicked() || response.middle_clicked() {
                                close = Some(index);
                            } else if response.clicked() {
                                activate = Some(index);
                            }
                            let hint = format!(
                                "{} {}{}",
                                session.profile.protocol.label(),
                                session.profile.address(),
                                if session.status.is_empty() {
                                    String::new()
                                } else {
                                    format!(" — {}", session.status)
                                }
                            );
                            response.on_hover_text(hint);
                        }
                    });
                });
            let offset = strip.state.clamped_offset().x;
            let reach = (strip.content_size.x - strip.inner_rect.width()).max(0.0);
            self.tabs_overflow = reach > 1.0;
            if self.tabs_overflow {
                ui.spacing_mut().item_spacing.x = 0.0;
                if crate::widgets::scroll_arrow(ui, pal, false, offset > 0.5).clicked() {
                    self.tabs_scroll = Some((offset - 140.0).max(0.0));
                }
                if crate::widgets::scroll_arrow(ui, pal, true, offset < reach - 0.5).clicked() {
                    self.tabs_scroll = Some((offset + 140.0).min(reach));
                }
            }
            let plus = crate::widgets::plus_button(ui, pal, egui::vec2(24.0, 22.0))
                .on_hover_text(tr!("Новый сеанс"));
            if plus.clicked() {
                self.launch_focus = true;
            }
            egui::Popup::menu(&plus)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.set_width(300.0);
                    let height = (ui.ctx().content_rect().height() * 0.45).max(140.0);
                    if self.launcher(ui, pal, &ctx, height) {
                        ui.close();
                    }
                });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let dots = crate::widgets::dots_button(ui, pal).on_hover_text(tr!("Ещё"));
                egui::Popup::menu(&dots)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        ui.set_min_width(220.0);
                        let has = !self.sessions.is_empty();
                        if !wide {self.command_tools(ui,pal,false);}
                        self.label_menu(ui);
                        if ui.add_enabled(has, Button::new(tr!("Переподключить"))).clicked()
                        {
                            reconnect = Some(self.active);
                            ui.close();
                        }
                        if ui.add_enabled(has, Button::new(tr!("Отключить"))).clicked() {
                            disconnect = true;
                            ui.close();
                        }
                        if let Some(session) = self.sessions.get(self.active) {
                            let current = session.profile.theme.clone();
                            let size = session.profile.font_size;
                            ui.menu_button(tr!("Оформление сеанса"), |ui| {
                                ui.set_min_width(220.0);
                                ui.label(
                                    RichText::new(tr!("Цветовая схема")).small().color(pal.faint),
                                );
                                ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                    if ui
                                        .selectable_label(current.is_empty(), tr!("Как в редакторе"))
                                        .clicked()
                                    {
                                        look = Some((String::new(), size));
                                    }
                                    for scheme in crate::theme::SCHEMES {
                                        if ui
                                            .selectable_label(current == scheme.name, tr!(scheme.name))
                                            .clicked()
                                        {
                                            look = Some((scheme.name.to_owned(), size));
                                        }
                                    }
                                });
                                ui.separator();
                                let base = if size > 0.0 { size } else { font_size.round() };
                                ui.horizontal(|ui| {
                                    ui.label(tf!("Шрифт: {base:.0} px", "Font: {base:.0} px"));
                                    if ui.small_button(" − ").clicked() {
                                        look = Some((current.clone(), (base - 1.0).max(8.0)));
                                    }
                                    if ui.small_button(" + ").clicked() {
                                        look = Some((current.clone(), (base + 1.0).min(28.0)));
                                    }
                                    if size > 0.0 && ui.small_button(tr!("как в редакторе")).clicked()
                                    {
                                        look = Some((current.clone(), 0.0));
                                    }
                                });
                            });
                        }
                        ui.separator();
                        if ui.button(tr!("Настроить подключения…")).clicked() {
                            self.open_editor(false);
                            ui.close();
                        }
                    });
                if wide {self.command_tools(ui,pal,true);}
                let layout = split_icon(ui, pal, self.split, tr!("Расположение сеансов"));
                egui::Popup::menu(&layout)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        ui.set_min_width(180.0);
                        for split in [Split::Single, Split::Columns, Split::Rows, Split::Grid] {
                            if ui.selectable_label(self.split == split, split.label()).clicked() {
                                self.split = split;
                                ui.close();
                            }
                        }
                    });
                let has = !self.sessions.is_empty();
                if has && crate::widgets::icon_hint(ui, pal, crate::widgets::Icon::Eraser, tr!("Очистить экран")).clicked() {
                    clear = true;
                }
                if has
                    && crate::widgets::icon_hint(ui, pal, crate::widgets::Icon::Search, tr!("Найти в выводе"))
                        .clicked()
                {
                    if self.find.is_some() {
                        self.find_focus = true;
                    } else {
                        self.find = Some(String::new());
                        self.find_focus = true;
                    }
                }
            });
        });
        if !self.sessions.is_empty() {
            self.find_bar(ui, pal);
        }
        if let Some((theme, size)) = look {
            self.restyle(theme, size);
        }
        if let Some(index) = activate {
            self.active = index;
            self.focus_active();
        }
        if let Some(index) = close {
            self.close(index);
        }
        if let Some(session) = self.sessions.get_mut(self.active) {
            if disconnect {
                session.shell = None;
                session.connected = false;
                session.status = tr!("отключено").into();
                session
                    .screen
                    .process(tr!("\r\n\x1b[90m[отключено]\x1b[0m\r\n").as_bytes());
            }
            if clear {
                session.screen.reset();
                session.send(vec![0x0c]);
            }
        }
        if let Some(index) = reconnect.filter(|&i| i < self.sessions.len()) {
            let mut session = self.sessions.remove(index);
            self.prompt=None;
            self.connect(&mut session, &ctx);
            self.sessions.insert(index, session);
        }
        ui.add_space(2.0);
        let mut rect = ui.available_rect_before_wrap();
        if self.sessions.is_empty() {
            ui.allocate_rect(rect, Sense::hover());
            self.empty(ui, rect, pal, &ctx);
            self.focused = false;
            return None;
        }
        rect.max.y -= 20.0;
        ui.allocate_rect(rect, Sense::hover());
        self.active = self.active.min(self.sessions.len() - 1);
        let visible: Vec<usize> = match self.split {
            Split::Single => vec![self.active],
            _ => {
                let n = self.sessions.len();
                let start = if self.active < 4 { 0 } else { self.active - 3 };
                (start..n.min(start + 4)).collect()
            }
        };
        let rects = layout(rect, self.split, visible.len());
        let mut focused = false;
        let mut clicked = None;
        let mut reconnect_index = None;
        let show_labels = visible.len() > 1;
        for (slot, index) in visible.iter().enumerate() {
            let Some(&pane) = rects.get(slot) else {
                break;
            };
            let env=self.environment(&self.sessions[*index].profile);
            let session = &mut self.sessions[*index];
            let theme = if session.profile.theme.is_empty() { &prefs.theme } else { &session.profile.theme };
            let colors = crate::theme::colors(theme, pal, dark);
            let size = if session.profile.font_size > 0.0 {
                session.profile.font_size
            } else {
                font_size
            };
            let chosen = if session.profile.font.trim().is_empty() { prefs.font.trim() } else { session.profile.font.trim() };
            let family = crate::theme::term_family(chosen)
                .unwrap_or(egui::FontFamily::Monospace);
            let font = FontId::new(size, family);
            let top = if show_labels { 18.0 } else { 0.0 };
            let body = Rect::from_min_max(pane.min + egui::vec2(0.0, top), pane.max);
            if show_labels {
                let label =
                    Rect::from_min_max(pane.min, egui::pos2(pane.right(), pane.top() + top));
                ui.painter().rect_filled(label, 0.0, colors.bg);
                if ui.interact(label,egui::Id::unique(("tror_session_header",session.id)),Sense::click()).clicked(){
                    clicked=Some(*index);session.screen.ask_focus();
                }
                let color=match env.as_str(){"PROD"=>crate::widgets::DANGER,"DEV"=>crate::widgets::ok_color(ui),"TEST"=>pal.warn,_=>colors.fg};
                ui.painter().with_clip_rect(label).text(
                    label.left_center() + egui::vec2(8.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    format!("{}  {}  {}",env,session.title(),if *index==self.active{tr!("Ввод здесь")}else{""}),
                    FontId::proportional(11.5),color,
                );
            }
            let (cols, rows) = session.screen.grid(&font, ui, body);
            let dragging = ui.input(|i| i.pointer.primary_down());
            let now = ui.input(|i| i.time);
            if !dragging
                && session.screen.settle(cols, rows, now)
                && let Some(shell) = &session.shell
            {
                let _ = shell.tx.send(ShellCmd::Resize(cols, rows));
            }
            if session.screen.unsettled() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(60));
            }
            let id = egui::Id::unique(("tror_term", session.id));
            let look = terminal::Look {
                colors: &colors,
                font,
                cursor: session.connected,
                predict: session.connected && session.profile.protocol == TermProtocol::Mosh,
                active: show_labels && *index == self.active,
                copy_select: prefs.copy_select,
                confirm_paste: prefs.confirm_paste,
                links: session.profile.protocol==TermProtocol::Ssh,
                blocked: self.prompt.is_some() || !session.connected,
            };
            let terminal::Output {typed,paste,source} = session.screen.show(ui, body, id, &look);
            if let Some(text)=paste && session.connected {
                self.prompt=Some(Prompt::new(session.id,Some(text)));
            }
            if let Some((path,line))=source {
                let mut host=session.profile.ssh();
                if let Some(origin)=&session.profile.origin{host.name=origin.clone()}
                if session.profile.origin.is_none(){
                    let mut matching=self.store.iter::<Profile>().filter(|p|p.protocol==remote::Protocol::Sftp&&p.host.eq_ignore_ascii_case(&host.host)&&p.user==host.user&&p.port==host.port&&p.tune.jump==host.tune.jump);
                    if let Some(p)=matching.next() && matching.next().is_none(){host.name=p.name.clone()}
                }
                location=Some((remote::JournalHost::from(&host),path,line));
            }
            if !session.connected && session.shell.is_none() {
                if Self::lost_banner(ui, pal, body, &session.status, session.id) {
                    reconnect_index = Some(*index);
                }
            } else if !session.status.is_empty() {
                let note = Rect::from_min_size(
                    egui::pos2(body.left() + 8.0, body.bottom() - 26.0),
                    egui::vec2((body.width() - 16.0).max(10.0), 20.0),
                );
                ui.painter()
                    .rect_filled(note, 4.0, colors.bg.gamma_multiply(0.9));
                ui.painter().with_clip_rect(note).text(
                    note.left_center() + egui::vec2(6.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    &session.status,
                    FontId::proportional(12.0),
                    colors.fg.gamma_multiply(0.7),
                );
            }
            for bytes in typed {
                if self.prompt.is_none(){session.send(bytes);}
            }
            if session.screen.focused {
                focused = true;
                if *index != self.active {
                    clicked = Some(*index);
                }
            }
        }
        if let Some(index) = clicked {
            if self.active!=index {self.prompt=None;}
            self.active = index;
        }
        self.focused = focused;
        if let Some(index) = reconnect_index {
            let mut session = self.sessions.remove(index);
            self.prompt=None;
            self.connect(&mut session, &ctx);
            self.sessions.insert(index, session);
        }
        let line = Rect::from_min_max(egui::pos2(rect.left() + 6.0, rect.bottom() + 2.0), egui::pos2(rect.right() - 6.0, rect.bottom() + 20.0));
        let mut strip = ui.new_child(egui::UiBuilder::new().max_rect(line).layout(egui::Layout::left_to_right(egui::Align::Center)));
        self.status_line(&mut strip, pal);
        location
    }

    fn restyle(&mut self, theme: String, size: f32) {
        let Some(session) = self.sessions.get_mut(self.active) else {
            return;
        };
        session.profile.theme = theme.clone();
        session.profile.font_size = size;
        let name = session.profile.name.clone();
        let saved = match session.profile.origin.clone() {
            Some(host) => self.store.update::<Profile>(&host, |p| {
                p.term_theme = theme;
                p.term_font_size = size;
            }),
            None => self.store.update::<TermProfile>(&name, |p| {
                p.theme = theme;
                p.font_size = size;
            }),
        };
        match saved {
            Ok(false) => {}
            Ok(true) => self.store_seen = Store::generation(),
            Err(e) => {
                crate::system::trace::popup(tf!("Оформление не сохранено: {e}", "Appearance not saved: {e}"), false);
                self.store_seen = Store::generation();
            }
        }
    }

    fn focus_active(&mut self) {
        if let Some(session) = self.sessions.get_mut(self.active) {
            session.screen.ask_focus();
        }
    }

    pub fn dialogs(&mut self, ctx: &egui::Context, pal: &Palette) {
        if self.sessions.iter().any(|s|s.host_key.is_some()){self.prompt=None; self.host_key_dialog(ctx,pal);}
        else {self.prompt_dialog(ctx,pal)}
    }

    fn sync_looks(&mut self) {
        for session in &mut self.sessions {
            let look = match &session.profile.origin {
                Some(host) => self
                    .store
                    .find::<Profile>(host)
                    .map(|p| (p.term_theme.clone(), p.term_font.clone(), p.term_font_size)),
                None => self
                    .store
                    .find::<TermProfile>(&session.profile.name)
                    .map(|p| (p.theme.clone(), p.font.clone(), p.font_size)),
            };
            if let Some((theme, font, size)) = look {
                session.profile.theme = theme;
                session.profile.font = font;
                session.profile.font_size = size;
            }
        }
    }

    fn host_key_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(index) = self.sessions.iter().position(|s| s.host_key.is_some()) else {
            return;
        };
        let Some((fingerprint, changed)) = self.sessions[index].host_key.clone() else {
            return;
        };
        let title = self.sessions[index].title();
        let mut answer = None;
        dialog(("tror_console_host_key", self.sessions[index].id), pal).show(ctx, |ui| {
            ui.set_width(460.0);
            if changed {
                ui.label(
                    RichText::new(tf!("Ключ сервера «{title}» изменился", "The key of server \"{title}\" has changed"))
                        .size(crate::widgets::TITLE)
                        .color(pal.warn),
                );
                ui.label(
                    tr!("Сохранённый ключ этого сервера отличается от присланного. Так бывает после \
                     переустановки сервера, но так же выглядит перехват соединения."),
                );
            } else {
                crate::widgets::title(ui, pal, tf!("Новый сервер «{title}»", "New server \"{title}\""));
                ui.label(
                    tr!("К этому серверу вы подключаетесь впервые. Отпечаток его ключа (SHA-256):"),
                );
            }
            ui.add_space(4.0);
            ui.label(RichText::new(&fingerprint).monospace().size(12.0));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let accept = if changed {
                    tr!("Заменить ключ и подключиться")
                } else {
                    tr!("Доверять и подключиться")
                };
                if dialog_button(ui, pal, accept, !changed) {
                    answer = Some(true);
                }
                if dialog_button(ui, pal, tr!("Отмена"), changed) {
                    answer = Some(false);
                }
            });
        });
        let session = &mut self.sessions[index];
        match answer {
            Some(true) => {
                session.host_key = None;
                if let Some(shell) = &session.shell {
                    let _ = shell.tx.send(ShellCmd::TrustHost(true));
                }
            }
            Some(false) => {
                if let Some(shell) = &session.shell {
                    let _ = shell.tx.send(ShellCmd::TrustHost(false));
                }
                session.host_key = None;
                session.shell = None;
                session.status = tr!("подключение отменено").into();
            }
            None => {}
        }
    }
}

fn layout(rect: Rect, split: Split, count: usize) -> Vec<Rect> {
    let gap = 2.0;
    let count = count.max(1);
    match split {
        Split::Single => vec![rect],
        Split::Columns => {
            let w = (rect.width() - gap * (count as f32 - 1.0)) / count as f32;
            (0..count)
                .map(|i| {
                    Rect::from_min_size(
                        rect.min + egui::vec2(i as f32 * (w + gap), 0.0),
                        egui::vec2(w, rect.height()),
                    )
                })
                .collect()
        }
        Split::Rows => {
            let h = (rect.height() - gap * (count as f32 - 1.0)) / count as f32;
            (0..count)
                .map(|i| {
                    Rect::from_min_size(
                        rect.min + egui::vec2(0.0, i as f32 * (h + gap)),
                        egui::vec2(rect.width(), h),
                    )
                })
                .collect()
        }
        Split::Grid => {
            let columns = if count > 1 { 2 } else { 1 };
            let rows = count.div_ceil(columns);
            let w = (rect.width() - gap * (columns as f32 - 1.0)) / columns as f32;
            let h = (rect.height() - gap * (rows as f32 - 1.0)) / rows as f32;
            (0..count)
                .map(|i| {
                    let (r, c) = (i / columns, i % columns);
                    let width = if count == 3 && r == 1 {
                        rect.width()
                    } else {
                        w
                    };
                    Rect::from_min_size(
                        rect.min + egui::vec2(c as f32 * (w + gap), r as f32 * (h + gap)),
                        egui::vec2(width, h),
                    )
                })
                .collect()
        }
    }
}

pub fn test_terminal(profile: &TermProfile, known: Option<String>) -> Result<String, String> {
    use std::io::Read;
    use std::net::ToSocketAddrs;
    let started = std::time::Instant::now();
    crate::system::trace::client(format!(
        "[TEST] {} {} as {}",
        profile.protocol.label(),
        profile.address(),
        profile.user.trim()
    ));
    let result = match profile.protocol {
        TermProtocol::Local => Ok(local::program()),
        TermProtocol::Telnet => (|| {
            let address = profile
                .address()
                .to_socket_addrs()
                .map_err(|e| tf!("не удалось найти хост: {e}", "could not resolve the host: {e}"))?
                .next()
                .ok_or(tr!("не удалось найти хост"))?;
            let mut stream = std::net::TcpStream::connect_timeout(&address, remote::connect_timeout())
                .map_err(|e| tf!("нет соединения: {e}", "no connection: {e}"))?;
            stream
                .set_read_timeout(Some(std::time::Duration::from_millis(1500)))
                .ok();
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let text: String = String::from_utf8_lossy(&buf[..n])
                .chars()
                .filter(|c| !c.is_control() || *c == '\n')
                .collect();
            let line = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && l.chars().all(|c| (c as u32) < 0xfffd))
                .unwrap_or("")
                .chars()
                .take(80)
                .collect::<String>();
            Ok(if line.is_empty() {
                tr!("порт открыт, сервер принял соединение").to_owned()
            } else {
                tf!("порт открыт, сервер ответил: «{line}»", "port open, the server replied: \"{line}\"")
            })
        })(),
        TermProtocol::Ssh => remote::ssh_probe(&profile.ssh(), known.as_deref())
            .map(|(_, note)| tf!("вход выполнен{note}", "logged in{note}")),
        TermProtocol::Mosh => remote::ssh_probe(&profile.ssh(), known.as_deref()).and_then(|(session, note)| {
            let server = if profile.mosh_server.trim().is_empty() {
                "mosh-server"
            } else {
                profile.mosh_server.trim()
            };
            let mut channel = session.channel_session().map_err(|e| e.to_string())?;
            channel
                .exec(&format!("command -v {server} || which {server}"))
                .map_err(|e| e.to_string())?;
            let mut out = String::new();
            let _ = channel.read_to_string(&mut out);
            let _ = channel.wait_close();
            let path = out.lines().next().unwrap_or("").trim().to_owned();
            if path.is_empty() {
                Err(tf!("вход по SSH выполнен, но {server} на сервере не найден — установите пакет mosh", "logged in over SSH, but {server} was not found on the server — install the mosh package"
                ))
            } else {
                Ok(tf!("вход выполнен, найден {path}{note}", "logged in, found {path}{note}"))
            }
        }),
    };
    remote::timed(started, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_layouts_cover_the_area() {
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(802.0, 402.0));
        let cols = layout(rect, Split::Columns, 2);
        assert_eq!(cols.len(), 2);
        assert_eq!(cols[0].width(), 400.0);
        assert_eq!(cols[1].left(), 402.0);
        let grid = layout(rect, Split::Grid, 4);
        assert_eq!(grid[3].min, egui::pos2(402.0, 202.0));
        let three = layout(rect, Split::Grid, 3);
        assert_eq!(three[2].width(), 802.0);
    }
}
