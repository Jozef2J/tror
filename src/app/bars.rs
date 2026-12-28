use super::*;

impl TrorApp {
    pub(super) fn show_popups(&mut self, ctx: &egui::Context, pal: &Palette) {
        if self.popups.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(400));
        let screen = ctx.content_rect();
        let mut y = screen.bottom() - 44.0;
        let mut close = None;
        for (index, (text, ok, _)) in self.popups.iter().enumerate().rev() {
            let width = (screen.width() * 0.5).clamp(260.0, 520.0).min(screen.width() - 32.0);
            let available = y - screen.top() - 12.0;
            if width < 60.0 || available < 42.0 {
                break;
            }
            let font = FontId::proportional(13.0);
            let galley =
                ctx.fonts_mut(|f| f.layout(text.clone(), font.clone(), pal.text, width - 46.0));
            let height = (galley.size().y + 22.0).min(available);
            y -= height;
            let rect = Rect::from_min_size(
                egui::pos2(screen.right() - width - 16.0, y),
                egui::vec2(width, height),
            );
            y -= 8.0;
            let color = if *ok {
                Color32::from_rgb(0x3f, 0xc2, 0x6e)
            } else {
                pal.warn
            };
            egui::Area::new(egui::Id::unique(("tror_popup", index)))
                .order(egui::Order::Tooltip)
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    let (rect, response) = ui.allocate_exact_size(rect.size(), Sense::click());
                    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    let painter = ui.painter();
                    painter.rect(
                        rect,
                        10.0,
                        pal.mantle,
                        Stroke::new(1.0, color.gamma_multiply(0.7)),
                        egui::StrokeKind::Inside,
                    );
                    painter.rect_filled(
                        Rect::from_min_size(
                            rect.min + egui::vec2(0.0, 8.0),
                            egui::vec2(3.0, rect.height() - 16.0),
                        ),
                        1.5,
                        color,
                    );
                    let c = rect.left_top() + egui::vec2(21.0, 19.0);
                    painter.circle_stroke(c, 6.5, Stroke::new(1.4, color));
                    let mark = if *ok {
                        vec![
                            c + egui::vec2(-3.0, 0.2),
                            c + egui::vec2(-0.8, 2.6),
                            c + egui::vec2(3.2, -2.4),
                        ]
                    } else {
                        vec![c + egui::vec2(-2.6, -2.6), c + egui::vec2(2.6, 2.6)]
                    };
                    painter.add(egui::Shape::line(mark, Stroke::new(1.5, color)));
                    if !*ok {
                        painter.line_segment(
                            [c + egui::vec2(2.6, -2.6), c + egui::vec2(-2.6, 2.6)],
                            Stroke::new(1.5, color),
                        );
                    }
                    painter.with_clip_rect(rect.shrink(4.0)).galley(rect.left_top() + egui::vec2(34.0, 11.0), galley, pal.text);
                    if response.clicked() {
                        close = Some(index);
                    }
                });
        }
        if let Some(index) = close {
            self.popups.remove(index);
        }
    }

    pub(super) fn tool_button(
        ui: &mut Ui,
        pal: &Palette,
        kind: u8,
        active: bool,
        hint: &str,
    ) -> bool {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(30.0, 26.0), Sense::click());
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.hovered() {
            ui.painter().rect_filled(
                rect,
                7.0,
                if response.is_pointer_button_down_on() {
                    pal.surface_hover
                } else {
                    pal.surface
                },
            );
        }
        let color = if active {
            pal.accent
        } else if response.hovered() {
            pal.text
        } else {
            pal.subtext
        };
        let stroke = Stroke::new(1.4, color);
        let c = rect.center();
        let p = ui.painter();
        let frame = Rect::from_center_size(c, egui::vec2(16.0, 13.0));
        match kind {
            5 => {
                p.rect_stroke(frame, 2.5, stroke, egui::StrokeKind::Inside);
                p.text(
                    c + egui::vec2(0.0, -0.5),
                    egui::Align2::CENTER_CENTER,
                    "A",
                    egui::FontId::proportional(10.5),
                    color,
                );
                p.line_segment(
                    [c + egui::vec2(-4.0, 4.5), c + egui::vec2(4.0, 4.5)],
                    Stroke::new(1.2, color),
                );
            }
            0 => {
                p.rect_stroke(frame, 2.5, stroke, egui::StrokeKind::Inside);
                p.line_segment(
                    [
                        egui::pos2(frame.left() + 5.5, frame.top() + 1.0),
                        egui::pos2(frame.left() + 5.5, frame.bottom() - 1.0),
                    ],
                    stroke,
                );
            }
            1 => {
                p.rect_stroke(frame, 2.5, stroke, egui::StrokeKind::Inside);
                p.add(egui::Shape::line(
                    vec![
                        c + egui::vec2(-4.0, -2.5),
                        c + egui::vec2(-1.0, 0.0),
                        c + egui::vec2(-4.0, 2.5),
                    ],
                    stroke,
                ));
                p.line_segment([c + egui::vec2(0.5, 3.0), c + egui::vec2(4.5, 3.0)], stroke);
            }
            2 => {
                p.line_segment(
                    [c + egui::vec2(-7.0, -5.0), c + egui::vec2(7.0, -5.0)],
                    stroke,
                );
                p.add(egui::Shape::line(
                    vec![
                        c + egui::vec2(-7.0, 0.0),
                        c + egui::vec2(5.0, 0.0),
                        c + egui::vec2(7.0, 2.5),
                        c + egui::vec2(5.0, 5.0),
                        c + egui::vec2(0.0, 5.0),
                    ],
                    stroke,
                ));
                p.add(egui::Shape::line(
                    vec![
                        c + egui::vec2(2.5, 2.5),
                        c + egui::vec2(0.0, 5.0),
                        c + egui::vec2(2.5, 7.5),
                    ],
                    stroke,
                ));
                p.line_segment(
                    [c + egui::vec2(-7.0, 5.0), c + egui::vec2(-3.5, 5.0)],
                    stroke,
                );
            }
            4 => {
                p.line_segment([c - egui::vec2(5.5, 0.0), c + egui::vec2(5.5, 0.0)], stroke);
                p.line_segment([c - egui::vec2(0.0, 5.5), c + egui::vec2(0.0, 5.5)], stroke);
            }
            _ => {
                p.circle_stroke(c, 6.0, stroke);
                let half: Vec<egui::Pos2> = (0..=12)
                    .map(|i| {
                        let a =
                            std::f32::consts::FRAC_PI_2 + i as f32 / 12.0 * std::f32::consts::PI;
                        c + egui::vec2(a.cos() * 6.0, a.sin() * 6.0)
                    })
                    .collect();
                p.add(egui::Shape::convex_polygon(half, color, Stroke::NONE));
            }
        }
        response.on_hover_text(hint).clicked()
    }

    pub(super) fn status_bar(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
        let now = ui.input(|i| i.time);
        let toast = self
            .toast
            .as_ref()
            .filter(|(_, at)| now - at < 4.0)
            .map(|(text, _)| text.clone())
            .or_else(|| {
                self.plugins
                    .busy()
                    .map(|name| tf!("Плагин «{name}» работает…", "Plugin \"{name}\" is running…"))
            });
        if toast.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
        let mut error = None;
        let mut status_click = None;
        ui.horizontal(|ui| {
            let Some(doc) = self.docs.get_mut(self.active) else {
                ui.label(
                    RichText::new(toast.unwrap_or_default())
                        .color(pal.subtext)
                        .small(),
                );
                return;
            };
            let online = doc
                .remote
                .as_ref()
                .map(|(profile, _)| self.remotes.iter().any(|r| r.connected_profile() == Some(profile.as_str())));
            let left = toast.unwrap_or_else(|| doc.location().unwrap_or_else(|| doc.title()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let small = |text: String| RichText::new(text).small().color(pal.subtext);

                let eol = doc.eol;
                ui.menu_button(small(eol.label().into()), |ui| {
                    for eol in [Eol::Lf, Eol::Crlf, Eol::Cr] {
                        let name = match eol {
                            Eol::Lf => "LF — Unix",
                            Eol::Crlf => "CRLF — Windows",
                            Eol::Cr => tr!("CR — классический Mac"),
                        };
                        if ui.selectable_label(doc.eol == eol, name).clicked() {
                            doc.set_eol(eol);
                        }
                    }
                });

                ui.menu_button(small(encoding_label(doc.encoding, doc.bom)), |ui| {
                    ui.weak(tr!("Сохранять в кодировке"));
                    for (name, encoding, bom) in ENCODINGS {
                        let selected = doc.encoding == *encoding && doc.bom == *bom;
                        if ui.selectable_label(selected, *name).clicked() {
                            doc.set_encoding(encoding, *bom);
                        }
                    }
                    if doc.has_path() {
                        ui.separator();
                        ui.menu_button(tr!("Переоткрыть как"), |ui| {
                            for (name, encoding, bom) in ENCODINGS {
                                if *bom && *encoding == encoding_rs::UTF_8 {
                                    continue;
                                }
                                if ui.button(*name).clicked()
                                    && let Err(e) = doc.reopen_as(encoding)
                                {
                                    error = Some(e);
                                }
                            }
                        });
                    }
                });

                let config =
                    MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
                MenuButton::new(small(doc.syntax.clone()))
                    .config(config)
                    .ui(ui, |ui| {
                        ui.set_width(220.0);
                        ui.add(
                            crate::widgets::search_field(&mut self.lang_filter)
                                .hint_text(tr!("Язык…"))
                                .desired_width(f32::INFINITY),
                        )
                        .request_focus();
                        let filter = self.lang_filter.to_lowercase();
                        ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            for name in &self.syntaxes.names {
                                if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                                    continue;
                                }
                                let selected = *name == doc.syntax;
                                if ui.selectable_label(selected, name.as_str()).clicked() {
                                    doc.set_syntax(name.clone());
                                    self.lang_filter.clear();
                                    ui.close();
                                }
                            }
                        });
                    });

                self.settings.indent_menu(ui, pal);
                ui.add_space(6.0);
                let (line, col) = doc.cursor_line_col();
                ui.label(small(tf!("строк: {}   ·   {}", "lines: {}   ·   {}", doc.line_count(), size_label(doc.len_bytes()))));
                if ui
                    .add(egui::Button::new(small(tf!("Стр {line}, Стлб {col}", "Ln {line}, Col {col}"))).frame_when_inactive(false))
                    .on_hover_text(tr!("Перейти к строке (Ctrl+G)"))
                    .clicked()
                {
                    self.goto = Some(String::new());
                }
                status_click = super::plugins::status_items(ui, pal, &self.plugin_status);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if let Some(online) = online {
                        let (rect, dot) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                        ui.painter().circle_filled(rect.center(), 3.5, if online { crate::widgets::ok_color(ui) } else { pal.faint });
                        dot.on_hover_text(if online {
                            tr!("Сервер подключён: сохранение сразу отправляет файл")
                        } else {
                            tr!("Сервер не подключён")
                        });
                        ui.add_space(2.0);
                    }
                    if self.drafts.available() && ui.available_width() > 200.0
                        && ui.add(Button::new(RichText::new(tr!("Черновики")).small().color(pal.accent)).frame_when_inactive(false)).clicked()
                    {
                        self.queued.push(Action::Toggle(Pane::Drafts));
                    }
                    ui.add(egui::Label::new(small(left)).truncate());
                });
            });
        });
        if let Some(plugin) = status_click {
            self.plugin_status_click(plugin);
        }
        if let Some(e) = error {
            self.notify(
                tf!("Не удалось переоткрыть: {e}", "Could not reopen: {e}"),
                now,
            );
        }
    }

    pub(super) fn welcome(&self, ui: &mut Ui, pal: &Palette, actions: &mut Vec<Action>) {
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, pal.base);
        let files: Vec<PathBuf> = self.settings.recent_files().into_iter().take(6).collect();
        let folders: Vec<PathBuf> = self.settings.recent_projects().into_iter().take(4).collect();
        let logo = rect.height() >= 460.0;
        let list_rows = files.len() + folders.len();
        let lists = list_rows as f32 * 26.0
            + if files.is_empty() { 0.0 } else { 34.0 }
            + if folders.is_empty() { 0.0 } else { 34.0 };
        let content = if logo { 102.0 } else { 0.0 } + 44.0 + 24.0 + 14.0 + 3.0 * 38.0 + lists;
        egui::ScrollArea::vertical()
            .id_salt("tror_welcome")
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(
                        ((rect.height() - content) / 2.0).clamp(12.0, rect.height() * 0.3),
                    );
                    if logo && let Some(image) = &self.logo {
                        ui.add(egui::Image::new(image).fit_to_exact_size(egui::vec2(96.0, 96.0)));
                        ui.add_space(6.0);
                    }
                    ui.label(RichText::new("TrorPad").size(34.0).color(pal.faint));
                    ui.label(
                        RichText::new(tf!("версия {}", "version {}", env!("CARGO_PKG_VERSION")))
                            .small()
                            .color(pal.faint),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(tr!("Перетащите файлы сюда или начните с пустой вкладки"))
                            .color(pal.subtext),
                    );
                    ui.add_space(14.0);
                    let button = |text: &str| {
                        Button::new(RichText::new(text).color(pal.text))
                            .min_size(egui::vec2(200.0, 32.0))
                    };
                    if ui.add(button(tr!("Новый файл"))).clicked() {
                        actions.push(Action::New);
                    }
                    if ui.add(button(tr!("Открыть…"))).clicked() {
                        actions.push(Action::Open);
                    }
                    if ui.add(button(tr!("Открыть папку…"))).clicked() {
                        actions.push(Action::OpenFolder);
                    }
                    let recent = |ui: &mut Ui,
                                  title: &str,
                                  paths: &[PathBuf],
                                  folder: bool,
                                  actions: &mut Vec<Action>| {
                        if paths.is_empty() {
                            return;
                        }
                        ui.add_space(18.0);
                        ui.label(RichText::new(title).small().color(pal.faint));
                        ui.add_space(4.0);
                        for path in paths {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string());
                            let parent = path
                                .parent()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default();
                            let mut job = egui::text::LayoutJob::default();
                            job.append(
                                &name,
                                0.0,
                                egui::TextFormat::simple(
                                    egui::FontId::proportional(13.5),
                                    pal.text,
                                ),
                            );
                            job.append(
                                &parent,
                                10.0,
                                egui::TextFormat::simple(
                                    egui::FontId::proportional(12.0),
                                    pal.faint,
                                ),
                            );
                            job.wrap.max_width = 420.0;
                            job.wrap.max_rows = 1;
                            job.wrap.break_anywhere = true;
                            let response = ui
                                .add(
                                    Button::new(job)
                                        .frame_when_inactive(false)
                                        .min_size(egui::vec2(420.0, 24.0)),
                                )
                                .on_hover_text(path.display().to_string());
                            if response.clicked() {
                                actions.push(if folder {
                                    Action::OpenProject(path.clone())
                                } else {
                                    Action::OpenPath(path.clone())
                                });
                            }
                        }
                    };
                    recent(ui, tr!("НЕДАВНИЕ ФАЙЛЫ"), &files, false, actions);
                    recent(ui, tr!("НЕДАВНИЕ ПАПКИ"), &folders, true, actions);
                    ui.add_space(12.0);
                });
            });
    }
}
