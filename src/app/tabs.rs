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

    fn file_trail(ui: &mut Ui, doc: &Document, pal: &Palette, restored: bool, actions: &mut Vec<Action>) {
        use crate::widgets::{self, Icon};
        let (host, full) = if let Some((profile, path)) = &doc.remote {
            (Some(profile.as_str()), path.clone())
        } else if let Some(path) = &doc.path {
            (None, path.display().to_string())
        } else {
            return;
        };
        let parts: Vec<_> = full.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
        let Some((file, dirs)) = parts.split_last() else { return };
        let tip = host.map_or_else(|| full.clone(), |name| format!("{name}  ·  {full}"));
        let font = FontId::proportional(12.5);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::hover());
        let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(7.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)));
        row.set_clip_rect(row.clip_rect().intersect(rect));
        let ui = &mut row;
        ui.spacing_mut().item_spacing.x = 5.0;
        let badge = if restored && ui.available_width() > 270.0 { 80.0 } else { 0.0 };
        let related = ui.available_width() > 350.0;
        let reserve = if related { 66.0 } else { 34.0 };
        let budget = (ui.available_width() - reserve - badge).max(0.0);
        let measure = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), pal.text).size().x;
        let file_width = measure(file);
        let host_width = host.map_or(0.0, |h| measure(h).min(budget * 0.35));
        let mut rest = budget - host_width - file_width - if host.is_some() { 22.0 } else { 0.0 };
        let mut first = dirs.len();
        for dir in dirs.iter().rev() {
            let cost = measure(dir) + 22.0;
            if cost > rest {
                break;
            }
            first -= 1;
            rest -= cost;
        }
        if first > 0 && rest < 42.0 && first < dirs.len() {
            first += 1;
        }
        if let Some(name) = host && host_width > 22.0 {
            ui.add_sized([host_width, 22.0], egui::Label::new(RichText::new(name).font(font.clone()).color(pal.accent)).truncate())
                .on_hover_text(&tip);
            ui.label(RichText::new("›").color(pal.faint));
        }
        if first > 0 && ui.available_width() > file_width + 78.0 {
            ui.menu_button("…", |ui| {
                for (i, part) in dirs[..first].iter().enumerate() {
                    if ui.button(*part).clicked() {
                        let sep = if full.contains('\\') { "\\" } else { "/" };
                        let root = if full.starts_with('/') { "/" } else { "" };
                        ui.ctx().copy_text(format!("{root}{}", dirs[..=i].join(sep)));
                        ui.close();
                    }
                }
            }).response.on_hover_text(&tip);
        }
        for dir in &dirs[first..] {
            if ui.available_width() < file_width + 55.0 { break; }
            ui.label(RichText::new(*dir).font(font.clone()).color(pal.subtext)).on_hover_text(&tip);
            ui.label(RichText::new("›").color(pal.faint));
        }
        let room = (ui.available_width() - reserve - badge).max(1.0);
        ui.allocate_ui_with_layout(egui::vec2(room, 24.0), Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(*file).font(font).color(pal.text)).truncate()).on_hover_text(tip);
        });
        if badge > 0.0 {
            ui.label(RichText::new(tr!("Черновик")).small().color(pal.accent));
        }
        if related && widgets::icon_hint(ui, pal, Icon::Branch, tr!("Связанные файлы")).clicked() {
            actions.push(Action::Related(doc.id));
        }
        if widgets::icon_hint(ui, pal, Icon::Copy, tr!("Скопировать путь")).clicked() {
            ui.ctx().copy_text(full);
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
        if ui.available_height() > 95.0 {
            Self::file_trail(ui, &self.docs[index], pal, self.drafts.restored(&self.docs[index]), actions);
        }
        if let Some(stream) = self.follows.get_mut(&id) {
            let panel = self.remotes.iter_mut().find(|p| stream.on_host(p.journal_host()));
            let profile = panel.as_ref().and_then(|p| p.selected_profile());
            if let Some((path, line)) = stream.toolbar(ui, pal, &self.docs[index], profile)
                && let Some(panel) = panel
            {
                if let Some(doc) = self.docs.iter().find(|d| stream.is_source(d, &path)) {
                    actions.push(Action::Goto(doc.id, line));
                } else {
                    panel.open_remote_at(path, Some(line));
                }
            }
        }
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
            self.file_bar(ui, Some(id), pal, actions);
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
                    remote_symbol:files::navigation::remote_symbol,
                    syn: &self.syntaxes,
                    pal,
                    focus,
                    wrap,
                    font_size,
                    line_spacing,
                    edit: self.settings.edit,
                    macros: &mut self.macros,
                    snippets: &mut self.snippets,
                    complete: &mut self.complete,
                    decos: self
                        .decorations
                        .get(&id)
                        .map(|v| v.as_slice())
                        .unwrap_or(&[]),
                },
            );
            if self.snippets.take_selection(ui.ctx(), &self.docs[index]) {
                actions.push(Action::Show(Pane::Snippets));
            }
            if let Some(word)=ui.ctx().data_mut(|d|d.remove_temp::<String>(egui::Id::unique(("tror_symbol",id)))) {
                actions.push(Action::Navigate(word,true));
            }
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
                    remote_symbol:files::navigation::remote_symbol,
                syn: &self.syntaxes,
                pal,
                focus: false,
                wrap,
                font_size,
                line_spacing,
                edit: self.settings.edit,
                macros: &mut macros,
                snippets: &mut self.snippets,
                complete: &mut complete,
                decos: self
                    .decorations
                    .get(&id)
                    .map(|v| v.as_slice())
                    .unwrap_or(&[]),
            },
        );
        if self.snippets.take_selection(ui.ctx(), &self.docs[index]) {
            actions.push(Action::Activate(index));
            actions.push(Action::Show(Pane::Snippets));
        }
        if let Some(word)=ui.ctx().data_mut(|d|d.remove_temp::<String>(egui::Id::unique(("tror_symbol",id)))) {
            actions.push(Action::Activate(index));
            actions.push(Action::Navigate(word,true));
        }
        if ui.memory(|m| m.has_focus(editor::editor_id(id))) {
            actions.push(Action::Activate(index));
        }
    }

    pub(super) fn log_pane(&mut self, ui: &mut Ui, pal: &Palette) {
        use crate::system::trace::Kind;
        let filter_id = egui::Id::unique("tror_log_filter");
        let mut mode: u8 = ui.ctx().data(|d| d.get_temp(filter_id)).unwrap_or(0);
        let errors = self.log.iter().filter(|(_, k)| matches!(k, Kind::Error)).count();
        let transfers: Vec<_> = self.remotes.iter().filter_map(|r| r.transfer_status()).collect();
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            let chips = [
                (0u8, tr!("Всё").to_owned()),
                (1, if errors > 0 { tf!("Ошибки · {errors}", "Errors · {errors}") } else { tr!("Ошибки").to_owned() }),
                (2, if transfers.is_empty() { tr!("Передачи").to_owned() } else { tf!("Передачи · {}", "Transfers · {}", transfers.len()) }),
                (3, tr!("Обмен с сервером").to_owned()),
            ];
            for (id, label) in chips {
                if crate::widgets::chip(ui, pal, mode == id, None, &label).clicked() {
                    mode = id;
                }
            }
            let room = ui.available_width();
            let buttons = |ui: &mut Ui, log: &mut Vec<(String, crate::system::trace::Kind)>| {
                if ui.add(Button::new(tr!("Очистить"))).clicked() {
                    log.clear();
                }
                if ui.add(Button::new(tr!("Копировать всё"))).clicked() {
                    let text: Vec<&str> = log.iter().map(|(t, _)| t.as_str()).collect();
                    ui.ctx().copy_text(text.join("\n"));
                }
            };
            if room > 230.0 {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(8.0);
                    buttons(ui, &mut self.log);
                });
            } else {
                buttons(ui, &mut self.log);
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(filter_id, mode));
        ui.add_space(4.0);
        if mode == 2 && transfers.is_empty() && !self.log.iter().any(|(_, k)| matches!(k, Kind::Transfer)) {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.label(RichText::new(tr!("Передач пока не было. Здесь будут скачивания и загрузки всех хостов.")).small().color(pal.faint));
            });
        }
        if mode != 1 && mode != 3 && !transfers.is_empty() {
            for (text, fraction, waiting, failed) in &transfers {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.spinner();
                    ui.label(RichText::new(text).small());
                    if let Some(f) = fraction {
                        ui.add(egui::ProgressBar::new(*f).desired_width(140.0).desired_height(6.0));
                        ui.label(RichText::new(format!("{}%", (f * 100.0) as u32)).small().color(pal.subtext));
                    }
                    if *waiting > 0 {
                        ui.label(RichText::new(tf!("ещё {waiting}", "{waiting} more")).small().color(pal.faint));
                    }
                    if *failed > 0 {
                        ui.label(RichText::new(tf!("ошибок: {failed}", "failed: {failed}")).small().color(pal.warn));
                    }
                });
            }
            ui.add_space(4.0);
        }
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, pal.base);
        let font = FontId::monospace(12.5);
        let [server, client, error, info] = self.settings.log_colors();
        let mut job = egui::text::LayoutJob::default();
        let wanted = |kind: &Kind| match mode {
            1 => matches!(kind, Kind::Error),
            2 => matches!(kind, Kind::Transfer),
            3 => matches!(kind, Kind::Server | Kind::Client),
            _ => true,
        };
        let mut first = true;
        for (text, kind) in self.log.iter().filter(|(_, k)| wanted(k)) {
            let color = match kind {
                Kind::Server => server,
                Kind::Client => client,
                Kind::Error => error,
                Kind::Transfer if text.contains("  ✕ ") => error,
                Kind::Transfer => pal.text,
                Kind::Info => info,
            };
            if !first {
                job.append("\n", 0.0, egui::TextFormat::simple(font.clone(), color));
            }
            first = false;
            let (stamp, body) = text.split_at(text.find("  ").unwrap_or(0));
            job.append("  ", 0.0, egui::TextFormat::simple(font.clone(), pal.faint));
            job.append(stamp, 0.0, egui::TextFormat::simple(font.clone(), pal.faint));
            job.append(body, 0.0, egui::TextFormat::simple(font.clone(), color));
        }
        let tail = ui.make_persistent_id("tror_log_tail");
        let galley = ui.painter().layout_job(job);
        let mut scroll = ScrollArea::both()
            .id_salt("tror_log")
            .auto_shrink(false)
            .stick_to_bottom(true);
        let (pinned, bar) = ui.data(|d| d.get_temp::<(bool, f32)>(tail)).unwrap_or((true, 0.0));
        if pinned {
            scroll = scroll.vertical_scroll_offset((galley.size().y - rect.height() + bar).max(0.0));
        }
        let out = scroll.show(ui, |ui| {
            ui.add(egui::Label::new(galley).extend());
        });
        let pinned = out.state.clamped_offset().y + out.inner_rect.height() >= out.content_size.y - 0.5;
        ui.data_mut(|d| d.insert_temp(tail, (pinned, (rect.height() - out.inner_rect.height()).max(0.0))));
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
        if let Pane::DraftSource(id) = *tab {
            return self.drafts.source_title(id).into();
        }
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
        if !doc.tag().is_empty() {
            job.append(
                doc.tag(),
                6.0,
                egui::TextFormat {
                    font_id: FontId::proportional(size - 2.0),
                    color: pal.faint,
                    valign: Align::Center,
                    ..Default::default()
                },
            );
        }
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
                let location=side.show(ui, |ui| app.console.ui(ui, &pal, dark, font_size, &prefs)).inner;
                app.settings.remember_console(&app.console);
                if let Some((host,path,line))=location{actions.push(Action::SourceLine(host,path,line));}
            }
            Pane::FileHistory => {
                side.show(ui, |ui| app.history.ui(ui, &pal, &mut app.docs, &app.remotes, app.active, actions));
            }
            Pane::Publish => {
                side.show(ui, |ui| app.publish.ui(ui, &pal, &app.remotes));
            }
            Pane::WorkLog => {
                side.show(ui, |ui| {
                    ui.add_space(6.0);
                    ScrollArea::vertical().show(ui, |ui| {
                        if ui.add(crate::widgets::secondary(tr!("Выкладка и откат"), &pal)).clicked() {
                            actions.push(Action::Show(Pane::Publish));
                        }
                        if app.publish.history_buttons(ui, &pal, &app.remotes) {
                            actions.push(Action::Show(Pane::Publish));
                        }
                        app.journal.ui(ui, &pal, &app.docs, app.active, actions);
                    });
                });
            }
            Pane::Snippets => {
                let doc = app.docs.get_mut(app.active).filter(|d| !app.visual.contains_key(&d.id));
                if side.show(ui, |ui| app.snippets.ui(ui, &pal, doc, &app.syntaxes.names)).inner {
                    app.focus_editor = true;
                    app.complete.close();
                }
            }
            Pane::Drafts => {
                side.show(ui, |ui| app.drafts.ui(ui, &pal, &app.docs, &app.remotes, actions));
            }
            Pane::DraftSource(id) => app.drafts.original(ui, &pal, id),
            Pane::PluginAccess => {
                side.show(ui, |ui| app.plugin_access.ui(ui, &pal, app.plugins.network()));
            }
            Pane::Log => app.log_pane(ui, &pal),
            Pane::ServerSearch => {
                side.show(ui, |ui| app.remotes[0].search_ui(ui, &pal));
            }
            Pane::Navigation => {
                side.show(ui, |ui| app.navigation.ui(ui,&pal,actions));
            }
            Pane::FindFiles => {}
            Pane::Settings => {
                app.settings_shown = true;
                let (note, arrange) = app.settings.ui(ui, &pal, &mut app.capturing);
                if arrange {
                    actions.push(Action::ApplyLayout);
                }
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
            Pane::Make => {
                let root = app.project.root().map(std::path::Path::to_path_buf);
                side.show(ui, |ui| app.make.ui(ui, &pal, root.as_deref()));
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

const TABS_SCOPE: usize = usize::MAX;
const FIND_TITLE: &str = "Поиск — TrorPad";

impl TrorApp {
    pub(super) fn find_popup(&mut self, ctx: &egui::Context, pal: &Palette, actions: &mut Vec<Action>) {
        let anchor = self.find.anchor;
        let id = egui::ViewportId::from_hash_of("tror_find_window");
        let find = &mut self.find;
        if !self.search.open && !find.files {
            find.alpha = None;
            find.focused = false;
            find.on_top = None;
            find.owned = false;
            find.content = 0.0;
            find.resize_start = None;
            find.anchor = None;
            find.placed = None;
            find.moved = false;
            return;
        }
        let app_focused = ctx.input(|i| i.viewport().focused).unwrap_or(true) || find.focused;
        if !owner::OWNED && find.on_top != Some(app_focused) {
            find.on_top = Some(app_focused);
            let level = if app_focused { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
            ctx.send_viewport_cmd_to(id, ViewportCommand::WindowLevel(level));
        }
        let width: f32 = if find.files { 600.0 } else { 540.0 };
        let results = match find.scope {
            DB_SCOPE => true,
            0 | 1 | TABS_SCOPE => self.find_files.has_hits(),
            n => self.remotes.get(n - 2).is_some_and(|r| r.has_hits()),
        };
        let find = &mut self.find;
        let results = results || self.site.links.is_some();
        let resizing = find.files && results;
        if !resizing {
            find.resize_start = None;
        }
        let minimum = if resizing && (find.scope == DB_SCOPE || self.site.links.is_some()) { 340.0 } else if resizing { (find.content + 56.0).clamp(340.0, 1200.0) }
            else if find.files { find.content.max(48.0) } else { self.search.bar_height() };
        let root = ctx.input(|i| i.viewport().inner_rect);
        let mut limit = 1400.0_f32;
        if let Some(root) = root {
            let area = anchor.unwrap_or(egui::Rect::from_min_size(egui::Pos2::ZERO, root.size()));
            let pos = root.min + area.right_top().to_vec2() + egui::vec2(-width - 12.0, 8.0);
            #[cfg(windows)]
            let pos = {
                let origin = if find.moved {
                    ctx.input(|i| i.raw.viewports.get(&id).and_then(|v| v.inner_rect)).map_or(pos, |r| r.min)
                } else {
                    pos
                };
                let (fitted, room) = owner::search_position(origin, egui::vec2(width, minimum.max(98.0)), ctx.pixels_per_point(), find.moved);
                limit = limit.min(room);
                fitted
            };
            if !find.moved && find.placed.is_none_or(|p| (p - pos).length() > 1.0) {
                find.placed = Some(pos);
            }
        }
        limit = limit.max(minimum);
        let height = if resizing { find.height.clamp(minimum, limit) } else { minimum };
        #[cfg(windows)]
        let height = find.resize_start.unwrap_or(height);
        let mut builder = egui::ViewportBuilder::default()
            .with_title(tr!(FIND_TITLE))
            .with_decorations(false)
            .with_resizable(cfg!(windows) && resizing)
            .with_taskbar(false)
            .with_transparent(!owner::NATIVE_ALPHA)
            .with_inner_size([width, height])
            .with_window_level(if owner::OWNED { egui::WindowLevel::Normal } else { egui::WindowLevel::AlwaysOnTop });
        #[cfg(windows)]
        {
            builder = builder
                .with_min_inner_size([width, if resizing { minimum } else { 1.0 }])
                .with_max_inner_size([width, limit]);
        }
        if !find.moved && let Some(pos) = find.placed {
            builder = builder.with_position(pos);
        }
        let pal = *pal;
        let mut render = |ui: &mut Ui, class: egui::ViewportClass| {
            let ctx = ui.ctx().clone();
            let before = self.search.bar_height();
            let focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
            self.find.focused = focused;
            if !self.find.owned {
                self.find.owned = owner::adopt(tr!(FIND_TITLE));
            }
            if std::mem::take(&mut self.find.focus) {
                self.find.tries = 30;
            }
            if self.find.tries > 0 {
                if focused {
                    self.find.tries = 0;
                } else {
                    self.find.tries -= 1;
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    ctx.request_repaint_after(std::time::Duration::from_millis(30));
                }
            }
            let alpha = super::FindWindow::window_alpha(focused, self.settings.search_transparency);
            if self.find.alpha != Some(alpha) && owner::set_alpha(tr!(FIND_TITLE), alpha) {
                self.find.alpha = Some(alpha);
            }
            self.shortcuts(&ctx, actions);
            let opacity = if owner::NATIVE_ALPHA { 1.0 } else { f32::from(alpha) / 255.0 };
            CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(pal.mantle.gamma_multiply(opacity))
                        .stroke(Stroke::new(1.0, pal.border.gamma_multiply(opacity)))
                        .inner_margin(if self.find.files {
                            Margin { left: 8, right: 8, top: 8, bottom: 12 }
                        } else {
                            Margin::symmetric(8, crate::text::search::BAR_MARGIN)
                        }),
                )
                .show(ui, |ui| {
                    if opacity < 1.0 {
                        ui.multiply_opacity(opacity);
                    }
                    let drag = ui.interact(ui.max_rect().expand2(egui::vec2(8.0, 9.0)), ui.scope_id().with("tror_find_drag"), Sense::click_and_drag());
                    if drag.drag_started() {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        self.find.moved = true;
                    }
                    if drag.double_clicked() {
                        self.find.moved = false;
                        self.find.placed = None;
                    }
                    let content = ui
                        .scope(|ui| {
                            if self.find.files {
                                self.files_search(ui, &pal, actions);
                            } else {
                                let range = self.docs.get(self.active).map(|d| d.selection());
                                match self.search.bar(ui, &pal, range.map(|r| (r.start, r.end))) {
                                    crate::text::search::BarOut::Keep => {}
                                    crate::text::search::BarOut::Close => actions.push(Action::CloseSearch),
                                    crate::text::search::BarOut::Files => actions.push(Action::FindFiles),
                                }
                            }
                        })
                        .response
                        .rect;
                    if self.find.files && !results {
                        let used = (content.height() + 22.0).ceil();
                        if (used - self.find.content).abs() > 0.5 {
                            self.find.content = used;
                            ctx.request_repaint_of(egui::ViewportId::ROOT);
                        }
                    }
                    if self.find.files && results {
                        let rect = ctx.content_rect();
                        let grip = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.bottom() - 7.0), egui::vec2(rect.width() - 18.0, 10.0));
                        let handle = ui.interact(grip, ui.scope_id().with("tror_find_grip"), Sense::drag());
                        let color = if handle.hovered() || handle.dragged() { pal.subtext } else { pal.border };
                        ui.painter().with_clip_rect(ctx.content_rect()).line_segment(
                            [egui::pos2(grip.center().x - 20.0, grip.center().y), egui::pos2(grip.center().x + 20.0, grip.center().y)],
                            Stroke::new(3.0, color),
                        );
                        if handle.hovered() || handle.dragged() {
                            ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                        }
                        #[cfg(windows)]
                        {
                            if handle.drag_started() {
                                self.find.resize_start.get_or_insert(height);
                                ctx.send_viewport_cmd(ViewportCommand::BeginResize(egui::ResizeDirection::South));
                            }
                            if self.find.resize_start.is_some() {
                                self.find.height = rect.height().clamp(minimum, limit);
                            }
                        }
                        #[cfg(not(windows))]
                        if let Some(delta) = handle.total_drag_delta() {
                            let start = *self.find.resize_start.get_or_insert(rect.height());
                            let next = (start + delta.y).round().clamp(minimum, limit);
                            if (next - self.find.height).abs() > 0.5 {
                                self.find.height = next;
                                ctx.request_repaint_of(egui::ViewportId::ROOT);
                            }
                        } else {
                            self.find.resize_start = None;
                        }
                    }
                });
            if ctx.input(|i| i.viewport().close_requested()) {
                actions.push(Action::CloseSearch);
            }
            if ctx.input(|i| !i.events.is_empty()) {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            let after = self.search.bar_height();
            if class == egui::ViewportClass::Immediate && !self.find.files && before != after {
                let size = egui::vec2(width, after);
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
                return Some(size);
            }
            None
        };
        if let Some(size) = ctx.show_viewport_immediate(id, builder.clone(), &mut render) {
            ctx.show_viewport_immediate(id, builder.with_inner_size(size), render);
        }
    }

    pub(super) fn find_mode(&mut self, files: bool) {
        if files == self.find.files && (files || self.search.open) {
            return;
        }
        if files {
            let seed = self.search.has_query().then(|| self.search.query.clone());
            self.search.close();
            self.site.links = None;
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
        if self.db.site_label().is_some() {
            scopes.push((DB_SCOPE, tr!("БД").to_owned(), None));
        }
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
                self.find_mode(false);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if crate::widgets::icon_button(ui, pal, Icon::Close).on_hover_text(tr!("Закрыть (Esc)")).clicked() {
                    actions.push(Action::CloseSearch);
                }
            });
        });
        ui.add_space(6.0);
        if self.site.links.is_some() {
            self.related_ui(ui, pal);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
            ui.label(RichText::new(tr!("Где:")).small().color(pal.subtext));
            for (id, label, icon) in &scopes {
                let on = self.find.scope == *id;
                if crate::widgets::chip(ui, pal, on, *icon, label).clicked() && !on {
                    self.find.scope = *id;
                    if *id == DB_SCOPE {
                        self.find_files.show(None);
                    }
                    self.find_files.search_tabs_only(*id == TABS_SCOPE);
                    if let Some(remote) = id.checked_sub(2).and_then(|n| self.remotes.get_mut(n)) {
                        remote.seed_search(self.find_files.query());
                    }
                }
            }
        });
        ui.add_space(6.0);
        match self.find.scope {
            DB_SCOPE => self.database_search_ui(ui, pal, actions),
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
