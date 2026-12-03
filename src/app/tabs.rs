use super::*;

impl TrorApp {
    pub(super) fn doc_color(&self, doc: &Document) -> Option<Color32> {
        let key = doc.location()?;
        self.settings.tab_color(&key).map(tab_color)
    }

    pub(super) fn leaf_docs(&self, id: u64) -> Vec<u64> {
        self.tab_orders
            .iter()
            .find(|order| order.contains(&id))
            .cloned()
            .unwrap_or_else(|| vec![id])
    }

    pub(super) fn refresh_tab_orders(&mut self) {
        self.tab_orders = self
            .dock
            .iter_leaves()
            .map(|(_, leaf)| {
                leaf.tabs()
                    .iter()
                    .filter_map(|t| match t {
                        Pane::Doc(d) => Some(*d),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
    }

    pub(super) fn tab_cmd(&mut self, id: u64, cmd: TabCmd, now: f64) {
        let Some(index) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        match cmd {
            TabCmd::Close => self.close_queue.push_back(id),
            TabCmd::CloseOthers | TabCmd::CloseLeft | TabCmd::CloseRight => {
                let order = self.leaf_docs(id);
                let at = order.iter().position(|d| *d == id).unwrap_or(0);
                let ids: Vec<u64> = match cmd {
                    TabCmd::CloseLeft => order[..at].to_vec(),
                    TabCmd::CloseRight => order[at + 1..].to_vec(),
                    _ => order.into_iter().filter(|d| *d != id).collect(),
                };
                let pinned = |id: &u64| self.docs.iter().any(|d| d.id == *id && d.pinned);
                let ids: Vec<u64> = ids.into_iter().filter(|id| !pinned(id)).collect();
                self.close_queue.extend(ids);
            }
            TabCmd::Save => {
                self.save(index, now);
            }
            TabCmd::SaveAs => {
                self.save_as(index, now);
            }
            TabCmd::Rename => self.rename = Some((id, self.docs[index].title())),
            TabCmd::Color(color) => {
                if let Some(key) = self.docs[index].location() {
                    self.settings.set_tab_color(key, color);
                }
            }
            TabCmd::Pin => self.docs[index].toggle_pin(),
            TabCmd::NewGroup(split) => {
                if let Some(path) = self.dock.find_tab(&Pane::Doc(id)) {
                    let count = self.leaf_docs(id).len();
                    if count > 1 {
                        self.dock.move_tab(
                            path,
                            (path.node_path(), egui_stack::TabInsert::Split(split)),
                        );
                    }
                }
            }
            TabCmd::OtherGroup => {
                let Some(path) = self.dock.find_tab(&Pane::Doc(id)) else {
                    return;
                };
                let target = self
                    .dock
                    .iter_leaves()
                    .find(|(node, leaf)| {
                        *node != path.node_path()
                            && leaf
                                .tabs()
                                .iter()
                                .any(|t| matches!(t, Pane::Doc(_) | Pane::Welcome))
                    })
                    .map(|(node, _)| node);
                match target {
                    Some(node) => self
                        .dock
                        .move_tab(path, (node, egui_stack::TabInsert::Append)),
                    None if self.leaf_docs(id).len() > 1 => self.dock.move_tab(
                        path,
                        (
                            path.node_path(),
                            egui_stack::TabInsert::Split(egui_stack::Split::Right),
                        ),
                    ),
                    None => {}
                }
            }
            TabCmd::CompareServer => {
                self.active = index;
                self.compare_server(now);
            }
            TabCmd::Reveal => {
                if let Some(dir) = self.docs[index].path.as_ref().and_then(|p| p.parent()) {
                    let _ = preview::open_folder(dir);
                }
            }
        }
    }

    pub(super) fn drain_close_queue(&mut self) {
        while self.confirm.is_none() {
            let Some(id) = self.close_queue.pop_front() else {
                break;
            };
            if let Some(index) = self.docs.iter().position(|d| d.id == id) {
                self.request_close(index);
            }
        }
    }

    pub(super) fn doc_pane(
        &mut self,
        ui: &mut Ui,
        id: u64,
        pal: &Palette,
        actions: &mut Vec<Action>,
        modal_open: bool,
    ) {
        let Some(index) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        let active = index == self.active;
        if active && ui.ctx().viewport_id() == egui::ViewportId::ROOT {
            self.find.anchor = Some(ui.max_rect());
        }
        if crate::visual::supports(&self.docs[index]) {
            if let Some(editor) = self.visual.get_mut(&id) {
                let focus = active && !modal_open && !self.search.open && !self.find.files;
                let size = self.settings.look.font_size;
                let search = active.then_some(&mut self.search);
                editor.ui(ui, &mut self.docs[index], pal, size, focus, search);
                if let Some(text) = editor.take_notice() {
                    let now = ui.input(|i| i.time);
                    self.notify(text, now);
                }
                if !active
                    && ui.ctx().memory(|m| {
                        m.focused()
                            .is_some_and(|f| f == egui::Id::unique(("tror_visual", id)))
                    })
                {
                    actions.push(Action::Activate(index));
                }
                return;
            }
        } else {
            self.visual.remove(&id);
        }
        if active {
            self.search.leave_visual();
        }
        let look = self.settings.look();
        let (wrap, font_size, line_spacing) =
            (self.settings.wrap, look.font_size, look.line_spacing);
        if active {
            let idle = !self.search.open
                && !self.find.files
                && !self.console.focused()
                && ui.ctx().memory(|m| m.focused().is_none());
            let focus = (std::mem::take(&mut self.focus_editor) || idle) && !modal_open;
            let picked = editor::show(
                ui,
                &mut self.docs[index],
                &mut self.search,
                editor::View {
                    syn: &self.syntaxes,
                    pal,
                    focus,
                    wrap,
                    font_size,
                    line_spacing,
                    edit: self.settings.edit,
                    macros: &mut self.macros,
                    complete: &mut self.complete,
                    decos: self
                        .decorations
                        .get(&id)
                        .map(|v| v.as_slice())
                        .unwrap_or(&[]),
                },
            );
            if let Some((line, at)) = picked {
                self.gutter_pick(id, line, at);
            }
            return;
        }
        let mut search = SearchState::default();
        let mut complete = Completion::default();
        let mut macros = editor::Macro::default();
        editor::show(
            ui,
            &mut self.docs[index],
            &mut search,
            editor::View {
                syn: &self.syntaxes,
                pal,
                focus: false,
                wrap,
                font_size,
                line_spacing,
                edit: self.settings.edit,
                macros: &mut macros,
                complete: &mut complete,
                decos: self
                    .decorations
                    .get(&id)
                    .map(|v| v.as_slice())
                    .unwrap_or(&[]),
            },
        );
        if ui.memory(|m| m.has_focus(editor::editor_id(id))) {
            actions.push(Action::Activate(index));
        }
    }

    pub(super) fn log_pane(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                if ui.add(Button::new(tr!("Очистить"))).clicked() {
                    self.log.clear();
                }
                if ui.add(Button::new(tr!("Копировать всё"))).clicked() {
                    let text: Vec<&str> = self.log.iter().map(|(t, _)| t.as_str()).collect();
                    ui.ctx().copy_text(text.join("\n"));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr!("Сырой обмен с сервером: команды и ответы FTP, этапы SSH/SFTP, запросы к базе"))
                                .small()
                                .color(pal.faint),
                        )
                        .truncate(),
                    );
                });
            });
        });
        ui.add_space(2.0);
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, pal.base);
        let font = FontId::monospace(12.5);
        let [server, client, error, info] = self.settings.log_colors();
        let mut job = egui::text::LayoutJob::default();
        for (index, (text, kind)) in self.log.iter().enumerate() {
            let color = match kind {
                crate::system::trace::Kind::Server => server,
                crate::system::trace::Kind::Client => client,
                crate::system::trace::Kind::Error => error,
                crate::system::trace::Kind::Info => info,
            };
            let (stamp, body) = text.split_at(text.find("  ").unwrap_or(0));
            job.append("  ", 0.0, egui::TextFormat::simple(font.clone(), pal.faint));
            job.append(stamp, 0.0, egui::TextFormat::simple(font.clone(), pal.faint));
            job.append(body, 0.0, egui::TextFormat::simple(font.clone(), color));
            if index + 1 < self.log.len() {
                job.append("\n", 0.0, egui::TextFormat::simple(font.clone(), color));
            }
        }
        ScrollArea::both()
            .id_salt("tror_log")
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.add(egui::Label::new(job).extend());
            });
    }

    pub(super) fn compare_server(&mut self, now: f64) {
        let Some((profile, path)) = self.docs.get(self.active).and_then(|d| d.remote.clone())
        else {
            self.notify(tr!("Этот файл открыт не с сервера"), now);
            return;
        };
        match self
            .remotes
            .iter_mut()
            .find(|r| r.connected_profile() == Some(profile.as_str()))
        {
            Some(panel) => panel.compare_remote(path),
            None => self.notify(
                tf!(
                    "Подключитесь к серверу «{profile}», чтобы сравнить",
                    "Connect to \"{profile}\" to compare"
                ),
                now,
            ),
        }
    }
}

impl TrorApp {
    fn tab_menu(&mut self, ui: &mut Ui, id: u64) {
        let Some(doc) = self.docs.iter().find(|d| d.id == id) else {
            return;
        };
        ui.set_min_width(250.0);
        let keys = self.settings.shortcuts();
        let key = |name: &str| keys.label(name);
        let order = self.leaf_docs(id);
        let at = order.iter().position(|d| *d == id).unwrap_or(0);
        let location = doc.location();
        let path = doc.path.clone();
        let remote = doc.remote.clone();
        let color = location
            .as_ref()
            .and_then(|k| self.settings.tab_color(k));
        let pinned = doc.pinned;
        let mut cmd = None;
        let row = |ui: &mut Ui, text: &str, shortcut: String, enabled: bool| {
            ui.add_enabled(enabled, Button::new(text).shortcut_text(shortcut))
                .clicked()
        };
        if row(ui, tr!("Закрыть"), key("close_tab"), true) {
            cmd = Some(TabCmd::Close);
        }
        if row(ui, tr!("Закрыть остальные"), String::new(), order.len() > 1) {
            cmd = Some(TabCmd::CloseOthers);
        }
        if row(ui, tr!("Закрыть вкладки слева"), String::new(), at > 0) {
            cmd = Some(TabCmd::CloseLeft);
        }
        if row(
            ui,
            tr!("Закрыть вкладки справа"),
            String::new(),
            at + 1 < order.len(),
        ) {
            cmd = Some(TabCmd::CloseRight);
        }
        ui.separator();
        let pin = if pinned {
            tr!("Открепить вкладку")
        } else {
            tr!("Закрепить вкладку")
        };
        if row(ui, pin, String::new(), true) {
            cmd = Some(TabCmd::Pin);
        }
        ui.separator();
        if row(ui, tr!("Сохранить"), key("save"), true) {
            cmd = Some(TabCmd::Save);
        }
        if row(ui, tr!("Сохранить как…"), key("save_as"), true) {
            cmd = Some(TabCmd::SaveAs);
        }
        if row(ui, tr!("Переименовать…"), String::new(), true) {
            cmd = Some(TabCmd::Rename);
        }
        ui.separator();
        let full = match (&remote, &path) {
            (Some((_, p)), _) => Some(p.clone()),
            (None, Some(p)) => Some(p.display().to_string()),
            _ => None,
        };
        let name = doc.title();
        let dir = match (&remote, &path) {
            (Some((_, p)), _) => Some(crate::remote::parent(p)),
            (None, Some(p)) => p.parent().map(|d| d.display().to_string()),
            _ => None,
        };
        if row(
            ui,
            tr!("Копировать полный путь"),
            String::new(),
            full.is_some(),
        ) && let Some(text) = &full
        {
            ui.ctx().copy_text(text.clone());
        }
        if row(ui, tr!("Копировать имя файла"), String::new(), true) {
            ui.ctx().copy_text(name.clone());
        }
        if row(
            ui,
            tr!("Копировать путь к папке"),
            String::new(),
            dir.is_some(),
        ) && let Some(text) = &dir
        {
            ui.ctx().copy_text(text.clone());
        }
        if path.is_some()
            && remote.is_none()
            && row(ui, tr!("Показать в папке"), String::new(), true)
        {
            cmd = Some(TabCmd::Reveal);
        }
        if remote.is_some()
            && row(
                ui,
                tr!("Сравнить с версией на сервере"),
                key("compare_server"),
                true,
            )
        {
            cmd = Some(TabCmd::CompareServer);
        }
        ui.separator();
        ui.add_enabled_ui(location.is_some(), |ui| {
            ui.menu_button(tr!("Цвет вкладки"), |ui| {
                ui.set_min_width(170.0);
                for (i, (label, _)) in TAB_COLORS.iter().enumerate() {
                    let label = tr!(*label);
                    let swatch = tab_color(i as u8);
                    let response =
                        ui.selectable_label(color == Some(i as u8), format!("     {label}"));
                    let r = response.rect;
                    ui.painter().circle_filled(
                        egui::pos2(r.left() + 12.0, r.center().y),
                        5.5,
                        swatch,
                    );
                    if response.clicked() {
                        cmd = Some(TabCmd::Color(Some(i as u8)));
                    }
                }
                ui.separator();
                if ui
                    .add_enabled(color.is_some(), Button::new(tr!("Без цвета")))
                    .clicked()
                {
                    cmd = Some(TabCmd::Color(None));
                }
            });
        });
        ui.menu_button(tr!("Область вкладок"), |ui| {
            ui.set_min_width(230.0);
            let alone = order.len() < 2;
            if ui
                .add_enabled(!alone, Button::new(tr!("Новая область справа")))
                .clicked()
            {
                cmd = Some(TabCmd::NewGroup(egui_stack::Split::Right));
            }
            if ui
                .add_enabled(!alone, Button::new(tr!("Новая область снизу")))
                .clicked()
            {
                cmd = Some(TabCmd::NewGroup(egui_stack::Split::Below));
            }
            if ui.button(tr!("Переместить в другую область")).clicked() {
                cmd = Some(TabCmd::OtherGroup);
            }
        });
        if let Some(cmd) = cmd {
            self.queued.push(Action::TabCmd(id, cmd));
            ui.close();
        }
    }
}

impl TabViewer for TrorApp {
    type Tab = Pane;

    fn id(&mut self, tab: &mut Pane) -> egui::Id {
        egui::Id::unique(*tab)
    }

    fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
        dock::set_mark(dock::Mark::default());
        let Pane::Doc(id) = *tab else {
            return tab.title().into();
        };
        let Some(index) = self.docs.iter().position(|d| d.id == id) else {
            return "".into();
        };
        let doc = &self.docs[index];
        let pal = &self.palette();
        let active = index == self.active;
        dock::set_mark(dock::Mark {
            dirty: doc.dirty(),
            pinned: doc.pinned,
            accent: pal.accent,
        });
        let color = if doc.missing {
            pal.warn
        } else if active {
            pal.text
        } else {
            pal.subtext
        };
        let family = if active {
            theme::medium()
        } else {
            egui::FontFamily::Proportional
        };
        let size = self.settings.look.ui_size - 0.5;
        let mut job = egui::text::LayoutJob::default();
        job.append(
            &doc.title(),
            0.0,
            egui::TextFormat {
                font_id: FontId::new(size, family),
                color,
                valign: Align::Center,
                italics: self.preview_doc == Some(doc.id),
                strikethrough: if doc.missing {
                    Stroke::new(1.0, pal.warn)
                } else {
                    Stroke::NONE
                },
                ..Default::default()
            },
        );
        job.into()
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Pane) {
        let pal = self.palette();
        let modal_open = self.modal_open();
        let mut queue = Vec::new();
        let app = &mut *self;
        let look = app.settings.look();
        let (dark, font_size) = (look.dark, look.font_size);
        let side = Frame::new().inner_margin(Margin::symmetric(8, 0));
        let pane = *tab;
        let actions = &mut queue;
        let mut body = |ui: &mut Ui| match pane {
            Pane::Welcome => app.welcome(ui, &pal, actions),
            Pane::Doc(id) => app.doc_pane(ui, id, &pal, actions, modal_open),
            Pane::Hosts | Pane::Hosts2 | Pane::HostsN(_) => {
                let index = pane.host_index().unwrap_or(0);
                if let Some(panel) = app.remotes.get_mut(index) {
                    panel.mark_open(app.docs.iter().filter_map(|d| d.remote.as_ref()));
                    side.show(ui, |ui| panel.ui(ui, &pal));
                }
            }
            Pane::Project | Pane::Project2 => {
                let recent = app.settings.recent_projects();
                let second = pane == Pane::Project2;
                let (panel, other) = if second {
                    (&mut app.project2, &app.project)
                } else {
                    (&mut app.project, &app.project2)
                };
                panel.pair_with(other, app.settings.project_size, app.settings.project_date);
                let opts = (app.settings.project_hidden, app.settings.open_mode, app.settings.trash);
                side.show(ui, |ui| panel.ui(ui, &pal, &recent, opts));
                let (size, date) = panel.columns();
                app.settings.remember_project_columns(size, date);
            }
            Pane::Console => {
                app.console_shown = true;
                let prefs = crate::console::Prefs {
                    theme: app.settings.term_theme.clone(),
                    font: app.settings.term_font.clone(),
                    copy_select: app.settings.copy_select,
                    confirm_paste: app.settings.confirm_paste,
                };
                side.show(ui, |ui| app.console.ui(ui, &pal, dark, font_size, &prefs));
            }
            Pane::Log => app.log_pane(ui, &pal),
            Pane::ServerSearch => {
                side.show(ui, |ui| app.remotes[0].search_ui(ui, &pal));
            }
            Pane::FindFiles => {}
            Pane::Settings => {
                app.settings_shown = true;
                let note = app.settings.ui(ui, &pal, &mut app.capturing);
                if let Some(text) = note {
                    let now = ui.input(|i| i.time);
                    app.notify(text, now);
                }
            }
            Pane::Diff => {
                app.diff.configure(app.settings.diff_ignore_ws, app.settings.diff_context);
                match app.diff.ui(ui, &pal, &app.docs, dark, font_size) {
                    Some(crate::text::diff::DiffAction::Open(id, line)) => actions.push(Action::Goto(id, line)),
                    Some(crate::text::diff::DiffAction::Replace(id, range, lines)) => {
                        if let Some(doc) = app.docs.iter_mut().find(|d| d.id == id) {
                            crate::text::diff::splice(doc, range, &lines);
                        }
                    }
                    None => {}
                }
            }
            Pane::Db => {
                app.db.configure(app.settings.db_warn, &app.settings.null_text);
                app.db.ui(ui, &pal, font_size)
            }
            Pane::Preview => {}
            Pane::Plugin(key) => app.plugin_pane(ui, key, &pal),
        };
        let (min_w, min_h) = pane.min_size();
        let room = ui.available_size();
        let fixed = matches!(pane, Pane::Doc(_) | Pane::Welcome | Pane::Preview);
        if !fixed && (room.x + 0.5 < min_w || room.y + 0.5 < min_h) {
            let size = egui::vec2(room.x.max(min_w), room.y.max(min_h));
            ScrollArea::both()
                .id_salt(("tror_narrow", pane))
                .auto_shrink(false)
                .show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    let mut inner = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    inner.set_clip_rect(inner.clip_rect().intersect(ui.clip_rect()));
                    body(&mut inner);
                });
        } else {
            body(ui);
        }
        self.queued.append(&mut queue);
    }

    fn context_menu(&mut self, ui: &mut Ui, tab: &mut Pane, _path: egui_stack::TabPath) {
        if let Pane::Doc(id) = *tab {
            self.tab_menu(ui, id);
        }
    }

    fn on_tab_button(&mut self, tab: &mut Pane, response: &egui::Response) {
        let Pane::Doc(id) = *tab else {
            return;
        };
        let Some(index) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        if response.middle_clicked() && !self.docs[index].pinned && self.settings.middle_close {
            self.queued.push(Action::CloseTab(index));
        }
        if response.double_clicked() && self.preview_doc == Some(id) {
            self.preview_doc = None;
        }
        if let Some(location) = self.docs[index].location() {
            response.clone().on_hover_text(location);
        }
    }

    fn on_close(&mut self, tab: &mut Pane) -> egui_stack::tab_viewer::OnCloseResponse {
        if let Pane::Doc(id) = *tab {
            if let Some(index) = self.docs.iter().position(|d| d.id == id) {
                if self.docs[index].pinned {
                    self.queued.push(Action::TabCmd(id, TabCmd::Pin));
                } else {
                    self.queued.push(Action::CloseTab(index));
                }
            }
            return egui_stack::tab_viewer::OnCloseResponse::Ignore;
        }
        egui_stack::tab_viewer::OnCloseResponse::Close
    }

    fn tab_style_override(
        &self,
        tab: &Pane,
        global: &egui_stack::TabStyle,
    ) -> Option<egui_stack::TabStyle> {
        let Pane::Doc(id) = *tab else {
            return None;
        };
        let doc = self.docs.iter().find(|d| d.id == id)?;
        let color = self.doc_color(doc)?;
        let mut style = global.clone();
        let mix = |base: Color32, amount: f32| theme::blend(base, color, amount);
        style.inactive.bg_fill = mix(self.palette().mantle, 0.16);
        style.hovered.bg_fill = mix(self.palette().crust, 0.24);
        style.inactive_with_kb_focus.bg_fill = style.inactive.bg_fill;
        for state in [
            &mut style.active,
            &mut style.focused,
            &mut style.active_with_kb_focus,
            &mut style.focused_with_kb_focus,
        ] {
            state.bg_fill = mix(state.bg_fill, 0.22);
            state.outline_color = mix(state.outline_color, 0.5);
        }
        Some(style)
    }

    fn tab_group(&self, tab: &Pane) -> u8 {
        match tab {
            Pane::Doc(id) => self.docs.iter().any(|d| d.id == *id && d.pinned) as u8,
            _ => 0,
        }
    }

    fn close_in_tab_menu(&self, tab: &Pane) -> bool {
        !matches!(tab, Pane::Doc(_))
    }

    fn is_closeable(&self, tab: &Pane) -> bool {
        *tab != Pane::Welcome
    }

    fn scroll_bars(&self, _tab: &Pane) -> [bool; 2] {
        [false, false]
    }
}

pub(super) struct FindWindow {
    pub scope: usize,
    pub files: bool,
    pub anchor: Option<egui::Rect>,
    moved: bool,
    height: f32,
    rect: Option<egui::Rect>,
}

impl Default for FindWindow {
    fn default() -> Self {
        Self { scope: 0, files: false, anchor: None, moved: false, height: 460.0, rect: None }
    }
}

const TABS_SCOPE: usize = usize::MAX;

impl TrorApp {
    pub(super) fn find_popup(&mut self, ctx: &egui::Context, pal: &Palette, actions: &mut Vec<Action>) {
        let anchor = self.find.anchor.take();
        if !self.search.open && !self.find.files {
            self.find.rect = None;
            return;
        }
        let screen = ctx.content_rect();
        let area_rect = anchor.unwrap_or(screen);
        let width: f32 = if self.find.files { 580.0 } else { 450.0 };
        let width = width.min(screen.width() - 16.0);
        let id = egui::Id::unique("tror_find_popup");
        let mut area = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .movable(true)
            .pivot(egui::Align2::RIGHT_TOP)
            .constrain_to(screen);
        if !self.find.moved {
            area = area.current_pos(area_rect.right_top() + egui::vec2(-12.0, 8.0));
        }
        let layer = egui::LayerId::new(egui::Order::Foreground, id);
        let inside = ctx
            .memory(|m| m.focused())
            .and_then(|f| ctx.read_response(f))
            .is_some_and(|r| r.layer_id == layer);
        let hovered = self
            .find
            .rect
            .zip(ctx.pointer_hover_pos())
            .is_some_and(|(r, p)| r.contains(p));
        let faded = !inside && !hovered;
        let shown = area.show(ctx, |ui| {
            if faded {
                ui.set_opacity(0.8);
            }
            egui::Frame::new()
                .fill(pal.mantle)
                .stroke(egui::Stroke::new(1.0, pal.border))
                .corner_radius(10.0)
                .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: egui::Color32::from_black_alpha(60) })
                .inner_margin(egui::Margin { left: 6, right: 6, top: 6, bottom: if self.find.files { 12 } else { 6 } })
                .show(ui, |ui| {
                    ui.set_width(width - 14.0);
                    if self.find.files {
                        let limit = (screen.height() - 60.0).max(240.0);
                        self.find.height = self.find.height.clamp(240.0, limit);
                        ui.set_max_height(self.find.height);
                        self.files_search(ui, pal, actions);
                    } else {
                        let range = self.docs.get(self.active).map(|d| d.selection());
                        match self.search.bar(ui, pal, range.map(|r| (r.start, r.end))) {
                            crate::text::search::BarOut::Keep => {}
                            crate::text::search::BarOut::Close => actions.push(Action::CloseSearch),
                            crate::text::search::BarOut::Files => actions.push(Action::FindFiles),
                        }
                    }
                });
        });
        let rect = shown.response.rect;
        self.find.rect = Some(rect);
        if shown.response.drag_started() {
            self.find.moved = true;
        }
        if shown.response.double_clicked() {
            self.find.moved = false;
        }
        if self.find.files {
            let grip = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.bottom() - 3.0), egui::vec2(rect.width() - 40.0, 8.0));
            let handle = ctx.layer_painter(layer);
            let drag = egui::Area::new(id.with("grip"))
                .order(egui::Order::Foreground)
                .fixed_pos(grip.min)
                .show(ctx, |ui| ui.allocate_response(grip.size(), Sense::drag()))
                .inner;
            let color = if drag.hovered() || drag.dragged() { pal.subtext } else { pal.border };
            handle.line_segment(
                [egui::pos2(grip.center().x - 20.0, grip.center().y), egui::pos2(grip.center().x + 20.0, grip.center().y)],
                egui::Stroke::new(3.0, color),
            );
            if drag.hovered() || drag.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            if drag.dragged() {
                self.find.height += drag.drag_delta().y;
            }
        }
    }

    pub(super) fn find_mode(&mut self, files: bool) {
        if files == self.find.files && (files || self.search.open) {
            return;
        }
        if files {
            let seed = self.search.has_query().then(|| self.search.query.clone());
            self.search.close();
            self.find.files = true;
            self.find_files.show(seed);
        } else {
            self.find.files = false;
            let seed = Some(self.find_files.query().to_owned()).filter(|q| !q.is_empty());
            self.search.open(false, seed);
        }
    }

    fn files_search(&mut self, ui: &mut Ui, pal: &Palette, actions: &mut Vec<Action>) {
        let mut scopes: Vec<(usize, String, Option<Icon>)> = vec![(0, tr!("Проект").to_owned(), Some(Icon::Desktop))];
        if self.project2.root().is_some() {
            scopes.push((1, tr!("Проект 2").to_owned(), Some(Icon::Desktop)));
        }
        for (index, remote) in self.remotes.iter().enumerate() {
            if let Some((profile, _)) = remote.selected_profile()
                && remote.connected()
            {
                scopes.push((2 + index, profile.name.clone(), Some(Icon::Server)));
            }
        }
        scopes.push((TABS_SCOPE, tr!("Открытые вкладки").to_owned(), None));
        if self.find_files.in_tabs {
            self.find.scope = TABS_SCOPE;
        }
        if !scopes.iter().any(|s| s.0 == self.find.scope) {
            self.find.scope = 0;
        }
        ui.horizontal(|ui| {
            let mut files = true;
            crate::widgets::segmented(ui, pal, &mut files, &[(false, tr!("Документ")), (true, tr!("Файлы"))], 90.0);
            if !files {
                actions.push(Action::Find);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if crate::widgets::icon_button(ui, pal, Icon::Close).on_hover_text(tr!("Закрыть (Esc)")).clicked() {
                    actions.push(Action::CloseSearch);
                }
            });
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
            ui.label(RichText::new(tr!("Где:")).small().color(pal.subtext));
            for (id, label, icon) in &scopes {
                let on = self.find.scope == *id;
                if crate::widgets::chip(ui, pal, on, *icon, label).clicked() && !on {
                    self.find.scope = *id;
                    self.find_files.search_tabs_only(*id == TABS_SCOPE);
                    if let Some(remote) = id.checked_sub(2).and_then(|n| self.remotes.get_mut(n)) {
                        remote.seed_search(self.find_files.query());
                    }
                }
            }
        });
        ui.add_space(6.0);
        match self.find.scope {
            0 | 1 | TABS_SCOPE => {
                let root = if self.find.scope == 1 {
                    self.project2.root().map(Path::to_path_buf)
                } else {
                    self.project.root().map(Path::to_path_buf)
                };
                if let Some(out) = self.find_files.body(ui, pal, root.as_deref(), &self.docs) {
                    self.find_out = Some(out);
                }
            }
            n => {
                if let Some(remote) = self.remotes.get_mut(n - 2) {
                    remote.search_ui(ui, pal);
                }
            }
        }
    }
}
