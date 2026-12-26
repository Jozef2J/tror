use serde_json::json;

use super::super::*;

impl TrorApp {
    pub(in crate::app) fn run_plugin(&mut self, index: usize, ctx: &egui::Context) {
        use crate::plugins::{Context, Input};
        let now = ctx.input(|i| i.time);
        let Some(plugin) = self
            .plugins
            .external()
            .find(|(i, _)| *i == index)
            .map(|(_, p)| p.clone())
        else {
            return;
        };
        let doc = self.docs.get(self.active);
        if doc.is_none() && plugin.input != Input::None {
            self.notify(
                tf!(
                    "Плагину «{}» нужен открытый файл",
                    "Plugin \"{}\" needs an open file",
                    plugin.name
                ),
                now,
            );
            return;
        }
        let mut context = Context {
            file: String::new(),
            dir: None,
            line: 1,
            column: 1,
            syntax: String::new(),
        };
        let mut input = String::new();
        let mut range = 0..0;
        let (mut id, mut version) = (0, 0);
        if let Some(doc) = doc {
            let (line, column) = doc.cursor_line_col();
            context = Context {
                file: doc.location().unwrap_or_default(),
                dir: doc
                    .path
                    .as_deref()
                    .and_then(|p| p.parent())
                    .map(|p| p.to_path_buf()),
                line,
                column,
                syntax: doc.syntax.clone(),
            };
            range = match plugin.input {
                Input::Selection if doc.has_selection() => doc.selection(),
                Input::None => doc.selection(),
                _ => 0..doc.len(),
            };
            if plugin.input != Input::None {
                input = doc.slice(range.clone()).to_string();
            }
            id = doc.id;
            version = doc.version;
        }
        let wake = ctx.clone();
        self.plugins
            .start(plugin, context, input, (id, version), range, move || {
                wake.request_repaint()
            });
    }

    pub(in crate::app) fn plugin_results(&mut self, now: f64) {
        use crate::plugins::Output;
        for done in self.plugins.poll() {
            let name = done.plugin.name.clone();
            for line in done.stderr.lines() {
                crate::system::trace::line(format!("[plugin {name}] {line}"), done.result.is_err());
            }
            let text = match done.result {
                Ok(text) => text,
                Err(e) => {
                    crate::system::trace::line(format!("[plugin {name}] {e}"), true);
                    self.notify(tf!("Плагин «{name}»: {e}", "Plugin \"{name}\": {e}"), now);
                    continue;
                }
            };
            let doc = self.docs.iter_mut().find(|d| d.id == done.doc);
            match (done.plugin.output, doc) {
                (Output::None, _) => {}
                (Output::Message, _) => {
                    for line in text.lines() {
                        crate::system::trace::line(format!("[plugin {name}] {line}"), false);
                    }
                    let first = text.lines().next().unwrap_or(tr!("готово")).to_owned();
                    self.notify(format!("{name}: {first}"), now);
                }
                (Output::NewTab, _) => {
                    self.new_doc();
                    if let Some(doc) = self.docs.last_mut() {
                        doc.insert_text(&text);
                        doc.move_to(0, false);
                    }
                }
                (Output::Replace | Output::Insert, Some(doc)) if doc.version == done.version => {
                    let source = doc.slice(done.range.clone()).to_string();
                    let text = match text.strip_suffix('\n') {
                        Some(cut) if !source.ends_with('\n') => {
                            cut.strip_suffix('\r').unwrap_or(cut)
                        }
                        _ => &text,
                    };
                    if done.plugin.output == Output::Insert {
                        doc.insert_text(text);
                    } else if source != text {
                        doc.replace(done.range, text, crate::text::document::EditKind::Other);
                    }
                }
                _ => self.notify(
                    tf!("Плагин «{name}»: файл изменился или закрыт, результат не применён", "Plugin \"{name}\": the file changed or was closed, the result was not applied"),
                    now,
                ),
            }
        }
    }
}

impl TrorApp {
    pub(in crate::app) fn plugin_command(&mut self, plugin: usize, command: usize) {
        let Some(id) = self
            .plugins
            .worker(plugin)
            .and_then(|p| p.commands().get(command))
            .map(|c| c.id.clone())
        else {
            return;
        };
        let target = self.active_target();
        self.plugin_send(
            plugin,
            json!({"method": "command", "params": {"id": id}}),
            target,
        );
    }

    fn plugin_open_folder(&mut self, plugin: usize, path: Option<std::path::PathBuf>) {
        let Some(dir) = path.or_else(|| crate::system::picker::files().pick_folder()) else {
            return;
        };
        if self.git_second && self.plugins.worker(plugin).is_some_and(|w|w.id()=="git") {
            self.project2.set_root(dir.clone());
            self.settings.show_attached(&mut self.dock, Pane::Project2);
        } else {
            self.project.set_root(dir.clone());
            self.settings.show_attached(&mut self.dock, Pane::Project);
        }
        let target = self.active_target();
        self.plugin_send(
            plugin,
            json!({"method": "event", "params": {"name": "folder", "path": dir.display().to_string()}}),
            target,
        );
    }

    fn plugin_open_doc(
        &mut self,
        plugin: usize,
        uri: String,
        name: String,
        label: String,
        text: String,
    ) {
        let Some(id) = self.plugins.worker(plugin).map(|w| w.id().to_owned()) else {
            return;
        };
        if let Some(index) = self.docs.iter().position(|d| d.belongs_to(&id, &uri)) {
            self.active = index;
            self.focus_editor = true;
            return;
        }
        let owner = crate::text::file::Owner {
            plugin: id,
            uri,
            label,
        };
        let mut doc = Document::for_plugin(self.next_id, owner, &name, &text);
        self.next_id += 1;
        doc.set_syntax(self.syntaxes.detect(Some(Path::new(&name)), &text));
        self.docs.push(doc);
        self.active = self.docs.len() - 1;
        self.focus_editor = true;
    }

    pub(in crate::app) fn plugin_doc_saved(&mut self, index: usize, now: f64) -> bool {
        let Some(handoff) = self.docs.get(index).and_then(Document::handoff) else {
            return false;
        };
        let owner = handoff.owner;
        let Some(plugin) = self
            .plugins
            .workers()
            .find(|(_, w)| w.id() == owner.plugin && w.broken().is_none())
            .map(|(i, _)| i)
        else {
            self.notify(
                tf!(
                    "Не сохранено: плагин «{}» не загружен",
                    "Not saved: plugin \"{}\" is not loaded",
                    owner.plugin
                ),
                now,
            );
            return false;
        };
        let title = self.docs[index].title();
        self.docs[index].mark_saved(handoff.version);
        let message = json!({"method": "event", "params": {"name": "doc_saved", "uri": owner.uri, "text": handoff.text}});
        self.plugin_send(plugin, message, Some(index));
        self.notify(
            tf!(
                "{title}: правка ждёт отправки ({})",
                "{title}: the change is waiting to be sent ({})",
                owner.label
            ),
            now,
        );
        true
    }

    pub(in crate::app) fn plugin_event(&mut self, event: &str, index: usize) {
        let Some(doc) = self.docs.get(index) else {
            return;
        };
        let mut message = json!({"method": "event", "params": {"name": event, "path": doc.location()}});
        if event == "cursorLine" {
            message["params"]["dirty"] = json!(doc.dirty());
            message["params"]["line"] = json!(doc.cursor_line_col().0);
        }
        let targets: Vec<usize> = self
            .plugins
            .workers()
            .filter(|(_, w)| w.broken().is_none() && w.wants(event))
            .map(|(i, _)| i)
            .collect();
        for plugin in targets {
            self.plugin_send(plugin, message.clone(), Some(index));
        }
    }

    pub(in crate::app) fn plugin_watch(&mut self, now: f64) {
        if self.plugins.workers().next().is_none() {
            return;
        }
        let Some(doc) = self.docs.get(self.active) else {
            return;
        };
        let (id, version, activity) = (doc.id, doc.version, doc.activity);
        if self.plugins.workers().any(|(_, w)| w.wants("cursorLine") && w.broken().is_none()) {
            let cursor = (id, doc.cursor_line_col().0, version, doc.dirty(), self.git_second);
            if self.plugin_cursor.is_none_or(|(old, _)| old != cursor) {
                self.plugin_cursor = Some((cursor, now + 0.28));
            }
            if let Some((_, at)) = self.plugin_cursor && at.is_finite() {
                if now < at {
                    self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now));
                } else {
                    self.plugin_cursor = Some((cursor, f64::INFINITY));
                    self.plugin_event("cursorLine", self.active);
                }
            }
        }
        if self.plugin_active != Some(id) {
            self.plugin_active = Some(id);
            self.plugin_seen.insert(id, version);
            self.plugin_event("activeChanged", self.active);
            return;
        }
        if self.plugin_seen.get(&id) != Some(&version) {
            let wait = 0.4 - (now - activity);
            if wait > 0.0 {
                self.ctx
                    .request_repaint_after(std::time::Duration::from_secs_f64(wait + 0.02));
                return;
            }
            self.plugin_seen.insert(id, version);
            self.plugin_event("changed", self.active);
        }
    }

    pub(in crate::app) fn plugin_finished(&mut self, now: f64) {
        use crate::plugins::wasm::Effect;
        for done in self.plugins.finished(self.project.root()) {
            let Some(name) = self
                .plugins
                .worker(done.plugin)
                .map(|w| w.name().to_owned())
            else {
                continue;
            };
            if self.perf.is_some() {
                eprintln!("плагин {name}: {:.1} мс", done.took.as_secs_f64() * 1000.0);
            }
            let outcome = done.outcome;
            let mut edits = Vec::new();
            let mut moved = false;
            for effect in outcome.effects {
                match effect {
                    Effect::Language(id, spec) => self.register_language(done.plugin, id, spec),
                    Effect::Edit(range, text) => edits.push((range, text)),
                    Effect::Select(..) => moved = true,
                    Effect::Notify(text) => self.notify(format!("{name}: {text}"), now),
                    Effect::Log(text, error) => {
                        crate::system::trace::line(format!("[plugin {name}] {text}"), error)
                    }
                    Effect::Prompt(..)
                    | Effect::Pick(..)
                    | Effect::Panel(..)
                    | Effect::ShowPanel(..) => self.plugin_effect_ui(done.plugin, effect),
                    Effect::OpenSource(relative, line) => {
                        if let Some(root) = self.project.root() {
                            self.queued.push(Action::OpenSource(root.to_owned(), relative, line));
                        }
                    }
                    Effect::OpenFile(path) => self.queued.push(Action::OpenPath(path)),
                    Effect::OpenFolder(path) => self.plugin_open_folder(done.plugin, path),
                    Effect::OpenUrl(url) => {
                        if let Err(e) = crate::text::preview::open_url(&url) {
                            self.notify(
                                tf!(
                                    "Не удалось открыть ссылку: {e}",
                                    "Could not open the link: {e}"
                                ),
                                now,
                            );
                        }
                    }
                    Effect::OpenDoc {
                        uri,
                        name,
                        label,
                        text,
                    } => self.plugin_open_doc(done.plugin, uri, name, label, text),
                    Effect::Status(text, tip, icon) => {
                        self.plugin_status.retain(|(p, ..)| *p != done.plugin);
                        self.plugin_status.push((done.plugin, text, tip, icon));
                    }
                    Effect::Peek(spec) => {
                        if let Some((at, line)) = self.peek_at {
                            self.plugin_peek = Some(super::Peek {
                                plugin: done.plugin,
                                at,
                                line,
                                spec,
                            });
                        }
                    }
                    Effect::Decorate(key, items) => {
                        if let Some((id, _)) = done.doc {
                            self.plugin_decos.insert((id, done.plugin, key), items);
                            let mut all: Vec<crate::text::editor::Decoration> = self
                                .plugin_decos
                                .iter()
                                .filter(|((doc, _, _), _)| *doc == id)
                                .flat_map(|(_, v)| v.iter().cloned())
                                .collect();
                            all.sort_by_key(|d| (d.start, d.end));
                            self.decorations.insert(id, all);
                        }
                    }
                    Effect::MergeText(path,before,after) => self.queued.push(Action::MergeText(path,before,after)),
                    Effect::ScmPair(path,base,staged) => self.queued.push(Action::ScmPair(path,base,staged)),
                    Effect::OpenTab(title, text) => {
                        self.new_doc();
                        let syntax = self.syntaxes.detect(Some(Path::new(&title)), &text);
                        if let Some(doc) = self.docs.last_mut() {
                            doc.insert_text(&text);
                            doc.move_to(0, false);
                            if self.plugins.worker(done.plugin).is_some_and(|p|p.id()=="git") {
                                doc.present_as(title,syntax);
                                doc.forget_history();
                                doc.mark_saved(doc.version);
                            } else {
                                doc.set_syntax(syntax);
                            }
                        }
                    }
                }
            }
            if (!edits.is_empty() || moved)
                && let (Some((id, version)), Some(sel)) = (done.doc, outcome.sel)
                && let Some(doc) = self.docs.iter_mut().find(|d| d.id == id)
            {
                if doc.version == version {
                    doc.apply_edits(&edits, sel);
                } else if !edits.is_empty() {
                    self.notify(
                        tf!(
                            "Плагин «{name}»: файл изменился, правки не применены",
                            "Plugin \"{name}\": the file changed, edits were not applied"
                        ),
                        now,
                    );
                }
            }
            if let Some(error) = outcome.error {
                crate::system::trace::line(format!("[plugin {name}] {error}"), true);
                self.notify(
                    tf!("Плагин «{name}»: {error}", "Plugin \"{name}\": {error}"),
                    now,
                );
            }
        }
    }
}
