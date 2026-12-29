use super::*;
use crate::widgets::{Icon, ProfileAction, icon_hint};

impl RemotePanel {
    pub fn mark_open<'a>(&mut self, open: impl Iterator<Item = &'a (String, String)>) {
        let Some(profile) = self.conn.as_ref().map(|c| c.profile.clone()) else {
            self.open_files.clear();
            return;
        };
        self.open_files = open
            .filter(|(p, _)| *p == profile)
            .map(|(_, path)| path.clone())
            .collect();
    }

    pub fn ui(&mut self, ui: &mut Ui, pal: &Palette) {
        self.area = ui.max_rect();
        ui.take_available_width();
        ui.add_space(8.0);
        if self.conn.is_none() {
            self.profiles_view(ui, pal);
        } else {
            self.connection_bar(ui, pal);
            if self.connected {
                ui.add_space(4.0);
                self.path_bar(ui, pal);
                ui.add_space(4.0);
                let field = ui.add(
                    TextEdit::singleline(&mut self.filter)
                        .hint_text(tr!("Фильтр по имени"))
                        .margin(egui::Margin::symmetric(8, 4))
                        .min_size(egui::vec2(0.0, 24.0))
                        .align(egui::Align2::LEFT_CENTER)
                        .desired_width(f32::INFINITY),
                );
                if (field.has_focus() || field.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Escape))
                {
                    self.filter.clear();
                }
                ui.add_space(2.0);
                self.listing(ui, pal);
            }
        }
        self.footer(ui, pal);
    }

    fn profile_action(&mut self, ctx: &egui::Context, action: ProfileAction, connect: bool) {
        let active = self.conn.is_some();
        match action {
            ProfileAction::Select(i) => {
                if active && i != self.selected {
                    self.disconnect();
                    self.saver = None;
                }
                self.selected = i;
                if connect && self.conn.is_none() {
                    self.connect(ctx);
                }
            }
            ProfileAction::Edit(i) => {
                self.selected = i;
                self.open_editor();
            }
            ProfileAction::Rename(i, name) => {
                let _ = self.store.rename::<Profile>(i, name);
            }
            ProfileAction::Delete(i) => {
                if i < self.store.count::<Profile>() && !(active && i == self.selected) {
                    let _ = self.store.remove::<Profile>(i);
                    if self.selected > i {
                        self.selected -= 1;
                    }
                    self.selected = self
                        .selected
                        .min(self.store.count::<Profile>().saturating_sub(1));
                }
            }
            ProfileAction::Add => remote::ask_editor(remote::Section::Hosts, None, true),
        }
    }

    pub fn connect_named(&mut self, ctx: &egui::Context, name: &str) {
        self.reload_store();
        if let Some(index) = self.store.iter::<Profile>().position(|p| p.name == name) {
            self.profile_action(ctx, ProfileAction::Select(index), true);
        }
    }

    fn quick_connect(&mut self, ctx: &egui::Context) {
        let Some(profile) = parse_quick(&self.quick) else {
            self.notes.push(PanelEvent::Toast(
                tr!("Введите адрес в виде user@host:port, например root@example.ru:22").into(),
            ));
            return;
        };
        let found = self.store.iter::<Profile>().position(|p| {
            p.protocol == profile.protocol
                && p.host.trim() == profile.host
                && p.port == profile.port
                && p.user.trim() == profile.user
        });
        let index = match found {
            Some(index) => index,
            None => {
                let mut name = profile.name.clone();
                let mut n = 2;
                while self.store.find::<Profile>(&name).is_some() {
                    name = format!("{} ({n})", profile.name);
                    n += 1;
                }
                let mut all = self.store.drafts::<Profile>();
                all.push(Profile { name, ..profile });
                if let Err(e) = self.store.replace(all) {
                    self.notes.push(PanelEvent::Toast(e));
                    return;
                }
                self.store.count::<Profile>() - 1
            }
        };
        self.quick.clear();
        self.profile_action(ctx, ProfileAction::Select(index), true);
    }

    fn profiles_view(&mut self, ui: &mut Ui, pal: &Palette) {
        let ctx = ui.ctx().clone();
        let list_id = egui::Id::unique(("tror_profile", self.id));
        let mut action = None;
        let mut connect = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr!("Подключения")).strong().color(pal.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::widgets::plus_button(ui, pal, egui::vec2(26.0, 24.0))
                    .on_hover_text(tr!("Добавить профиль"))
                    .clicked()
                {
                    action = Some(ProfileAction::Add);
                }
            });
        });
        ui.add_space(4.0);
        let needle = self.quick.trim().to_lowercase();
        let rows: Vec<(usize, String, String, bool)> = self
            .store
            .iter::<Profile>()
            .enumerate()
            .map(|(index, p)| {
                let host = if p.host.trim().is_empty() {
                    tr!("адрес не указан").to_owned()
                } else {
                    p.address()
                };
                (
                    index,
                    p.name.clone(),
                    format!("{} · {host}", p.protocol.label()),
                    p.production,
                )
            })
            .collect();
        let mut order: Vec<usize> = (0..rows.len())
            .filter(|&i| {
                needle.is_empty()
                    || rows[i].1.to_lowercase().contains(&needle)
                    || rows[i].2.to_lowercase().contains(&needle)
            })
            .collect();
        order.sort_by_cached_key(|&i| rows[i].1.to_lowercase());
        let field = ui.add(
            TextEdit::singleline(&mut self.quick)
                .hint_text(tr!("Поиск или user@host:port"))
                .margin(egui::Margin::symmetric(8, 4))
                .min_size(egui::vec2(0.0, 24.0))
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(f32::INFINITY),
        );
        if field.has_focus() && !order.is_empty() {
            let (up, down) =
                ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
            if up || down {
                let at = order.iter().position(|&i| i == self.selected);
                let next = match (at, down) {
                    (Some(at), true) => (at + 1).min(order.len() - 1),
                    (Some(at), false) => at.saturating_sub(1),
                    (None, _) => 0,
                };
                self.selected = order[next];
            }
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !needle.is_empty() {
            if needle.contains('@') || needle.contains("://") || order.is_empty() {
                self.quick_connect(&ctx);
            } else {
                let index = if order.contains(&self.selected) {
                    self.selected
                } else {
                    order[0]
                };
                self.quick.clear();
                self.profile_action(&ctx, ProfileAction::Select(index), true);
            }
            return;
        }
        if field.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.quick.clear();
        }
        ui.add_space(6.0);
        let count = self.store.count::<Profile>();
        if count == 0 {
            ui.label(
                RichText::new(tr!(
                    "Профилей пока нет. Добавьте профиль или введите адрес сервера выше."
                ))
                .small()
                .color(pal.subtext),
            );
            ui.add_space(6.0);
            if ui
                .add(crate::widgets::secondary(tr!("Создать профиль"), pal))
                .clicked()
            {
                action = Some(ProfileAction::Add);
            }
        } else if order.is_empty() {
            ui.label(
                RichText::new(tr!(
                    "Нет таких профилей. Enter — подключиться к этому адресу."
                ))
                .small()
                .color(pal.subtext),
            );
        } else {
            self.selected = self.selected.min(count - 1);
            let menu_key = list_id.with("menu_row");
            let mut menu_row: Option<usize> = ui.data(|d| d.get_temp(menu_key));
            let row_h = 38.0;
            let height = (ui.available_height() - self.footer_h - 40.0).max(row_h * 2.0);
            let rubber_band = ui.spacing().scroll.kinetic.rubber_band;
            ui.spacing_mut().scroll.kinetic.rubber_band = false;
            ScrollArea::vertical()
                .id_salt(("tror_profile_rows", self.id))
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for &(index, ref name, ref address, production) in order.iter().map(|&i| &rows[i]) {
                        let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), row_h));
                        if !ui.is_rect_visible(rect) && menu_row != Some(index) {
                            continue;
                        }
                        let row_id = list_id.with(("row", index, name));
                        let response = ui.interact(rect, row_id, Sense::click());
                        let hovered = ui.rect_contains_pointer(rect)
                            && ui.input(|i| i.pointer.interact_pos().is_some_and(|p| p.y < rect.bottom()));
                        let on_row = hovered || response.interact_pointer_pos().is_none();
                        let selected = index == self.selected;
                        let painter = ui.painter_at(rect);
                        if selected {
                            painter.rect_filled(rect, 6.0, pal.surface);
                        } else if hovered {
                            painter.rect_filled(rect, 6.0, pal.crust);
                        }
                        crate::widgets::paint_glyph(
                            &painter,
                            egui::pos2(rect.left() + 16.0, rect.center().y),
                            Icon::Server,
                            if selected { pal.accent } else { pal.subtext },
                        );
                        let show_connect = selected || hovered;
                        let buttons = if show_connect { 56.0 } else { 0.0 };
                        let text_right = rect.right() - 8.0 - buttons - if production { 14.0 } else { 0.0 };
                        let left = rect.left() + 32.0;
                        let width = (text_right - left).max(0.0);
                        for (label, y, size, color) in [
                            (name, 11.0, 13.0, pal.text),
                            (address, 27.0, 11.5, pal.faint),
                        ] {
                            let mut job = egui::text::LayoutJob::simple_singleline(
                                label.clone(), egui::FontId::proportional(size), color,
                            );
                            job.wrap = egui::text::TextWrapping::truncate_at_width(width);
                            let galley = painter.layout_job(job);
                            let at = egui::pos2(left, rect.top() + y - galley.size().y / 2.0);
                            if galley.size().x <= width {
                                painter.galley(at, galley, color);
                            }
                        }
                        if production {
                            painter.circle_filled(
                                egui::pos2(text_right + 7.0, rect.center().y),
                                4.0,
                                pal.warn,
                            );
                        }
                        let mut pressed = false;
                        if show_connect {
                            let at = Rect::from_min_size(
                                egui::pos2(rect.right() - 30.0, rect.center().y - 12.0),
                                egui::vec2(26.0, 24.0),
                            );
                            let mut button = |id, rect, icon, hint: &str| {
                                let mut slot = ui.new_child(egui::UiBuilder::new().scope_id(id).max_rect(rect));
                                let hit = icon_hint(&mut slot, pal, icon, hint);
                                hit.clicked() && hit.interact_pointer_pos().is_none_or(|p| hovered && rect.contains(p))
                            };
                            pressed = button(row_id.with("connect"), at, Icon::Connect, tr!("Подключить"));
                            let edit = at.translate(egui::vec2(-28.0, 0.0));
                            if button(row_id.with("edit"), edit, Icon::Pencil, tr!("Изменить профиль")) {
                                action = Some(ProfileAction::Edit(index));
                            }
                        }
                        if hovered {
                            response.clone().on_hover_text(tr!(
                                "Двойной щелчок — подключиться. Правая кнопка — переименовать или удалить."
                            ));
                        }
                        if on_row && response.secondary_clicked() {
                            menu_row = Some(index);
                            ui.data_mut(|d| d.insert_temp(menu_key, index));
                        }
                        if menu_row == Some(index) && on_row
                            && let Some(a) =
                                crate::widgets::profile_context(ui, pal, list_id, &response, index, name)
                        {
                            action = Some(a);
                        }
                        if on_row && response.clicked() && action.is_none() {
                            action = Some(ProfileAction::Select(index));
                        }
                        if (on_row && response.double_clicked()) || pressed {
                            action = Some(ProfileAction::Select(index));
                            connect = true;
                        }
                    }
                });
            ui.spacing_mut().scroll.kinetic.rubber_band = rubber_band;
            let names: Vec<(String, String)> = rows
                .iter()
                .map(|(_, n, a, _)| (n.clone(), a.clone()))
                .collect();
            if let Some(a) = crate::widgets::profile_dialogs(&ctx, pal, list_id, &names) {
                action = Some(a);
            }
        }
        if let Some(action) = action {
            self.profile_action(&ctx, action, connect);
        }
    }

    fn connection_bar(&mut self, ui: &mut Ui, pal: &Palette) {
        let ctx = ui.ctx().clone();
        let Some((name, address, production)) = self
            .conn
            .as_ref()
            .and_then(|c| self.store.find::<Profile>(&c.profile))
            .map(|p| {
                (
                    p.name.clone(),
                    format!("{}@{}", p.user.trim(), p.address()),
                    p.production,
                )
            })
        else {
            return;
        };
        let address = address.trim_start_matches('@').to_owned();
        let mut action = None;
        let mut leave = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let tools = if self.sftp() { 2.0 } else { 1.0 };
            let width = (ui.available_width() - tools * 28.0).max(40.0);
            let (rect, chip) = ui.allocate_exact_size(egui::vec2(width, 26.0), Sense::click());
            let chip = chip.on_hover_cursor(egui::CursorIcon::PointingHand);
            let painter = ui.painter_at(rect);
            painter.rect_filled(
                rect,
                6.0,
                if chip.hovered() {
                    pal.surface_hover
                } else {
                    pal.surface
                },
            );
            if production {
                painter.rect_stroke(
                    rect,
                    6.0,
                    egui::Stroke::new(1.0, pal.warn),
                    egui::StrokeKind::Inside,
                );
            }
            let dot = if self.connected {
                crate::widgets::ok_color(ui)
            } else {
                pal.warn
            };
            painter.circle_filled(egui::pos2(rect.left() + 11.0, rect.center().y), 4.0, dot);
            crate::widgets::chevron(
                &painter,
                egui::pos2(rect.right() - 11.0, rect.center().y),
                true,
                pal.faint,
            );
            let clip = Rect::from_min_max(
                egui::pos2(rect.left() + 21.0, rect.top()),
                egui::pos2(rect.right() - 20.0, rect.bottom()),
            );
            let text = ui.painter_at(clip);
            let drawn = text.text(
                egui::pos2(clip.left(), rect.center().y),
                egui::Align2::LEFT_CENTER,
                &name,
                egui::FontId::proportional(13.0),
                pal.text,
            );
            text.text(
                egui::pos2(drawn.right() + 8.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                &address,
                egui::FontId::proportional(12.0),
                pal.faint,
            );
            let chip = chip.on_hover_text(if self.connected {
                tf!("Подключено: {address}", "Connected: {address}")
            } else {
                tf!("Подключение к {address}…", "Connecting to {address}…")
            });
            let popup_width = rect.width().max(180.0);
            egui::Popup::menu(&chip)
                .width(popup_width)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.set_width((popup_width - 16.0).max(130.0));
                    ui.label(
                        RichText::new(tr!("Переключиться на"))
                            .small()
                            .color(pal.faint),
                    );
                    let mut names: Vec<(usize, String)> = self
                        .store
                        .iter::<Profile>()
                        .map(|p| p.name.clone())
                        .enumerate()
                        .collect();
                    names.sort_by_cached_key(|(_, n)| n.to_lowercase());
                    let find_id = egui::Id::unique(("tror_switch_find", self.id));
                    let mut find: String = ui.data(|d| d.get_temp(find_id)).unwrap_or_default();
                    if names.len() > 8 {
                        let field = ui.add(
                            crate::widgets::search_field(&mut find)
                                .id_salt(find_id)
                                .hint_text(tr!("Поиск"))
                                .margin(egui::Margin::symmetric(8, 4))
                                .min_size(egui::vec2(0.0, 26.0))
                                .align(egui::Align2::LEFT_CENTER)
                                .desired_width(ui.available_width()),
                        );
                        if !field.has_focus() && find.is_empty() {
                            field.request_focus();
                        }
                        ui.data_mut(|d| d.insert_temp(find_id, find.clone()));
                    }
                    let needle = find.trim().to_lowercase();
                    let height = (ui.ctx().content_rect().height() * 0.55).max(160.0);
                    ScrollArea::vertical()
                        .max_height(height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for (index, other) in &names {
                                if !needle.is_empty() && !other.to_lowercase().contains(&needle) {
                                    continue;
                                }
                                if ui
                                    .add(egui::Button::selectable(*index == self.selected, other).truncate().min_size(egui::vec2(ui.available_width(), 0.0)))
                                    .clicked()
                                    && *index != self.selected
                                {
                                    action = Some(ProfileAction::Select(*index));
                                    ui.data_mut(|d| d.remove::<String>(find_id));
                                    ui.close();
                                }
                            }
                        });
                    ui.separator();
                    if ui.button(tr!("Изменить профиль…")).clicked() {
                        action = Some(ProfileAction::Edit(self.selected));
                        ui.close();
                    }
                    if ui.button(tr!("Добавить профиль…")).clicked() {
                        action = Some(ProfileAction::Add);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(tr!("Отключиться")).clicked() {
                        leave = true;
                        ui.close();
                    }
                });
            if self.sftp()
                && icon_hint(
                    ui,
                    pal,
                    Icon::Terminal,
                    tr!("Открыть SSH-консоль в текущей папке"),
                )
                .clicked()
            {
                let cwd = self.target_dir();
                self.console_here(&cwd);
            }
            if icon_hint(ui, pal, Icon::Unplug, tr!("Отключиться")).clicked() {
                leave = true;
            }
        });
        if leave {
            self.disconnect();
            self.saver = None;
        } else if let Some(action) = action {
            self.profile_action(&ctx, action, true);
        }
        if !self.connected && self.busy.is_none() && self.conn.is_some() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(tr!("Подключение…")).color(pal.subtext));
            });
        }
    }

    fn path_bar(&mut self, ui: &mut Ui, pal: &Palette) {
        let shown = self.target_dir();
        let mut go: Option<String> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let wide = ui.available_width() >= 220.0;
            if icon_hint(ui, pal, Icon::Up, tr!("На уровень выше")).clicked() && self.cwd != "/"
            {
                go = Some(remote::parent(&self.cwd));
            }
            let tools = if wide { 5.0 } else { 2.0 } * 26.0;
            let width = (ui.available_width() - tools).max(40.0);
            if self.path_edit {
                let field = ui.add(
                    TextEdit::singleline(&mut self.path_input)
                        .desired_width(width - 4.0)
                        .font(egui::TextStyle::Small),
                );
                if !field.has_focus() && !field.lost_focus() {
                    field.request_focus();
                }
                if field.lost_focus() {
                    if ui.input(|i| i.key_pressed(Key::Enter)) {
                        go = Some(self.path_input.trim().to_owned());
                    }
                    self.path_edit = false;
                }
                ui.add_space(4.0);
            } else {
                let (rect, blank) = ui.allocate_exact_size(egui::vec2(width, 24.0), Sense::click());
                let blank = blank
                    .on_hover_cursor(egui::CursorIcon::Text)
                    .on_hover_text(tr!("Щёлкните, чтобы ввести путь"));
                if blank.clicked() {
                    self.path_input = shown.clone();
                    self.path_edit = true;
                }
                let mut crumbs = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                ScrollArea::horizontal()
                    .id_salt(("tror_crumbs", self.id))
                    .stick_to_right(true)
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .max_width(rect.width())
                    .show(&mut crumbs, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let parts: Vec<&str> = shown.split('/').filter(|p| !p.is_empty()).collect();
                        let measure = |text: &str| {
                            ui.fonts_mut(|f| {
                                f.layout_no_wrap(
                                    text.to_owned(),
                                    egui::FontId::proportional(12.0),
                                    pal.text,
                                )
                                .size()
                                .x
                            }) + 2.0
                        };
                        let slash = measure("/");
                        let mut skip = 0;
                        let mut used =
                            measure("/") + parts.iter().map(|p| measure(p) + slash).sum::<f32>();
                        while used > rect.width() - 4.0 && skip + 1 < parts.len() {
                            used -= measure(parts[skip]) + slash;
                            skip += 1;
                        }
                        let mut target = String::from("/");
                        let crumb = |ui: &mut Ui, text: &str, last: bool| {
                            ui.add(
                                egui::Label::new(RichText::new(text).size(12.0).color(if last {
                                    pal.text
                                } else {
                                    pal.subtext
                                }))
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                        };
                        if skip > 0 {
                            if crumb(ui, "…", false).on_hover_text(shown.clone()).clicked() {
                                go = Some(format!("/{}", parts[..skip].join("/")));
                            }
                        } else if crumb(ui, "/", parts.is_empty()).clicked() {
                            go = Some("/".into());
                        }
                        for (index, part) in parts.iter().enumerate() {
                            target = remote::join(&target, part);
                            if index < skip {
                                continue;
                            }
                            if index > 0 {
                                ui.label(RichText::new("/").size(12.0).color(pal.faint));
                            }
                            if crumb(ui, part, index + 1 == parts.len()).clicked() {
                                go = Some(target.clone());
                            }
                        }
                    });
            }
            let cwd = shown.clone();
            if wide {
                if icon_hint(ui, pal, Icon::FileAdd, tr!("Новый файл…")).clicked() {
                    self.prompt = Some(Prompt::NewFile(cwd.clone(), String::new()));
                }
                if icon_hint(ui, pal, Icon::FolderAdd, tr!("Новая папка…")).clicked() {
                    self.prompt = Some(Prompt::NewFolder(cwd.clone(), String::new()));
                }
                if icon_hint(ui, pal, Icon::Upload, tr!("Загрузить файлы с компьютера…")).clicked()
                    && let Some(files) = crate::system::picker::files().pick_files()
                {
                    self.upload_local_to(files, &cwd);
                }
            }
            if refresh_button(ui, pal)
                .on_hover_text(tr!("Обновить каталог"))
                .clicked()
            {
                self.list(self.cwd.clone());
                let open: Vec<String> = self.expanded.iter().cloned().collect();
                for dir in open {
                    self.load(dir);
                }
            }
            let dots = dots_button(ui, pal).on_hover_text(tr!("Ещё"));
            egui::Popup::menu(&dots)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| self.more_menu(ui, &cwd));
        });
        if let Some(path) = go {
            self.list(path);
        }
    }

    fn target_dir(&self) -> String {
        let Some(path) = self.anchor.as_deref().filter(|_| self.tree) else {
            return self.cwd.clone();
        };
        let inside = path.len() > self.cwd.len()
            && path.starts_with(&self.cwd)
            && (self.cwd == "/" || path.as_bytes()[self.cwd.len()] == b'/');
        if !inside {
            return self.cwd.clone();
        }
        let parent = remote::parent(path);
        let list = if parent == self.cwd {
            Some(&self.entries)
        } else {
            self.children.get(&parent)
        };
        match list.and_then(|l| l.iter().find(|e| remote::join(&parent, &e.name) == path)) {
            Some(entry) if entry.is_dir => path.to_owned(),
            Some(_) => parent,
            None => self.cwd.clone(),
        }
    }

    fn more_menu(&mut self, ui: &mut Ui, cwd: &str) {
        ui.set_min_width(230.0);
        if ui.button(tr!("Поиск на сервере…")).clicked() {
            self.notes.push(PanelEvent::FindFiles);
            ui.close();
        }
        ui.separator();
        self.clip_items(ui, &[], Some(cwd));
        self.menu_items(ui, cwd);
        if ui.button(tr!("Открыть консоль здесь")).clicked() {
            self.console_here(cwd);
        }
        if ui.button(tr!("Копировать путь папки")).clicked() {
            ui.ctx().copy_text(cwd.to_owned());
            ui.close();
        }
        ui.separator();
        let mut tree = self.tree;
        ui.horizontal(|ui| {
            ui.label(tr!("Вид:"));
            if ui.selectable_label(!tree, tr!("список")).clicked() {
                tree = false;
            }
            if ui.selectable_label(tree, tr!("дерево")).clicked() {
                tree = true;
            }
        });
        if tree != self.tree {
            self.notes.push(PanelEvent::Tree(tree));
        }
        let (mut size, mut date, mut perm) = (
            !self.store.hide_size,
            self.store.show_date,
            self.store.show_perm,
        );
        let mut changed = ui.checkbox(&mut size, tr!("Показывать размер")).changed();
        changed |= ui
            .checkbox(&mut date, tr!("Показывать дату изменения"))
            .changed();
        changed |= ui.checkbox(&mut perm, tr!("Показывать права")).changed();
        if changed {
            let _ = self.store.set_columns(size, date, perm);
        }
    }

    fn footer(&mut self, ui: &mut Ui, pal: &Palette) {
        let waiting = self
            .transfers
            .iter()
            .filter(|t| !matches!(t.cmd, Cmd::Touch { .. }))
            .count();
        if self.busy.is_none() && waiting == 0 && self.failed.is_empty() {
            self.rate = (None, 0.0);
            self.set_footer(ui, 0.0);
            return;
        }
        let top = ui.cursor().top();
        ui.add_space(4.0);
        let line = ui.available_rect_before_wrap();
        ui.painter().hline(
            line.x_range(),
            line.top(),
            egui::Stroke::new(1.0, pal.border),
        );
        ui.add_space(6.0);
        let now = std::time::Instant::now();
        let speed = match (self.progress, self.rate.0) {
            (Some((done, _)), Some((since, from))) if done >= from => {
                let elapsed = now.duration_since(since).as_secs_f64();
                if elapsed > 0.7 {
                    let current = (done - from) as f64 / elapsed;
                    self.rate = (
                        Some((now, done)),
                        if self.rate.1 > 0.0 {
                            self.rate.1 * 0.5 + current * 0.5
                        } else {
                            current
                        },
                    );
                }
                self.rate.1
            }
            (Some((done, _)), _) => {
                self.rate = (Some((now, done)), 0.0);
                0.0
            }
            _ => {
                self.rate = (None, 0.0);
                0.0
            }
        };
        let open = self.footer_open;
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if self.busy.is_some() {
                ui.spinner();
            } else {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
                crate::widgets::paint_glyph(ui.painter(), rect.center(), Icon::Upload, pal.subtext);
            }
            let text = match &self.busy {
                Some(busy) => {
                    let percent = match self.progress {
                        Some((done, total)) if total > 0 => {
                            format!("  {}%", (done * 100 / total).min(100))
                        }
                        Some((done, _)) => format!("  {}", size_label(done as usize)),
                        None => String::new(),
                    };
                    format!("{busy}{percent}")
                }
                None if self.paused => tf!("Пауза · ждут {waiting}", "Paused · waiting {waiting}"),
                None if waiting > 0 => {
                    tf!("Ждут передачи: {waiting}", "Waiting to transfer: {waiting}")
                }
                None => tf!("Не передано: {}", "Not transferred: {}", self.failed.len()),
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (rect, toggle) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::click());
                crate::widgets::chevron(ui.painter(), rect.center(), !open, pal.faint);
                if toggle
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if open {
                        tr!("Свернуть")
                    } else {
                        tr!("Подробнее")
                    })
                    .clicked()
                {
                    self.footer_open = !open;
                }
                let stat = |ui: &mut Ui, value: String, color| {
                    let width = (ui.available_width() - 64.0).max(0.0);
                    if width >= 44.0 {
                        ui.add_sized(
                            [width.min(88.0), 18.0],
                            egui::Label::new(RichText::new(value).small().color(color)).truncate(),
                        );
                    }
                };
                let queued = waiting + self.pending.saturating_sub(1);
                if self.busy.is_some() && queued > 0 {
                    stat(ui, tf!("ещё {queued}", "{queued} more"), pal.faint);
                }
                if !self.failed.is_empty() && self.busy.is_some() {
                    stat(ui, tf!("ошибок: {}", "failed: {}", self.failed.len()), pal.warn);
                }
                if speed > 1.0 {
                    stat(ui, tf!("{}/с", "{}/s", size_label(speed as usize)), pal.faint);
                }
                let color = if self.busy.is_none() && waiting == 0 { pal.warn } else { pal.subtext };
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).small().color(color)).truncate());
                });
            });
        });
        if row.response.interact(Sense::click()).clicked() {
            self.footer_open = !open;
        }
        if self.busy.is_some() {
            ui.add_space(4.0);
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 3.0), Sense::hover());
            if let Some((done, total)) = self.progress && total > 0 {
                ui.painter().rect_filled(rect, 1.5, pal.surface);
                let mut filled = rect;
                filled.set_width(rect.width() * (done as f32 / total as f32).min(1.0));
                ui.painter().rect_filled(filled, 1.5, pal.accent);
            }
        }
        if open || (self.busy.is_none() && !self.failed.is_empty()) {
            self.transfers_ui(ui, pal);
        }
        ui.add_space(4.0);
        let height = ui.cursor().top() - top;
        self.set_footer(ui, height);
    }

    fn set_footer(&mut self, ui: &Ui, height: f32) {
        if (self.footer_h - height).abs() > 0.5 {
            self.footer_h = height;
            ui.ctx().request_repaint();
        }
    }
}

fn parse_quick(text: &str) -> Option<Profile> {
    let text = text.trim();
    let (protocol, rest) = match text.split_once("://") {
        Some((scheme, rest)) => (
            match scheme.to_ascii_lowercase().as_str() {
                "sftp" | "ssh" => Protocol::Sftp,
                "ftp" => Protocol::Ftp,
                "ftps" => Protocol::Ftps,
                _ => return None,
            },
            rest,
        ),
        None => (Protocol::Sftp, text),
    };
    let rest = rest.trim_end_matches('/');
    let (user, address) = match rest.rsplit_once('@') {
        Some((user, address)) => (user.to_owned(), address),
        None => (String::new(), rest),
    };
    let (host, port) = match address.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') || host.starts_with('[') => {
            (host.trim_matches(['[', ']']).to_owned(), port.parse().ok()?)
        }
        _ => (
            address.trim_matches(['[', ']']).to_owned(),
            protocol.default_port(),
        ),
    };
    if host.is_empty() || host.contains(char::is_whitespace) || user.contains(char::is_whitespace) {
        return None;
    }
    let name = if user.is_empty() {
        host.clone()
    } else {
        format!("{user}@{host}")
    };
    Some(Profile {
        protocol,
        host,
        port,
        user,
        ..Profile::new(name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_rows_follow_the_pointer_during_scroll() {
        use egui_kittest::kittest::Queryable;
        let pal = crate::theme::palette(true, 0, &Default::default());
        let mut panel = RemotePanel::new(9);
        panel.store = Store::default();
        for n in 0..60 {
            panel.store.profiles.push(Profile::new(format!("host-{n:02}")));
        }
        panel.selected = 59;
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(260.0, 420.0))
            .build_ui_state(|ui, panel: &mut RemotePanel| panel.profiles_view(ui, &pal), panel);
        let pos = egui::pos2(105.0, 190.0);
        h.hover_at(pos);
        h.run_steps(3);
        let mut seen = std::collections::BTreeSet::new();
        let mut last_index = 0;
        for direction in [-1.0, 1.0, -1.0] {
            let mut last_origin = None;
            for frame in 0..24 {
                if frame < 12 && frame % 3 == 0 {
                    h.event(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta: egui::vec2(0.0, direction * 3.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                    });
                }
                h.run_steps(1);
                let mut highlights = h.output().shapes.iter().filter_map(|s| match &s.shape {
                    egui::epaint::Shape::Rect(r) if r.fill == pal.crust && r.rect.height() == 38.0 => Some(r.rect),
                    _ => None,
                });
                let row = highlights.next().expect("missing host highlight");
                assert!(highlights.next().is_none());
                assert!(row.contains(pos), "{row:?} vs {pos:?}");
                for label in [tr!("Подключить"), tr!("Изменить профиль")] {
                    assert!(h.get_all_by_label(label).any(|n| (n.rect().center().y - row.center().y).abs() <= 1.0));
                }
                let index = h.output().shapes.iter().find_map(|s| match &s.shape {
                    egui::epaint::Shape::Text(t) if row.contains(t.pos) => t.galley.text().strip_prefix("host-")?.parse::<usize>().ok(),
                    _ => None,
                }).unwrap();
                let origin = row.top() - index as f32 * row.height();
                if let Some(previous) = last_origin {
                    assert!((origin - previous) * direction >= -0.1);
                }
                last_origin = Some(origin);
                last_index = index;
                seen.insert(index);
                assert_eq!(h.state().selected, 59);
                assert!(h.state().conn.is_none());
            }
        }
        assert!(seen.len() > 5);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            });
            h.run_steps(1);
        }
        assert_eq!(h.state().selected, last_index);
        assert!(h.state().conn.is_none());

        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 2000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
        });
        h.run_steps(2);
        let first = h.output().shapes.iter().find_map(|s| match &s.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == "host-00" => Some((t.pos.y, s.clip_rect.top())),
            _ => None,
        }).unwrap();
        assert!((first.0 - first.1).abs() <= 8.0);
    }

    #[test]
    fn host_addresses_expand_without_ellipsis() {
        let pal = crate::theme::palette(true, 0, &Default::default());
        let mut panel = RemotePanel::new(9);
        panel.store = Store::default();
        for (name, host) in [("alpha", "example.org"), ("studio.example", "192.0.2.128")] {
            panel.store.profiles.push(Profile {
                host: host.into(),
                port: 21,
                protocol: Protocol::Ftp,
                ..Profile::new(name.into())
            });
        }
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(188.0, 320.0))
            .build_ui(|ui| panel.profiles_view(ui, &pal));
        h.event(egui::Event::PointerGone);
        for (width, shortened) in [(188.0, false), (188.0, true), (360.0, false)] {
            h.set_size(egui::vec2(width, 320.0));
            h.run_steps(3);
            let mut row = None;
            for shape in &h.output().shapes {
                if let egui::epaint::Shape::Text(t) = &shape.shape
                    && t.galley.text() == "FTP · 192.0.2.128:21"
                {
                    assert_eq!(t.galley.elided, shortened);
                    assert!(t.pos.x + t.galley.size().x <= shape.clip_rect.right() + 0.1);
                    row = Some(t.pos + egui::vec2(4.0, 5.0));
                }
            }
            h.event(egui::Event::PointerMoved(row.unwrap()));
        }
    }

    #[test]
    fn ui_transfer_footer_holds_its_position() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let pal = crate::theme::palette(true, 0, &Default::default());
        for width in [240.0, 378.0, 560.0] {
            let mut panel = RemotePanel::new(9);
            let name = "project";
            panel.busy = Some(tf!("Скачивание папки {name}…", "Downloading folder {name}…"));
            let mut h = Harness::builder().with_size(egui::vec2(width, 120.0))
                .build_ui_state(|ui, panel: &mut RemotePanel| panel.footer(ui, &pal), panel);
            let mut first = None;
            for n in [4063, 4015, 4000, 3999, 1111, 999, 9, 0] {
                let state = h.state_mut();
                state.pending = n + 1;
                state.progress = (n % 2 == 0).then_some((30, 100));
                state.rate = (Some((std::time::Instant::now(), 0)), 125_000.0);
                h.run_steps(3);
                let label = h.get_by_label_contains(tf!("Скачивание папки {name}", "Downloading folder {name}").as_str()).rect();
                let position = (label.min, h.state().footer_h);
                assert_eq!(*first.get_or_insert(position), position, "width={width}, n={n}");
                assert!(label.right() <= width);
            }
        }
    }

    #[test]
    fn quick_address_is_split_into_a_profile() {
        let p = parse_quick("root@example.ru:2222").unwrap();
        assert_eq!(
            (p.name.as_str(), p.host.as_str(), p.port, p.user.as_str()),
            ("root@example.ru", "example.ru", 2222, "root")
        );
        assert_eq!(p.protocol, Protocol::Sftp);
        let p = parse_quick("ftp://web@host.ru").unwrap();
        assert_eq!(
            (p.protocol, p.port, p.user.as_str()),
            (Protocol::Ftp, 21, "web")
        );
        let p = parse_quick("example.ru").unwrap();
        assert_eq!((p.name.as_str(), p.port), ("example.ru", 22));
        let p = parse_quick("me@[::1]:22").unwrap();
        assert_eq!(p.host, "::1");
        assert!(parse_quick("http://x").is_none());
        assert!(parse_quick("a@b:port").is_none());
        assert!(parse_quick("").is_none());
    }
}

pub type TransferLine = (String, Option<f32>, usize, usize);

impl RemotePanel {
    pub fn transfer_status(&self) -> Option<TransferLine> {
        let waiting = self
            .transfers
            .iter()
            .filter(|t| !matches!(t.cmd, Cmd::Touch { .. }))
            .count();
        if self.busy.is_none() && waiting == 0 && self.failed.is_empty() {
            return None;
        }
        let name = self
            .conn
            .as_ref()
            .map(|c| c.profile.clone())
            .unwrap_or_default();
        let text = match &self.busy {
            Some(busy) => format!("{name} · {busy}"),
            None => format!("{name} · {}", tr!("ожидание")),
        };
        let fraction = match self.progress {
            Some((done, total)) if total > 0 => Some(done as f32 / total as f32),
            _ => None,
        };
        Some((text, fraction, waiting, self.failed.len()))
    }
}
