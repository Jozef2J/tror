use super::*;

impl RemotePanel {
    pub(super) fn start_search(&mut self, ctx: &egui::Context) {
        let query = self.search_query.trim().to_owned();
        if query.is_empty() || !self.connected {
            return;
        }
        let Some((profile, known)) = self.selected_profile() else {
            return;
        };
        let root = if self.search_root.trim().is_empty() {
            self.cwd.clone()
        } else {
            self.search_root.trim().to_owned()
        };
        let params = remote::SearchParams {
            root: root.clone(),
            query: query.clone(),
            content: self.search_content,
            case: self.search_case,
            word: self.search_word,
            regex: self.search_regex,
            excludes: self
                .search_excludes
                .split(',')
                .map(|e| e.trim().to_owned())
                .collect(),
            files_only: false,
            mask: self.search_mask.clone(),
        };
        let ctx = ctx.clone();
        let job = remote::search(profile, known, params, move || ctx.request_repaint());
        self.hits.clear();
        self.search_status = tr!("поиск…").into();
        self.push_log(tf!("Поиск «{query}» в {root}", "Searching \"{query}\" in {root}"), false);
        self.search_job = Some(job);
        let _ = self.store.set_excludes(self.search_excludes.clone());
    }

    pub fn find_names(&self, typed: &str, wake: impl Fn() + Send + 'static) -> Option<remote::SearchJob> {
        if !self.connected {
            return None;
        }
        let (profile, known) = self.selected_profile()?;
        let root = if profile.directory.trim().is_empty() { self.root.clone() } else { profile.directory.trim().to_owned() };
        let query: Vec<String> = typed
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| remote::ere_escape(&c.to_string()))
            .collect();
        if query.len() < 2 {
            return None;
        }
        let params = remote::SearchParams {
            root,
            query: query.join(".*"),
            content: false,
            excludes: self.search_excludes.split(',').map(|e| e.trim().to_owned()).collect(),
            case: false,
            word: false,
            regex: true,
            files_only: true,
            mask: String::new(),
        };
        Some(remote::search(profile, known, params, wake))
    }

    pub fn has_hits(&self) -> bool {
        !self.hits.is_empty() || self.search_job.is_some()
    }

    pub(crate) fn site_excludes(&self) -> Vec<String> {
        self.search_excludes.split(',').map(str::trim).filter(|s| !s.is_empty())
            .chain([".git", "cache", "managed_cache", "backup", "backups", "node_modules"])
            .map(str::to_owned).collect()
    }

    pub fn seed_search(&mut self, text: &str) {
        if self.search_query.is_empty() && self.search_job.is_none() {
            self.search_query = text.to_owned();
        }
    }

    pub fn search_ui(&mut self, ui: &mut Ui, pal: &Palette) {
        let ctx = ui.ctx().clone();
        if !self.connected {
            ui.label(RichText::new(tr!("Подключитесь к серверу в панели «Удалённые хосты».")).color(pal.faint).small());
            return;
        }
        let mut start = false;
        let width = ui.available_width();
        let boxed = |ui: &mut Ui, w: f32, add: &mut dyn FnMut(&mut Ui)| {
            egui::Frame::new()
                .fill(pal.surface)
                .corner_radius(6.0)
                .inner_margin(egui::Margin { left: 8, right: 2, top: 3, bottom: 3 })
                .show(ui, |ui| {
                    ui.set_width(w - 10.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 1.0;
                        add(ui);
                    });
                });
        };
        fn line(text: &mut String, hint: String) -> egui::TextEdit<'_> {
            egui::TextEdit::singleline(text)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .min_size(egui::vec2(0.0, 20.0))
                .align(egui::Align2::LEFT_CENTER)
                .hint_text(hint)
        }
        ui.spacing_mut().item_spacing.y = 6.0;
        boxed(ui, width, &mut |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                for (value, label, hint) in [
                    (&mut self.search_regex, ".*", tr!("Регулярное выражение")),
                    (&mut self.search_word, "ab", tr!("Слово целиком")),
                    (&mut self.search_case, "Aa", tr!("Учитывать регистр")),
                ] {
                    let text = RichText::new(label).monospace().size(11.5).color(if *value { pal.accent } else { pal.faint });
                    let button = Button::new(text).fill(if *value { pal.surface_hover } else { egui::Color32::TRANSPARENT });
                    if ui.add_sized(egui::vec2(24.0, 20.0), button).on_hover_text(hint).clicked() {
                        *value = !*value;
                    }
                }
                let field = ui.add(line(&mut self.search_query, tr!("Найти").into()).desired_width(ui.available_width()));
                start |= field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            crate::widgets::segmented(
                ui,
                pal,
                &mut self.search_content,
                &[(true, tr!("В тексте")), (false, tr!("В именах"))],
                70.0,
            );
            let rest = ui.available_width();
            let cwd = self.cwd.clone();
            let mut here = false;
            boxed(ui, rest, &mut |ui| {
                ui.add(line(&mut self.search_root, cwd.clone()).desired_width((ui.available_width() - 28.0).max(40.0)))
                    .on_hover_text(tr!("Папка на сервере; пусто — открытая в панели хоста"));
                here |= ui
                    .add_sized(egui::vec2(24.0, 20.0), Button::new("↺").fill(egui::Color32::TRANSPARENT))
                    .on_hover_text(tr!("Папка, открытая в панели хоста"))
                    .clicked();
            });
            if here {
                self.search_root = self.cwd.clone();
            }
        });
        boxed(ui, width, &mut |ui| {
            ui.add(line(&mut self.search_mask, tf!("Типы: .php, .css", "Types: .php, .css")).desired_width(ui.available_width()));
        });
        boxed(ui, width, &mut |ui| {
            ui.add(line(&mut self.search_excludes, tr!("Не искать в: bitrix/cache, node_modules").into()).desired_width(ui.available_width()))
                .on_hover_text(tr!("Папки, которые пропускаются, через запятую"));
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if self.search_job.is_some() {
                ui.spinner();
                if ui.button(tr!("Остановить")).clicked()
                    && let Some(job) = &self.search_job
                {
                    job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            } else if ui
                .add_enabled(!self.search_query.trim().is_empty(), crate::widgets::primary(tr!("Найти"), pal))
                .clicked()
            {
                start = true;
            }
            ui.label(RichText::new(&self.search_status).color(pal.subtext).small());
        });
        if start && self.search_job.is_none() {
            self.start_search(&ctx);
        }
        if self.hits.is_empty() {
            return;
        }
        let top = ui.cursor().top();
        ui.painter().hline(ui.max_rect().x_range(), top, egui::Stroke::new(1.0, pal.border));
        let base = if self.search_root.trim().is_empty() {
            self.cwd.clone()
        } else {
            self.search_root.trim().to_owned()
        };
        let re = crate::text::search::pattern(self.search_query.trim(), self.search_regex, self.search_case, self.search_word).ok();
        let mut rows: Vec<(bool, usize)> = Vec::new();
        let mut index = 0;
        while index < self.hits.len() {
            let path = &self.hits[index].0;
            let end = self.hits[index..].iter().position(|h| &h.0 != path).map_or(self.hits.len(), |n| index + n);
            let grouped = self.hits[index].1.is_some();
            if grouped {
                rows.push((true, index));
            }
            if !grouped || !self.folded.contains(path) {
                rows.extend((index..end).map(|i| (false, i)));
            }
            index = end;
        }
        let mut open = None;
        let mut flip = None;
        let row_h = crate::widgets::RESULT_ROW;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .id_salt(("tror_server_hits", self.id))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, rows.len(), |ui, range| {
                for &(header, at) in &rows[range] {
                    let (path, line, text) = &self.hits[at];
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::click());
                    if response.hovered() {
                        ui.painter().rect_filled(rect, 4.0, pal.surface_hover);
                    }
                    let painter = ui.painter_at(rect);
                    let shown = path
                        .strip_prefix(base.trim_end_matches('/'))
                        .map_or(path.as_str(), |p| p.trim_start_matches('/'));
                    let name = remote::file_name(path).to_owned();
                    let folder = remote::parent(shown);
                    if header || line.is_none() {
                        let mut x = rect.left() + 8.0;
                        if header {
                            crate::widgets::chevron(&painter, egui::pos2(x, rect.center().y), !self.folded.contains(path), pal.faint);
                            x += 16.0;
                        }
                        crate::widgets::paint_icon(&painter, egui::pos2(x, rect.center().y), false, &name, pal);
                        let drawn = painter.text(egui::pos2(x + 12.0, rect.center().y), egui::Align2::LEFT_CENTER, &name, egui::FontId::proportional(12.5), pal.text);
                        let mut right = rect.right() - 6.0;
                        if header {
                            let count = self.hits.iter().filter(|h| &h.0 == path).count();
                            let badge = painter.text(egui::pos2(right, rect.center().y), egui::Align2::RIGHT_CENTER, count.to_string(), egui::FontId::proportional(11.5), pal.accent);
                            right = badge.left() - 6.0;
                        }
                        if !folder.is_empty() && folder != "/" && folder != "." {
                            ui.painter_at(egui::Rect::from_min_max(rect.min, egui::pos2(right, rect.bottom()))).text(
                                egui::pos2(drawn.right() + 8.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                folder,
                                egui::FontId::proportional(11.5),
                                pal.faint,
                            );
                        }
                        if response.clicked() {
                            if header {
                                flip = Some(path.clone());
                            } else {
                                open = Some((path.clone(), None));
                            }
                        }
                        continue;
                    }
                    let number = painter.text(
                        egui::pos2(rect.left() + 26.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        line.unwrap_or(0).to_string(),
                        egui::FontId::monospace(11.5),
                        pal.faint,
                    );
                    let font = egui::FontId::monospace(12.0);
                    let plain = egui::TextFormat::simple(font.clone(), pal.text);
                    let marked = egui::TextFormat { background: pal.match_bg, ..egui::TextFormat::simple(font, pal.text) };
                    let trimmed = text.trim_start();
                    let mut job = egui::text::LayoutJob::default();
                    let mut at = 0;
                    if let Some(re) = &re {
                        for m in re.find_iter(trimmed).take(20) {
                            if m.start() < at || m.is_empty() {
                                continue;
                            }
                            job.append(&trimmed[at..m.start()], 0.0, plain.clone());
                            job.append(m.as_str(), 0.0, marked.clone());
                            at = m.end();
                        }
                    }
                    job.append(&trimmed[at..], 0.0, plain);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - number.right() - 14.0);
                    let galley = ui.fonts_mut(|f| f.layout_job(job));
                    painter.galley(egui::pos2(number.right() + 8.0, rect.center().y - galley.size().y / 2.0), galley, pal.text);
                    if response.clicked() {
                        open = Some((path.clone(), *line));
                    }
                }
            });
        if let Some(path) = flip
            && !self.folded.remove(&path)
        {
            self.folded.insert(path);
        }
        if let Some((path, line)) = open {
            self.open_remote_at(path, line);
        }
    }

    pub fn open_remote_at(&mut self, path: String, line: Option<usize>) {
        if let Some(line) = line {
            self.open_at.insert(path.clone(), line);
        }
        self.open_remote(path);
    }
}
