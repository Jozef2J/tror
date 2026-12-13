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
        let mut ended = Vec::new();
        let mut notes = Vec::new();
        for (id, job) in &self.follows {
            let Some(doc) = self.docs.iter_mut().find(|d| d.id == *id) else {
                job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                ended.push(*id);
                continue;
            };
            while let Ok(event) = job.rx.try_recv() {
                match event {
                    crate::remote::SearchEvent::Hit { text, .. } => {
                        let start = doc.append_tail(&text);
                        let marks = self.decorations.entry(*id).or_default();
                        let mut at = start;
                        for line in text.split_inclusive('\n') {
                            let size = line.chars().count();
                            let lower = line.to_lowercase();
                            let color = if ["fatal error", "parse error", "php error", "uncaught", "[error]", "[crit]", "[emerg]", " error:"].iter().any(|k| lower.contains(k)) {
                                Some([243, 139, 168])
                            } else if ["warning", "[warn]", "deprecated"].iter().any(|k| lower.contains(k)) {
                                Some([249, 226, 175])
                            } else {
                                None
                            };
                            if color.is_some() {
                                marks.push(crate::text::editor::Decoration {
                                    kind: crate::text::editor::DecoKind::Highlight,
                                    start: at,
                                    end: at + size.saturating_sub(1),
                                    color,
                                    message: String::new(),
                                });
                            }
                            at += size;
                        }
                    }
                    crate::remote::SearchEvent::Failed(e) => {
                        notes.push(tf!("Слежение за файлом: {e}", "Following the file: {e}"));
                        ended.push(*id);
                    }
                    crate::remote::SearchEvent::Done(_) => ended.push(*id),
                    crate::remote::SearchEvent::Status(_) => {}
                }
            }
        }
        self.follows.retain(|(id, _)| !ended.contains(id));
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
                    let wake = ctx.clone();
                    let job = crate::remote::follow(profile, known, &path, move || wake.request_repaint());
                    let mut doc = Document::empty(self.next_id, 0);
                    doc.present_as(format!("{} · tail", crate::remote::file_name(&path)), "Plain Text".into());
                    self.next_id += 1;
                    self.follows.push((doc.id, job));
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
