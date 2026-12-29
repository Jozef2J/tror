use super::*;

impl TrorApp {
    pub(super) fn open_search(&mut self, replace: bool) {
        let picked = self.docs.get(self.active).and_then(|doc| {
            let visual = self.visual.get(&doc.id).map(|v| v.selection_text());
            let range = doc.selection();
            match visual {
                Some(text) => (!text.is_empty()).then_some(text),
                None => (!range.is_empty()).then(|| doc.selected_text()),
            }
        });
        let picked = picked.or_else(|| {
            (self.find.files && !self.find_files.query().is_empty())
                .then(|| self.find_files.query().to_owned())
        });
        self.find.files = false;
        self.find.focus = true;
        self.search.open(replace, picked);
    }

    pub(super) fn run(&mut self, action: Action, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.complete.close();
        if matches!(&action, Action::Save | Action::SaveAs)
            && matches!(self.dock.find_active_focused(), Some((_, Pane::DraftSource(_))))
        {
            self.notify(tr!("Только чтение"), now);
            return;
        }
        match action {
            Action::Draft(task) => self.draft_task(task),
                    Action::MergeText(path,before,after)=>{
                        self.open_path(&path,now);
                        if let Some(d)=self.docs.iter_mut().find(|d|d.path.as_ref()==Some(&path)) && !d.dirty() && d.text()==before {
                            d.set_text(&after);
                            self.focus_editor=true;
                            self.notify(tr!("Проверьте результат, сохраните файл и добавьте его в индекс."),now);
                        } else {
                            self.notify(tr!("Файл изменился. Откройте сравнение заново."),now);
                        }
                    }
                    Action::ScmPair(path,base,staged) => {
                        let name=path.file_name().unwrap_or_default().to_string_lossy().to_string();
                        let snapshot=|app:&mut Self,source:&str,label:&str|{
                            let title=format!("{name} · {label}");
                            if let Some(doc)=app.docs.iter().find(|d|d.is_new() && !d.dirty() && d.title()==title && d.text()==source) {return doc.id;}
                            let id=app.next_id;
                            app.next_id+=1;
                            let mut doc=Document::empty(id,0);
                            doc.set_text(source);
                            doc.present_as(title,app.syntaxes.detect(Some(&path),&doc.first_line()));
                            doc.forget_history();
                            doc.mark_saved(doc.version);
                            app.docs.push(doc);
                            app.settings.show(&mut app.dock,Pane::Doc(id));
                            id
                        };
                        let (left,right)=if let Some(index)=staged {
                            (snapshot(self,&base,"HEAD"),snapshot(self,&index,tr!("Индекс")))
                        }else{
                            self.open_path(&path,now);
                            let Some(local)=self.docs.iter().find(|d|d.path.as_ref()==Some(&path)).map(|d|d.id) else {return};
                            (snapshot(self,&base,tr!("Индекс")),local)
                        };
                        self.diff.show_pair(left,right);
                        self.focus_editor=false;
                        self.settings.show(&mut self.dock,Pane::Diff);
                    }
            Action::Scm => self.open_scm(),
            Action::New => self.new_doc(),
            Action::Open => self.open_dialog(now),
            Action::OpenFolder => {
                if let Some(dir) = crate::system::picker::files().pick_folder() {
                    self.project.set_root(dir);
                    self.settings.show_attached(&mut self.dock, Pane::Project);
                }
            }
            Action::OpenSecondFolder => {
                if let Some(dir) = crate::system::picker::files().pick_folder() {
                    self.project2.set_root(dir);
                    self.settings.show(&mut self.dock, Pane::Project2);
                }
            }
            Action::AddHosts => {
                let free = (1..self.remotes.len())
                    .find(|i| !self.host_shown(*i) && !self.remotes[*i].in_use());
                let index = match free {
                    Some(index) => Some(index),
                    None if self.remotes.len() < 16 => {
                        self.remotes
                            .push(RemotePanel::new(self.remotes.len() as u8));
                        Some(self.remotes.len() - 1)
                    }
                    None => None,
                };
                if let Some(index) = index {
                    self.settings.remember_hosts(self.remotes.len());
                    self.settings.show(&mut self.dock, Pane::hosts(index));
                }
            }
            Action::LocalDefinition(path,line) => {
                self.remember_definition();
                self.open_background(path,None,Some(line));
            }
            Action::OpenPath(path) => self.open_interactive(&path, now),
            Action::OpenSource(root, relative, line) => {
                if self.project.root() != Some(root.as_path()) {
                    return;
                }
                let Ok(path) = crate::plugins::wasm::source_path(&root, &relative) else {
                    self.notify(tr!("Этот путь недоступен для чтения исходников."), now);
                    return;
                };
                self.open_path(&path, now);
                if let Some(doc) = self.docs.get_mut(self.active)
                    && doc.path.as_ref() == Some(&path)
                {
                    doc.goto_line(line);
                }
            }
            Action::CompareServer => {
                let now = ctx.input(|i| i.time);
                self.compare_server(now);
            }
            Action::Navigate(query,direct) => self.navigate(ctx,query,direct),
            Action::Travel(forward) => self.travel(forward),
            Action::SourceLine(host,path,line) => self.open_location(host,path,line),
            Action::Jump(prefix) => {
                let root = self.project.root().map(std::path::Path::to_path_buf);
                self.jump.show(prefix, root);
            }
            Action::Print => {
                let Some(doc) = self.docs.get(self.active) else {
                    return;
                };
                let title = doc.title();
                let html = self
                    .syntaxes
                    .print_html(&doc.text(), &doc.syntax, &title);
                let file = std::env::temp_dir().join(format!("trorpad-print-{}.html", doc.id));
                let result = std::fs::write(&file, html)
                    .map_err(|e| e.to_string())
                    .and_then(|_| crate::text::preview::open_url(&file.display().to_string()));
                let text = match result {
                    Ok(()) => tr!("Открыто для печати в браузере").to_owned(),
                    Err(e) => tf!(
                        "Не удалось подготовить печать: {e}",
                        "Could not prepare printing: {e}"
                    ),
                };
                self.notify(text, now);
            }
            Action::ToggleVisual => {
                let Some(doc) = self.docs.get(self.active) else {
                    return;
                };
                let id = doc.id;
                if !crate::visual::supports(doc) {
                    self.notify(
                        tr!("Визуальный редактор доступен для HTML, PHP, Twig и новых файлов")
                            .to_string(),
                        now,
                    );
                } else if self.visual.remove(&id).is_some() {
                    self.focus_editor = true;
                } else {
                    let index = self.active;
                    self.docs[index].prefer_html();
                    let editor = crate::visual::Visual::new(&self.docs[index]);
                    self.visual.insert(id, editor);
                }
            }
            Action::OpenProject(path) => {
                if path.is_dir() {
                    self.project.set_root(path);
                    self.settings.show(&mut self.dock, Pane::Project);
                } else {
                    self.notify(
                        tf!(
                            "Папка не найдена: {}",
                            "Folder not found: {}",
                            path.display()
                        ),
                        now,
                    );
                }
            }
            Action::Save => {
                self.save(self.active, now);
            }
            Action::SaveAs => {
                self.save_as(self.active, now);
            }
            Action::SaveAll => {
                self.save_all(now);
            }
            Action::Activate(i) => {
                if i < self.docs.len() {
                    self.active = i;
                    self.focus_editor = true;
                }
            }
            Action::CloseTab(i) => self.request_close(i),
            Action::TabCmd(id, cmd) => self.tab_cmd(id, cmd, now),
            Action::Reopen => {
                while self.closed.last().is_some_and(|t| t.path.as_ref().is_some_and(|p| !p.is_file())) {
                    self.closed.pop();
                }
                if let Some(tab) = self.closed.pop() {
                    match tab.remote {
                        Some((profile, file)) => {
                            let index = self
                                .remotes
                                .iter()
                                .position(|r| r.serves(&profile))
                                .or_else(|| self.remotes.iter().position(|r| !r.in_use()))
                                .unwrap_or(0);
                            if let Err(e) = self.remotes[index].reopen(ctx, &profile, &file) {
                                self.notify(
                                    tf!(
                                        "Не удалось открыть {file}: {e}",
                                        "Could not open {file}: {e}"
                                    ),
                                    now,
                                );
                            } else if !self.host_shown(index) {
                                self.settings.show(&mut self.dock, Pane::hosts(index));
                            }
                        }
                        None => {
                            if let Some(path) = &tab.path {
                                let next = self.next_id;
                                self.open_path(path, now);
                                if let Some(doc) = self.docs.get_mut(self.active)
                                    && doc.id == next && doc.path == tab.path
                                {
                                    doc.restore_tab(&tab);
                                }
                            }
                        }
                    }
                } else {
                    self.notify(tr!("Закрытых вкладок нет"), now);
                }
            }
            Action::CloseAll => {
                if self.docs.iter().any(|d| d.dirty()) {
                    self.notify(
                        tr!("Есть несохранённые вкладки — закройте их по отдельности"),
                        now,
                    );
                    self.docs.retain(|d| d.dirty());
                    self.active = 0;
                } else {
                    self.docs.clear();
                    self.active = 0;
                }
            }
            Action::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Action::Find => self.open_search(false),
            Action::Replace => self.open_search(true),
            Action::FindNext => {
                if !self.search.step(Pending::Next) {
                    self.open_search(false);
                }
            }
            Action::FindPrev => {
                self.search.step(Pending::Prev);
            }
            Action::CloseSearch => {
                self.search.close();
                self.find.files = false;
                self.focus_editor = true;
            }
            Action::GotoLine => {
                if !self.docs.is_empty() {
                    self.goto = Some(String::new());
                }
            }
            Action::Edit(command) => {
                if let Some(doc) = self.docs.get_mut(self.active) {
                    match command {
                        "cut" => crate::text::editor::copy_selection(ctx, doc, true),
                        "copy" => crate::text::editor::copy_selection(ctx, doc, false),
                        "paste" => {
                            ctx.memory_mut(|m| {
                                m.request_focus(crate::text::editor::editor_id(doc.id))
                            });
                            ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
                        }
                        "delete" => {
                            if doc.has_selection() {
                                doc.insert_text("");
                            } else {
                                doc.delete(false);
                            }
                        }
                        "undo" => doc.undo(),
                        "redo" => doc.redo(),
                        "select_all" => doc.select_all(),
                        "comment" => doc.toggle_comment(),
                        "indent" => doc.indent(),
                        "outdent" => doc.outdent(),
                        "duplicate_line" => doc.duplicate_lines(),
                        "delete_line" => doc.delete_lines(),
                        "line_up" => doc.move_lines(true),
                        "line_down" => doc.move_lines(false),
                        "upper" => doc.transform(|t| t.to_uppercase()),
                        "lower" => doc.transform(|t| t.to_lowercase()),
                        "trim" => {
                            let count = doc.trim_trailing();
                            self.notify(
                                tf!(
                                    "Пробелы в конце строк убраны: {count}",
                                    "Trailing spaces removed: {count}"
                                ),
                                now,
                            );
                        }
                        "bookmark" => doc.toggle_mark(),
                        "bookmark_next" | "bookmark_prev" => {
                            if !doc.jump_mark(command == "bookmark_next") {
                                self.notify(
                                    tr!("Закладок нет: Ctrl+F2 ставит закладку на строку"),
                                    now,
                                );
                            }
                        }
                        "bookmark_clear" => doc.clear_marks(),
                        _ => {}
                    }
                }
                self.focus_editor = true;
            }
            Action::Fold(kind) => {
                if let Some(doc) = self.docs.get_mut(self.active) {
                    match kind {
                        0 => {
                            doc.fold_here();
                        }
                        1 => {
                            doc.unfold_here();
                        }
                        2 => doc.fold_all(),
                        _ => doc.unfold_all(),
                    }
                    doc.request_reveal();
                }
                self.focus_editor = true;
            }
            Action::ToggleTheme => self.settings.flip(crate::prefs::Flip::Theme),
            Action::ToggleWrap => self.settings.flip(crate::prefs::Flip::Wrap),
            Action::ToggleSpaces => self.settings.flip(crate::prefs::Flip::Spaces),
            Action::Zoom(step) => {
                let now = ctx.input(|i| i.time);
                if step == 0 {
                    self.settings.zoom(0.0);
                    self.notify(tr!("Размер шрифта редактора по умолчанию"), now);
                } else {
                    let size = self.settings.zoom(step as f32);
                    self.notify(tf!("Размер шрифта редактора: {}", "Editor font size: {}", size as i32), now);
                }
            }
            Action::Toggle(pane) => {
                if self.settings.is_detached(pane) {
                    self.settings.attach(pane);
                } else {
                    self.settings.toggle(&mut self.dock, pane);
                }
            }
            Action::Attach(pane) => {
                self.settings.attach(pane);
                if !matches!(pane, Pane::Doc(_)) {
                    self.settings.show(&mut self.dock, pane);
                }
            }
            Action::Show(pane) => {
                self.settings.show_attached(&mut self.dock, pane);
            }
            Action::ApplyLayout => {
                self.sizes = Default::default();
                self.settings.reset_layout();
                dock::arrange(&mut self.dock, self.settings.layout);
            }
            Action::ResetLayout => {
                self.sizes = Default::default();
                self.settings.reset_layout();
                self.dock = self.settings.default_dock();
                self.focus_editor = true;
            }
            Action::Preview => {
                let url = match self.docs.get(self.active) {
                    None => Err(tr!("Нет открытого файла").to_owned()),
                    Some(doc) => match (&doc.remote, &doc.path) {
                        (Some((profile, path)), _) => self.remotes[0].site_url(profile, path).ok_or(
                            tr!("В профиле хоста не указан адрес сайта — добавьте его в настройках профиля")
                                .to_owned(),
                        ),
                        (None, Some(path)) => self.preview.url(path),
                        _ => Err(tr!("Сначала сохраните файл на диск").to_owned()),
                    },
                };
                match url {
                    Ok(url) => match preview::open_url(&url) {
                        Ok(()) => self.notify(
                            tf!("Открыто в браузере: {url}", "Opened in the browser: {url}"),
                            now,
                        ),
                        Err(e) => self.notify(tf!("Предпросмотр: {e}", "Preview: {e}"), now),
                    },
                    Err(e) => self.notify(tf!("Предпросмотр: {e}", "Preview: {e}"), now),
                }
            }
            Action::Help(issue) => {
                let url = match (issue, crate::i18n::english()) {
                    (true, _) => crate::system::update::ISSUES,
                    (false, true) => crate::system::update::HELP,
                    (false, false) => crate::system::update::HELP_RU,
                };
                if let Err(e) = preview::open_url(url) {
                    self.notify(tf!("Не удалось открыть {url}: {e}", "Could not open {url}: {e}"), now);
                }
            }
            Action::CheckUpdates => {
                self.update.manual = true;
                self.update.rx = Some(crate::system::update::check());
                self.notify(tr!("Проверяю обновления…"), now);
            }
            Action::Related(id) => self.show_related(id, ctx),
            Action::SiteReplace => {
                self.run(Action::FindFiles, ctx);
                self.open_site(true);
            }
            Action::FindFiles => {
                let seed = self.docs.get(self.active).and_then(|doc| {
                    let range = doc.selection();
                    if !range.is_empty() && range.len() < 200 {
                        Some(doc.selected_text()).filter(|t| !t.contains('\n'))
                    } else {
                        (self.search.open && self.search.has_query()).then(|| self.search.query.clone())
                    }
                });
                self.search.close();
                self.find.files = true;
                self.find.focus = true;
                self.find_files.show(seed);
                if self.remotes.iter().any(|r| r.connected()) || self.db.site_label().is_some() {
                    self.open_site(false);
                }
            }
            Action::SearchServer(index) => {
                self.run(Action::FindFiles, ctx);
                self.find_files.search_tabs_only(false);
                self.find.scope = 2 + index;
            }
            Action::MacroRecord => {
                if self.macros.recording {
                    self.macros.recording = false;
                    let count = self.macros.events.len();
                    self.notify(
                        tf!(
                            "Макрос записан, действий: {count}",
                            "Macro recorded, actions: {count}"
                        ),
                        now,
                    );
                } else {
                    self.macros.events.clear();
                    self.macros.recording = true;
                    self.notify(
                        tr!("Идёт запись макроса — нажмите сочетание ещё раз, чтобы остановить"),
                        now,
                    );
                }
                self.focus_editor = true;
            }
            Action::MacroPlay => {
                if self.macros.recording {
                    self.notify(tr!("Сначала остановите запись макроса"), now);
                } else if self.macros.events.is_empty() {
                    self.notify(tr!("Макрос ещё не записан"), now);
                } else {
                    self.macros.play += 1;
                    self.focus_editor = true;
                }
            }
            Action::MacroDialog(save) => {
                if self.macros.recording || self.macros.events.is_empty() {
                    self.notify(tr!("Макрос ещё не записан"), now);
                } else {
                    self.macro_dialog = Some(if save {
                        MacroDialog::Save(String::new())
                    } else {
                        MacroDialog::Run(10, false)
                    });
                }
            }
            Action::MacroLoad(index, run) => {
                if let Some((name, events)) = self.settings.macro_at(index) {
                    self.macros.events = events.to_vec();
                    if run {
                        self.macros.play += 1;
                    } else {
                        self.notify(tf!("Текущий макрос: {name}", "Current macro: {name}"), now);
                    }
                    self.focus_editor = true;
                }
            }
            Action::MacroDelete(index) => {
                self.settings.remove_macro(index);
            }
            Action::Compare => {
                if let Some(doc) = self.docs.get(self.active) {
                    let next = self
                        .docs
                        .iter()
                        .cycle()
                        .skip(self.active + 1)
                        .take(self.docs.len().saturating_sub(1))
                        .next()
                        .map(|d| d.id);
                    self.diff.pair(doc.id, next);
                }
                self.settings.show(&mut self.dock, Pane::Diff);
            }
            Action::Plugin(index) => self.run_plugin(index, ctx),
            Action::PluginCommand(plugin, command) => self.plugin_command(plugin, command),
            Action::PluginPanel(plugin, panel) => self.open_plugin_panel(plugin, panel),
            Action::PluginSettings(plugin) => self.open_plugin_settings(plugin),
            Action::PluginsFolder => {
                let opened = self
                    .plugins
                    .prepare()
                    .and_then(|dir| preview::open_folder(&dir).map(|()| dir));
                match opened {
                    Ok(dir) => self.notify(
                        tf!("Папка плагинов: {}", "Plugins folder: {}", dir.display()),
                        now,
                    ),
                    Err(e) => self.notify(tf!("Папка плагинов: {e}", "Plugins folder: {e}"), now),
                }
            }
            Action::PluginsManage => self.manager = Some(Default::default()),
            Action::Agents => self.mcp_window = true,
            Action::DisablePlugin(id, key) => {
                dock::hide(&mut self.dock, Pane::Plugin(key));
                self.settings.attach(Pane::Plugin(key));
                self.plugins.reload_with(self.settings.switch_plugin(id, false));
                self.plugin_decos.clear();
                self.decorations.clear();
                self.sync_plugin_panels();
            }
            Action::PluginsReload => {
                self.plugins.reload();
                self.plugin_decos.clear();
                self.decorations.clear();
                self.plugin_active = None;
                self.sync_plugin_panels();
                let errors = self.plugins.errors.clone();
                for error in &errors {
                    crate::system::trace::line(format!("[plugin] {error}"), true);
                }
                self.notify(
                    if errors.is_empty() {
                        tf!(
                            "Плагинов загружено: {}",
                            "Plugins loaded: {}",
                            self.plugins.count()
                        )
                    } else {
                        tf!(
                            "Плагинов загружено: {}, с ошибками: {} (подробности в журнале)",
                            "Plugins loaded: {}, with errors: {} (details in the log)",
                            self.plugins.count(),
                            errors.len()
                        )
                    },
                    now,
                );
            }
            Action::Goto(id, line) => {
                if let Some(i) = self.docs.iter().position(|d| d.id == id) {
                    self.active = i;
                    self.focus_editor = true;
                    self.docs[i].goto_line(line);
                }
            }
            Action::NextTab => {
                if !self.docs.is_empty() {
                    self.active = (self.active + 1) % self.docs.len();
                    self.focus_editor = true;
                }
            }
            Action::PrevTab => {
                if !self.docs.is_empty() {
                    self.active = (self.active + self.docs.len() - 1) % self.docs.len();
                    self.focus_editor = true;
                }
            }
        }
    }
}
