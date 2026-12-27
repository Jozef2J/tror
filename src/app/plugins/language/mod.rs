mod local;
mod model;
mod view;
mod wire;

use super::super::*;
use crate::remote::{self, JournalHost};
use crate::text::editor::{DecoKind, Decoration};
use serde_json::Value;
use std::sync::{
    Weak,
    atomic::{AtomicBool, Ordering},
};
use wire::{Client, Event, Job, Query};

#[derive(Clone)]
struct Target {
    host: JournalHost,
    disk: bool,
    session: Weak<AtomicBool>,
    path: String,
}
impl Target {
    fn new(
        doc: &Document,
        remotes: &[RemotePanel],
        extensions: &[String],
        local: bool,
    ) -> Option<Self> {
        let local_path;
        let (name, path) = if let Some((name, path)) = &doc.remote {
            (Some(name), path)
        } else if local {
            local_path = local::portable(doc.path.as_ref()?);
            (None, &local_path)
        } else {
            return None;
        };
        if doc.rope().len_bytes() > 2 * 1024 * 1024
            || !model::path_ok(path, "/")
            || !extensions.iter().any(|e| {
                path.rsplit_once('.')
                    .is_some_and(|(_, x)| x.eq_ignore_ascii_case(e))
            })
        {
            return None;
        }
        let Some(name) = name else {
            return Some(Self {
                disk: true,
                host: JournalHost::from(&remote::Profile::default()),
                session: Weak::new(),
                path: path.clone(),
            });
        };
        let mut sources = remotes
            .iter()
            .filter(|p| p.connected_profile() == Some(name));
        let panel = sources.next()?;
        let host = panel.journal_host()?.clone();
        if sources.any(|p| p.journal_host() != Some(&host)) {
            return None;
        }
        if !local {
            panel.language_profile()?;
        }
        Some(Self {
            host,
            disk: false,
            session: panel.source_session()?,
            path: path.clone(),
        })
    }
    fn matches(&self, t: &Self) -> bool {
        self.disk == t.disk && self.host == t.host && self.session.ptr_eq(&t.session)
    }
    fn live(&self) -> bool {
        self.disk
            || self
                .session
                .upgrade()
                .is_some_and(|s| !s.load(Ordering::Acquire))
    }
}
struct Grant {
    target: Target,
    root: String,
    key: String,
    dirs: String,
}
struct Issue {
    span: std::ops::Range<usize>,
    message: String,
    line: usize,
    severity: u64,
}
#[derive(Default)]
pub(in crate::app) struct Language {
    owner: Option<(u64, usize)>,
    local: bool,
    dirs: String,
    disabled: [bool; 6],
    no_jquery: bool,
    extensions: Vec<String>,
    triggers: Vec<String>,
    tab: String,
    target: Option<Target>,
    grants: Vec<Grant>,
    root: String,
    client: Option<Client>,
    ready: bool,
    error: String,
    revision: Option<(u64, u64)>,
    version: u64,
    seq: u64,
    cursor: usize,
    changes: Vec<model::Change>,
    issues: Vec<Issue>,
    selected: usize,
    fix: Option<model::Change>,
    previous: String,
    signature: String,
    definition: Option<(String, usize)>,
    queued: Option<Query>,
    waiting: bool,
    due: f64,
    dirty: bool,
    jump: bool,
    keyboard: bool,
    back: Option<(String, usize)>,
}
impl Language {
    fn disconnect(&mut self) {
        self.client = None;
        self.ready = false;
        self.error.clear();
        self.revision = None;
        self.clear();
        self.back = None;
        self.jump = false;
    }
    fn clear(&mut self) {
        self.jump = false;
        self.changes.clear();
        self.keyboard = false;
        self.issues.clear();
        self.selected = 0;
        self.fix = None;
        self.signature.clear();
        self.definition = None;
        self.dirty = true;
        self.waiting = false;
        self.queued = None;
        self.seq += 1;
    }
    fn request(&mut self, q: Query) {
        self.seq += 1;
        self.queued = Some(q);
        self.waiting = true;
        self.due = 0.;
        if q == Query::Complete {
            self.changes.clear()
        }
        if q == Query::Define {
            self.signature.clear();
            self.definition = None
        }
        if matches!(q, Query::Fix(_)) {
            self.fix = None
        }
    }
    fn navigate(&mut self, tab: &str) {
        self.jump = false;
        self.tab = tab.to_owned();
        self.keyboard = tab == "complete";
        match tab {
            "complete" => self.request(Query::Complete),
            "define" => self.request(Query::Define),
            "diagnostics" if !self.issues.is_empty() => self.request(Query::Fix(self.selected)),
            _ => (),
        }
    }
    fn update_target(&mut self, next: Option<Target>) {
        self.grants.retain(|g| g.target.live());
        if self
            .target
            .as_ref()
            .zip(next.as_ref())
            .is_some_and(|(a, b)| a.matches(b) && a.path == b.path && a.live())
        {
            return;
        }
        let granted = next
            .as_ref()
            .and_then(|b| {
                self.grants
                    .iter()
                    .find(|g| g.target.matches(b) && model::path_ok(&b.path, &g.root))
            })
            .map(|g| g.root.clone());
        if self.local {
            self.dirs = next
                .as_ref()
                .and_then(|b| {
                    self.grants
                        .iter()
                        .find(|g| g.target.matches(b) && model::path_ok(&b.path, &g.root))
                })
                .map(|g| g.dirs.clone())
                .unwrap_or_default();
        }
        if granted.is_none()
            || granted.as_ref() != Some(&self.root)
            || (self.local
                && self
                    .target
                    .as_ref()
                    .zip(next.as_ref())
                    .is_some_and(|(a, b)| {
                        local::language(&a.path).map(|p| p.0)
                            != local::language(&b.path).map(|p| p.0)
                    }))
            || !self
                .target
                .as_ref()
                .zip(next.as_ref())
                .is_some_and(|(a, b)| a.matches(b))
        {
            self.disconnect();
            self.root = granted.unwrap_or_else(|| {
                next.as_ref()
                    .map(|t| remote::parent(&t.path))
                    .unwrap_or_default()
            });
        }
        self.target = next;
        self.revision = None;
    }
    fn connect(&mut self, remotes: &[RemotePanel], ctx: &egui::Context) {
        let Some(t) = self.target.as_ref() else {
            return;
        };
        let Some(g) = self.grants.iter().find(|g| {
            g.target.matches(t) && g.root == self.root && model::path_ok(&t.path, &g.root)
        }) else {
            return;
        };
        if self.local {
            let Some((kind, _)) = local::language(&t.path) else {
                return;
            };
            if self.disabled[kind] {
                return;
            }
            let endpoint = if t.disk {
                None
            } else {
                let Some(ep) = remotes
                    .iter()
                    .find(|p| {
                        p.journal_host() == Some(&t.host)
                            && p.source_session().is_some_and(|s| s.ptr_eq(&t.session))
                    })
                    .and_then(RemotePanel::endpoint)
                else {
                    self.error = tr!("Соединение закрыто").into();
                    return;
                };
                Some(ep)
            };
            self.client = Some(Client::start_local(
                local::Settings {
                    endpoint,
                    dirs: g.dirs.clone(),
                    kind,
                    jquery: !self.no_jquery,
                },
                g.root.clone(),
                ctx.clone(),
            ));
            return;
        }
        if let Some((profile, Some(key))) = credentials(t, remotes)
            && key == g.key
            && t.live()
        {
            self.client = Some(Client::start(profile, key, g.root.clone(), ctx.clone()));
        } else {
            self.error = tr!("Проверьте подключение и ключ SSH.").into()
        }
    }
    fn tick(
        &mut self,
        doc: Option<&Document>,
        remotes: &[RemotePanel],
        ctx: &egui::Context,
        now: f64,
    ) {
        let next = doc.and_then(|d| Target::new(d, remotes, &self.extensions, self.local));
        if next.is_none() && self.target.is_none() {
            return;
        }
        self.update_target(next);
        let (Some(t), Some(d)) = (&self.target, doc) else {
            return;
        };
        if self.client.is_none()
            && self.error.is_empty()
            && self.grants.iter().any(|g| g.target.matches(t))
        {
            self.connect(remotes, ctx);
        }
        if self.client.is_none() {
            return;
        }
        let at = d.sel.1;
        let stamp = (d.id, d.version);
        if self.revision != Some(stamp) {
            let editing = self.revision.is_some_and(|(id, _)| id == d.id);
            self.clear();
            self.revision = Some(stamp);
            self.version += 1;
            self.cursor = at;
            let start = model::word(&d.rope(), at).start;
            let before = d.rope().slice(start.saturating_sub(4)..start).to_string();
            if editing
                && self.tab != "settings"
                && self.triggers.iter().any(|s| before.ends_with(s))
            {
                self.tab = "complete".into()
            }
            self.queued = Some(match self.tab.as_str() {
                "complete" => Query::Complete,
                "define" => Query::Define,
                _ => Query::Sync,
            });
            self.due = if editing { now + 0.22 } else { now };
        } else if at != self.cursor {
            self.cursor = at;
            self.keyboard = false;
            self.jump = false;
            if self.tab == "complete" || self.tab == "define" {
                self.request(if self.tab == "complete" {
                    Query::Complete
                } else {
                    Query::Define
                });
                self.due = now + 0.18;
            }
        }
        while let Some(event) = self.client.as_ref().and_then(Client::poll) {
            match event {
                Event::Signature(seq, text) if seq == self.seq => self.signature = text,
                Event::Ready => self.ready = true,
                Event::Failed(s) => {
                    self.disconnect();
                    self.error = s;
                    return;
                }
                Event::Diagnostics(version, v) if version == self.version => self.diagnose(d, v),
                Event::Reply(seq, q, v) if seq == self.seq => self.reply(d, q, v),
                _ => (),
            }
        }
        if self.ready
            && let Some(query) = self.queued
        {
            if now < self.due {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(self.due - now));
                return;
            }
            let Some(t) = &self.target else { return };
            let pos = if let Query::Fix(i) = query {
                self.issues.get(i).map_or(at, |x| x.span.start)
            } else {
                at
            };
            let job = Job {
                seq: self.seq,
                version: self.version,
                path: t.path.clone(),
                text: d.rope(),
                at: pos,
                query,
            };
            if self.client.as_ref().is_some_and(|c| c.submit(job)) {
                self.queued = None;
                self.waiting = query != Query::Sync
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(50))
            }
        }
    }
    fn diagnose(&mut self, d: &Document, v: Value) {
        self.issues = v
            .as_array()
            .into_iter()
            .flatten()
            .take(200)
            .filter_map(|x| {
                let span = model::range(&d.rope(), &x["range"])?;
                Some(Issue {
                    line: d.rope().char_to_line(span.start),
                    span,
                    message: x["message"].as_str()?.chars().take(360).collect(),
                    severity: x["severity"].as_u64().unwrap_or(1),
                })
            })
            .collect();
        self.dirty = true;
        self.fix = None;
        self.selected = 0;
        if self.tab == "diagnostics" && !self.issues.is_empty() {
            self.request(Query::Fix(0))
        }
    }
    fn reply(&mut self, d: &Document, q: Query, v: Value) {
        self.waiting = false;
        match q {
            Query::Complete => self.changes = model::choices(&d.rope(), self.cursor, &v, false),
            Query::Fix(i) if i == self.selected => {
                if let Some(issue) = self.issues.get(i) {
                    let choices = model::choices(&d.rope(), issue.span.start, &v, true);
                    if choices.len() == 1 && choices.first().is_some_and(|c| c.span == issue.span) {
                        self.previous = d.rope().slice(issue.span.clone()).to_string();
                        self.fix = choices.into_iter().next()
                    }
                }
            }
            Query::Define => {
                let item = v.get(0).unwrap_or(&v);
                self.definition = (|| {
                    let path = model::from_uri(
                        item.get("uri").unwrap_or(&item["targetUri"]).as_str()?,
                        &self.root,
                    )?;
                    let line = item.get("range").unwrap_or(&item["targetSelectionRange"])["start"]
                        ["line"]
                        .as_u64()?;
                    Some((path, usize::try_from(line).ok()?.checked_add(1)?))
                })();
                if self.definition.is_none() {
                    self.jump = false
                }
            }
            _ => (),
        }
    }
    fn decorations(&self) -> Vec<Decoration> {
        let mut out = Vec::new();
        for issue in &self.issues {
            let color = Some(if issue.severity == 1 {
                [237, 108, 124]
            } else {
                [228, 181, 99]
            });
            for (kind, start, end) in [
                (DecoKind::Underline, issue.span.start, issue.span.end),
                (DecoKind::Gutter, issue.line, issue.line),
            ] {
                out.push(Decoration {
                    kind,
                    start,
                    end,
                    color,
                    message: issue.message.clone(),
                });
            }
        }
        out
    }
}
fn credentials(t: &Target, remotes: &[RemotePanel]) -> Option<(remote::Profile, Option<String>)> {
    let p = remotes
        .iter()
        .find(|p| p.source_session().is_some_and(|s| s.ptr_eq(&t.session)))?;
    let (profile, key) = p.language_profile()?;
    (JournalHost::from(profile) == t.host).then(|| (profile.clone(), key))
}

use view::Pick;
impl Language {
    fn register(&mut self, key: u64, plugin: usize, spec: Value) {
        if self.owner != Some((key, plugin)) || self.local != (spec["server"] == "local") {
            let strings = |field: &str| {
                spec[field]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            };
            *self = Self {
                owner: Some((key, plugin)),
                local: spec["server"] == "local",
                extensions: strings("extensions"),
                triggers: strings("triggers"),
                tab: "diagnostics".into(),
                ..Default::default()
            };
        }
        if let Some(page) = spec["page"].as_str()
            && page != "resume"
        {
            self.navigate(page)
        }
    }
    fn take_marks(&mut self) -> Option<(u64, Vec<Decoration>)> {
        self.dirty = false;
        self.revision
            .filter(|_| !self.issues.is_empty())
            .map(|(id, _)| (id, self.decorations()))
    }
    fn jump_ready(&self) -> bool {
        self.jump && self.definition.is_some()
    }
    fn key(&mut self, ctx: &egui::Context, completion_open: bool) -> Option<Pick> {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F12)) {
            self.navigate("define");
            self.jump = true;
        } else if self.keyboard
            && !self.changes.is_empty()
            && self.tab == "complete"
            && !completion_open
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            return Some(Pick::Insert(0));
        }
        None
    }
    fn permission(&mut self, allow: bool, remotes: &[RemotePanel]) {
        let Some(t) = self.target.clone() else { return };
        self.disconnect();
        self.grants.retain(|g| !g.target.matches(&t));
        if !allow {
            self.dirs.clear();
            return;
        }
        if self.local {
            if t.live()
                && model::path_ok(&t.path, &self.root)
                && local::folders(&self.dirs).is_ok()
                && crate::plugins::gate::local_sources(&t.path, &self.root, &self.dirs)
            {
                self.grants.push(Grant {
                    target: t,
                    root: self.root.clone(),
                    key: String::new(),
                    dirs: self.dirs.clone(),
                });
                self.tab = "diagnostics".into();
            } else {
                self.error = tr!("Проверьте корень проекта и папки исходников.").into()
            }
            return;
        }
        if let Some((profile, Some(fingerprint))) = credentials(&t, remotes)
            && t.live()
            && model::path_ok(&t.path, &self.root)
            && crate::plugins::gate::language_host(&profile, &fingerprint)
        {
            self.grants.push(Grant {
                target: t,
                root: self.root.clone(),
                key: fingerprint,
                dirs: String::new(),
            });
            self.tab = "diagnostics".into();
        } else {
            self.error = tr!("Проверьте подключение и ключ SSH.").into()
        }
    }
    fn edit(&mut self, pick: Pick, doc: &mut Document) -> bool {
        if let Pick::Issue(index) = pick {
            if let Some(issue) = self.issues.get(index) {
                doc.move_to(issue.span.start, false);
                self.selected = index;
                self.request(Query::Fix(index));
                return true;
            }
            return false;
        }
        let change = if let Pick::Insert(i) = pick {
            self.changes.get(i)
        } else {
            self.fix.as_ref()
        };
        if let Some(c) = change {
            doc.replace(
                c.span.clone(),
                &c.insert,
                crate::text::document::EditKind::Other,
            );
            self.tab = "diagnostics".into();
            self.revision = None;
            self.clear();
            return true;
        }
        false
    }
    fn travel(&mut self, back: bool, doc: &Document) -> Option<Action> {
        if back {
            self.back = None;
            return Some(Action::Travel(false));
        }
        let (path, line) = self.definition.clone()?;
        let t = self.target.as_ref()?;
        if !t.live() || !model::path_ok(&path, &self.root) {
            return None;
        }
        self.jump = false;
        self.back = Some((t.path.clone(), doc.cursor_line_col().0));
        if t.disk {
            return Some(Action::LocalDefinition(local::native(&path), line));
        }
        Some(Action::SourceLine(t.host.clone(), path, line))
    }
}
impl TrorApp {
    pub(in crate::app) fn register_language(&mut self, plugin: usize, id: String, spec: Value) {
        let Some(w) = self.plugins.worker(plugin) else {
            return;
        };
        if !w.panels().iter().any(|panel| panel.id == id) {
            return;
        }
        let key = dock::plugin_key(w.id(), &id);
        if self.language.owner != Some((key, plugin)) {
            self.reset_language()
        }
        self.language.register(key, plugin, spec);
    }
    pub(in crate::app) fn reset_language(&mut self) {
        if let Some((_, plugin)) = self.language.owner {
            self.language = Language::default();
            self.mark_language(plugin);
        }
    }
    fn mark_language(&mut self, plugin: usize) {
        let mut changed = Vec::new();
        self.plugin_decos.retain(|(doc, p, k), _| {
            if *p == plugin && k == "lsp" {
                changed.push(*doc);
                false
            } else {
                true
            }
        });
        if let Some((id, items)) = self.language.take_marks() {
            self.plugin_decos.insert((id, plugin, "lsp".into()), items);
            if !changed.contains(&id) {
                changed.push(id)
            }
        }
        for id in changed {
            let mut all: Vec<_> = self
                .plugin_decos
                .iter()
                .filter(|((doc, _, _), _)| *doc == id)
                .flat_map(|(_, v)| v.iter().cloned())
                .collect();
            all.sort_by_key(|d| (d.start, d.end));
            self.decorations.insert(id, all);
        }
    }
    pub(in crate::app) fn poll_language(&mut self, now: f64) {
        let Some((key, p)) = self.language.owner else {
            return;
        };
        if !(dock::has(&self.dock, Pane::Plugin(key))
            || self.settings.is_detached(Pane::Plugin(key)))
            || self.plugins.worker(p).is_none_or(|w| w.broken().is_some())
        {
            self.reset_language();
            return;
        }
        self.language
            .tick(self.docs.get(self.active), &self.remotes, &self.ctx, now);
        if self.language.dirty {
            self.mark_language(p)
        }
        if self.language.jump_ready() {
            self.language_action(Pick::Open)
        }
    }
    pub(in crate::app) fn language_key(&mut self, ctx: &egui::Context) {
        let Some((key, _)) = self.language.owner else {
            return;
        };
        if !self.language.ready
            || self.console.focused()
            || !self
                .dock
                .iter_leaves()
                .any(|(_, leaf)| leaf.tabs().get(leaf.active.0) == Some(&Pane::Plugin(key)))
            || !self.language.current(self.docs.get(self.active))
        {
            return;
        }
        if let Some(pick) = self.language.key(ctx, self.complete.open) {
            self.language_action(pick)
        }
    }
    pub(in crate::app) fn language_view(&mut self, key: u64, ui: &mut Ui, pal: &Palette) -> bool {
        if !matches!(self.language.owner, Some((k, _)) if k == key) {
            return false;
        }
        let pick = egui::Frame::new()
            .inner_margin(Margin::same(9))
            .show(ui, |ui| self.language.show(ui, pal))
            .inner;
        if let Some(pick) = pick {
            self.language_action(pick)
        }
        true
    }
    fn language_action(&mut self, pick: Pick) {
        let Some((key, p)) = self.language.owner else {
            return;
        };
        let l = &mut self.language;
        match pick {
            Pick::Local(page) => l.navigate(page),
            Pick::Refresh => {
                l.disconnect();
                self.mark_language(p);
            }
            Pick::Page(page) => {
                if let Some(w) = self.plugins.worker(p)
                    && let Some(panel) = w
                        .panels()
                        .iter()
                        .find(|def| dock::plugin_key(w.id(), &def.id) == key)
                {
                    let msg = serde_json::json!({"method":"event","params":{"name":"panel","panel":panel.id,"id":page,"value":null}});
                    self.plugin_send(p, msg, self.active_target());
                }
            }
            Pick::Disable => {
                if let Some(w) = self.plugins.worker(p) {
                    self.queued
                        .push(Action::DisablePlugin(w.id().to_owned(), key));
                }
            }
            Pick::Grant | Pick::Revoke => {
                l.permission(matches!(pick, Pick::Grant), &self.remotes);
                self.mark_language(p);
            }
            _ if !l.current(self.docs.get(self.active)) => return,
            Pick::Issue(_) | Pick::Insert(_) | Pick::Fix => {
                if let Some(d) = self.docs.get_mut(self.active)
                    && l.edit(pick, d)
                {
                    self.focus_editor = true;
                    self.complete.close();
                }
            }
            Pick::Open | Pick::Back => {
                if let Some(d) = self.docs.get(self.active)
                    && let Some(action) = l.travel(matches!(pick, Pick::Back), d)
                {
                    self.queued.push(action)
                }
            }
        }
        self.ctx.request_repaint();
    }
}
impl Language {
    fn current(&self, doc: Option<&Document>) -> bool {
        doc.is_some_and(|d| {
            self.revision == Some((d.id, d.version))
                && self.cursor == d.sel.1
                && self.target.as_ref().is_some_and(Target::live)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;
    #[test]
    fn permission_ends_on_disconnect() {
        let session = std::sync::Arc::new(AtomicBool::new(false));
        let target = Target {
            session: std::sync::Arc::downgrade(&session),
            disk: false,
            host: JournalHost::from(&remote::Profile::default()),
            path: "/www/test.php".into(),
        };
        let mut l = Language {
            target: Some(target.clone()),
            grants: vec![Grant {
                target: target.clone(),
                root: "/www".into(),
                key: "test".into(),
                dirs: String::new(),
            }],
            ..Default::default()
        };
        session.store(true, Ordering::Release);
        l.update_target(None);
        assert!(l.grants.is_empty());
        assert!(!target.live());
    }
    #[test]
    fn edit_invalidates_previous_suggestions() {
        let mut d = Document::from_text("$a->activ()");
        d.move_to(6, false);
        let session = std::sync::Arc::new(AtomicBool::new(false));
        let mut l = Language {
            target: Some(Target {
                session: std::sync::Arc::downgrade(&session),
                disk: false,
                host: JournalHost::from(&remote::Profile::default()),
                path: "/www/test.php".into(),
            }),
            revision: Some((d.id, d.version)),
            cursor: 6,
            seq: 4,
            ..Default::default()
        };
        l.reply(&d, Query::Complete, json!([{"label":"active"}]));
        assert!(l.current(Some(&d)));
        assert_eq!(l.changes.len(), 1);
        d.insert_text("b");
        assert!(!l.current(Some(&d)));
        l.clear();
        assert!(l.changes.is_empty());
        assert_ne!(l.seq, 4);
    }
    #[test]
    fn language_tabs_are_reachable_in_narrow_and_wide_docks() {
        for (width, dark) in [(180., false), (420., true)] {
            let pal = crate::theme::palette(dark, 0, &Default::default());
            let mut harness = Harness::builder()
                .with_size(egui::vec2(width, 420.))
                .build_ui_state(
                    move |ui, state: &mut (Language, bool)| {
                        if matches!(state.0.show(ui, &pal), Some(Pick::Page("complete"))) {
                            state.1 = true
                        }
                    },
                    (Language::default(), false),
                );
            harness.run_steps(3);
            harness.get_by_label(tr!("Подсказки")).click();
            harness.run_steps(3);
            assert!(harness.state().1);
        }
    }
}
