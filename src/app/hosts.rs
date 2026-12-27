use super::*;

impl TrorApp {
    pub(super) fn pane_dialogs(&mut self, pane: Pane, ctx: &egui::Context, pal: &Palette) {
        match pane {
            Pane::Hosts | Pane::Hosts2 | Pane::HostsN(_) => {
                let Some(index) = pane.host_index() else {
                    return;
                };
                if let Some(panel) = self.remotes.get_mut(index) {
                    let events = panel.dialogs(ctx, pal);
                    self.remote_events(ctx, index, events);
                }
            }
            Pane::Console => self.console.dialogs(ctx, pal),
            Pane::Project => self.project.dialogs(ctx, pal),
            Pane::Db => self.db.dialogs(ctx, pal),
            _ => {}
        }
    }

    pub(super) fn hosts_panes(&self) -> Vec<Pane> {
        (0..self.remotes.len()).map(Pane::hosts).collect()
    }

    pub(super) fn host_shown(&self, index: usize) -> bool {
        let pane = Pane::hosts(index);
        dock::has(&self.dock, pane) || self.settings.is_detached(pane)
    }

    pub(super) fn trim_hosts(&mut self) {
        while self.remotes.len() > 1 {
            let last = self.remotes.len() - 1;
            if self.host_shown(last) || self.remotes[last].in_use() {
                break;
            }
            self.remotes.pop();
        }
        self.settings.remember_hosts(self.remotes.len());
    }

    pub(super) fn poll_follows(&mut self, now: f64) {
        let mut notes = Vec::new();
        self.follows.retain(|id, stream| {
            let Some(doc) = self.docs.iter_mut().find(|d| d.id == *id) else {
                self.decorations.remove(id);
                return false;
            };
            if doc.dirty() || doc.has_path() {
                self.decorations.remove(id);
                notes.push(tr!("Слежение остановлено, чтобы сохранить правки во вкладке.").to_owned());
                return false;
            }
            if let Some(e) = stream.poll(&self.ctx, doc, self.decorations.entry(*id).or_default()) {
                notes.push(tf!("Слежение за файлом: {e}", "Following the file: {e}"));
            }
            true
        });
        for note in notes {
            self.notify(note, now);
        }
    }

    pub(super) fn remote_events(&mut self, ctx: &egui::Context, from: usize, events: Vec<PanelEvent>) {
        let now = ctx.input(|i| i.time);
        for event in events {
            match event {
                PanelEvent::Tree(tree) => {
                    self.settings.view_as_tree(true, tree);
                }
                PanelEvent::Publish(to, paths) => {
                    self.publish.scan(ctx, &self.remotes, from, to as usize, paths);
                    self.queued.push(Action::Show(Pane::Publish));
                }
                PanelEvent::FindFiles => self.queued.push(Action::SearchServer(from)),
                PanelEvent::Send { target, files } => {
                    if let Some(dir) = self
                        .remotes
                        .get(target as usize)
                        .filter(|p| p.peer_label().is_some())
                        .map(|p| p.cwd().to_owned())
                        && let Some(panel) = self.remotes.get_mut(from)
                    {
                        panel.relay(files, target, &dir);
                    }
                }
                PanelEvent::Receive(dragged) => {
                    let Some(dir) = self.remotes.get(from).map(|p| p.cwd().to_owned()) else {
                        continue;
                    };
                    if let Some(source) = self.remotes.get_mut(dragged.panel as usize) {
                        source.relay(dragged.paths, from as u8, &dir);
                    }
                }
                PanelEvent::Relay { target, path, data } => {
                    match self
                        .remotes
                        .get_mut(target as usize)
                        .filter(|p| p.peer_label().is_some())
                    {
                        Some(panel) => panel.receive(path, data),
                        None => self.notify(tr!("Передача отменена: второй сервер отключён"), now),
                    }
                }
                PanelEvent::Toast(text) => self.notify(text, now),
                PanelEvent::LocalChanged => {
                    self.project.reload();
                    self.project2.reload();
                }
                PanelEvent::Conflict {
                    profile,
                    doc,
                    path,
                    server,
                } => {
                    self.close_after_upload.remove(&doc.0);
                    if self.conflicts.iter().any(|c| c.doc == doc.0 && c.profile == profile && c.path == path) {
                        continue;
                    }
                    let queued = self.conflicts.iter().map(|c| c.server.len()).sum::<usize>();
                    if self.conflicts.len() >= 16 || (!self.conflicts.is_empty() && queued.saturating_add(server.len()) > 64 * 1024 * 1024) {
                        self.notify(tf!("Конфликт в {path}. Повторите сохранение после разбора остальных файлов.", "Conflict in {path}. Save again after resolving the other files."), now);
                        continue;
                    }
                    self.conflicts.push_back(Conflict {
                        profile,
                        doc: doc.0,
                        path,
                        server,
                    });
                }
                PanelEvent::Compare {
                    profile,
                    path,
                    server,
                } => {
                    let now = ctx.input(|i| i.time);
                    if let Some(index) = self.docs.iter().position(|d| {
                        d.remote
                            .as_ref()
                            .is_some_and(|(p, r)| *p == profile && *r == path)
                    }) {
                        self.show_server_diff(index, &profile, &path, server, now);
                    }
                }
                PanelEvent::Follow(path) => {
                    let Some((profile, known)) = self.remotes.get(from).and_then(|p| p.selected_profile()) else {
                        continue;
                    };
                    let host = crate::remote::JournalHost::from(profile);
                    if self.remotes[from].journal_host() != Some(&host) {
                        continue;
                    }
                    if let Some(index) = self.docs.iter().position(|d| self.follows.get(&d.id).is_some_and(|s| s.matches(&host, &path))) {
                        self.active = index;
                        if let Some(stream) = self.follows.get_mut(&self.docs[index].id) {
                            stream.start(profile, known, ctx, true);
                        }
                        continue;
                    }
                    let mut doc = Document::empty(self.next_id, 0);
                    doc.present_as(format!("{} · tail", crate::remote::file_name(&path)), "Plain Text".into());
                    self.next_id += 1;
                    self.follows.insert(doc.id, files::logs::Stream::new(profile, path, known, ctx));
                    self.docs.push(doc);
                    self.active = self.docs.len() - 1;
                }
                PanelEvent::Console(profile) => {
                    self.console.open_here(*profile, ctx);
                    self.settings.show(&mut self.dock, Pane::Console);
                }
                PanelEvent::Listed {
                    profile,
                    dir,
                    names,
                } => {
                    for doc in &mut self.docs {
                        if let Some((p, path)) = &doc.remote
                            && *p == profile
                            && crate::remote::parent(path) == dir
                        {
                            let exists = names.iter().any(|n| n == crate::remote::file_name(path));
                            doc.set_missing(!exists);
                        }
                    }
                }
                PanelEvent::Uploaded { doc, path, change } => {
                    if let Some(host)=self.remotes.get(from).and_then(|r|r.journal_host()) {
                        self.navigation.changed(host,&path);
                    }
                    let saved = change.as_ref().map(|change| change.after);
                    let profile = change.as_ref().map(|s| s.host.name.as_str());
                    let target = self.docs.iter().position(|d| {
                        d.id == doc.0 && d.remote.as_ref().is_some_and(|(host, file)| {
                            *file == path && profile.is_none_or(|name| name == host)
                        })
                    });
                    if let Some(change) = change {
                        self.journal.uploaded(*change, &path, doc.0);
                    }
                    if let Some(i) = target {
                        self.conflicts.retain(|c| c.doc != doc.0);
                        self.docs[i].finish_upload(doc.1, saved);
                        self.file_jobs.saved(&self.docs[i], true);
                        if self.close_after_upload.remove(&doc.0) == Some(doc.1) && !self.docs[i].dirty() {
                            self.remove_doc(i);
                        }
                    }
                    self.notify(
                        tf!(
                            "Сохранено на сервере: {path}",
                            "Saved on the server: {path}"
                        ),
                        now,
                    );
                }
                PanelEvent::Open {
                    profile,
                    path,
                    data,
                    line,
                } => {
                    let target = Some((profile.clone(), path.clone()));
                    if let Some(i) = self.docs.iter().position(|d| d.remote == target) {
                        self.active = i;
                        self.focus_editor = true;
                        match line {
                            Some(line) => self.docs[i].goto_line(line),
                            None => {
                                self.notify(tr!("Файл уже открыт — показана открытая вкладка"), now)
                            }
                        }
                        continue;
                    }
                    if data.len() >= files::background::LARGE || data.starts_with(&[0x1f, 0x8b]) {
                        self.open_background(PathBuf::from(&path), Some((profile, data)), line);
                        continue;
                    }
                    match Document::open_remote(self.next_id, &profile, &path, data) {
                        Ok(mut doc) => {
                            self.next_id += 1;
                            doc.set_syntax(self.syntaxes.detect(Some(Path::new(&path)), &doc.first_line()));
                            if let Some(line) = line {
                                doc.goto_line(line);
                            }
                            self.docs.push(doc);
                            self.active = self.docs.len() - 1;
                            self.focus_editor = true;
                        }
                        Err(e) => self.notify(
                            tf!(
                                "Не удалось открыть {path}: {e}",
                                "Could not open {path}: {e}"
                            ),
                            now,
                        ),
                    }
                }
            }
        }
    }
}
