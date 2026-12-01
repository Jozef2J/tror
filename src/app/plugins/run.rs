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

    pub(in crate::app) fn plugin_event(&mut self, event: &str, index: usize) {
        let Some(doc) = self.docs.get(index) else {
            return;
        };
        let message = json!({"method": "event", "params": {"name": event, "path": doc.location()}});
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
        for done in self.plugins.finished() {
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
                    Effect::OpenFile(path) => self.queued.push(Action::OpenPath(path)),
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
                    Effect::OpenTab(title, text) => {
                        self.new_doc();
                        let syntax = self.syntaxes.detect(Some(Path::new(&title)), &text);
                        if let Some(doc) = self.docs.last_mut() {
                            doc.insert_text(&text);
                            doc.move_to(0, false);
                            doc.set_syntax(syntax);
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
