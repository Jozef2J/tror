use super::*;
use crate::text::document::content_hash;
use crate::text::recover::Entry;
use ropey::Rope;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

mod view;

#[derive(Default)]
pub(in crate::app) struct Drafts {
    items: Vec<Draft>,
    selected: Option<usize>,
    result: Option<Outcome>,
    message: Option<String>,
}

struct Draft {
    id: u64,
    title: String,
    time: String,
    syntax: String,
    entry: Entry,
    text: Rope,
    version: u64,
    protect_local: bool,
    image: crate::text::file::FileImage,
    pending: Option<Receiver<Result<Review, String>>>,
    review: Option<Review>,
    error: Option<String>,
}

struct Review {
    source: Rope,
    changed: Option<bool>,
    rows: Vec<[Option<usize>; 2]>,
    limited: bool,
}

struct Outcome {
    title: &'static str,
    tabs: Vec<(Pane, String)>,
    copies: Vec<(u64, u64)>,
    source: Option<u64>,
    previous: Option<u64>,
}

#[derive(Clone, Copy)]
pub(in crate::app) enum Task {
    List,
    Check(usize),
    Copy(Option<usize>),
    Keep(usize),
    Both(usize),
    Show(Pane),
    Undo,
}

impl Review {
    fn build(data: Vec<u8>, draft: &Rope, base: Option<u64>) -> Result<Self, String> {
        if data.len() > 32 * 1024 * 1024 {
            return Err(tr!("Оригинал слишком большой для сравнения").into());
        }
        let changed = base.map(|h| h != content_hash(&data));
        let source = Document::open_bytes(0, Path::new(""), data)?.rope();
        let mut rows = Vec::new();
        let mut limited = false;
        if source != *draft {
            if source.len_lines().max(draft.len_lines()) > 300_000 {
                limited = true;
            } else {
                let left = source.to_string();
                let right = draft.to_string();
                let diff = similar::TextDiff::configure()
                    .deadline(Instant::now() + Duration::from_millis(350))
                    .diff_lines(&left, &right);
                'changes: for op in diff.ops() {
                    if matches!(op, similar::DiffOp::Equal { .. }) {
                        continue;
                    }
                    let mut a = op.old_range();
                    let mut b = op.new_range();
                    while !a.is_empty() || !b.is_empty() {
                        if rows.len() == 2000 {
                            limited = true;
                            break 'changes;
                        }
                        rows.push([a.next(), b.next()]);
                    }
                }
            }
        }
        Ok(Self {
            source,
            changed,
            rows,
            limited,
        })
    }
}

impl Draft {
    fn origin(&self) -> String {
        if let Some((host, path)) = &self.entry.remote {
            format!("{host}  ·  {path}")
        } else if let Some(path) = &self.entry.path {
            path.display().to_string()
        } else {
            tr!("Новый файл").into()
        }
    }

    fn server<'a>(&self, panels: &'a [RemotePanel]) -> Option<&'a RemotePanel> {
        let (host, _) = self.entry.remote.as_ref()?;
        panels
            .iter()
            .find(|p| p.connected_profile() == Some(host.as_str()))
    }

    fn start(&mut self, ctx: egui::Context, panels: &[RemotePanel]) -> Result<(), String> {
        if self.pending.is_some() {
            return Ok(());
        }
        self.review = None;
        self.error = None;
        let local = self.entry.path.clone();
        let remote = match &self.entry.remote {
            Some((_, path)) => Some(
                self.server(panels)
                    .ok_or(tr!("Нет связи"))?
                    .draft_source(path.clone())?,
            ),
            None if local.is_none() => {
                return Err(tr!("У черновика ещё нет исходного файла").into());
            }
            None => None,
        };
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let draft = self.text.clone();
        let base = self.entry.base;
        std::thread::spawn(move || {
            let data = match remote {
                Some(rx) => rx
                    .recv_timeout(Duration::from_secs(125))
                    .unwrap_or_else(|_| Err(tr!("Нет связи").into())),
                None => local
                    .as_deref()
                    .ok_or_else(|| tr!("Не удалось прочитать оригинал").to_owned())
                    .and_then(read_local),
            };
            let _ = tx.send(data.and_then(|data| Review::build(data, &draft, base)));
            ctx.request_repaint();
        });
        Ok(())
    }

    fn poll(&mut self) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Ok(Ok(review)) => self.review = Some(review),
            Ok(Err(e)) => self.error = Some(e),
            Err(TryRecvError::Disconnected) => {
                self.error = Some(tr!("Не удалось прочитать оригинал").into())
            }
            Err(TryRecvError::Empty) => return,
        }
        self.pending = None;
    }

    fn copy(&self, id: u64) -> Document {
        let title = &self.title;
        Document::local_copy(
            &self.image,
            id,
            tf!("{title} · копия", "{title} · copy"),
            self.syntax.clone(),
        )
    }
}

fn read_local(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    file.take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    Ok(data)
}

impl Drafts {
    pub(in crate::app) fn add(
        &mut self,
        doc: &Document,
        entry: Entry,
        dir: &Path,
        protect_local: bool,
    ) {
        let time = dir
            .join(format!("{}.txt", entry.id))
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .map(|t| {
                chrono::DateTime::<chrono::Local>::from(t)
                    .format("%d.%m %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        self.items.push(Draft {
            id: doc.id,
            title: doc.title(),
            syntax: doc.syntax.clone(),
            time,
            text: doc.rope(),
            version: doc.version,
            protect_local,
            image: doc.file_image(),
            entry,
            pending: None,
            review: None,
            error: None,
        });
    }

    pub(in crate::app) fn available(&self) -> bool {
        !self.items.is_empty()
    }

    pub(in crate::app) fn restored(&self, doc: &Document) -> bool {
        doc.dirty() && self.find(doc.id).is_some_and(|row| row.entry.matches(doc))
    }

    pub(in crate::app) fn needs_save_as(&self, doc: &Document) -> bool {
        doc.has_path()
            && self.find(doc.id).is_some_and(|row| {
                row.protect_local && row.entry.matches(doc) && doc.recovery_hash() == row.entry.base
            })
    }

    fn find(&self, id: u64) -> Option<&Draft> {
        self.items.iter().find(|d| d.id == id)
    }

    pub(in crate::app) fn source_title(&self, id: u64) -> String {
        let Some(item) = self.find(id) else {
            return tr!("Оригинал").into();
        };
        let title = &item.title;
        if item.entry.remote.is_some() {
            tf!("{title} · сервер", "{title} · server")
        } else {
            tf!("{title} · диск", "{title} · disk")
        }
    }
}

impl TrorApp {
    fn show_draft_tab(&mut self, pane: Pane) {
        if let Pane::Doc(id) = pane {
            let Some(index) = self.docs.iter().position(|doc| doc.id == id) else {
                self.drafts.message = Some(tr!("Вкладка уже закрыта").into());
                return;
            };
            self.active = index;
            self.focus_editor = true;
        }
        self.settings.attach(pane);
        self.settings.show(&mut self.dock, pane);
    }

    pub(in crate::app) fn draft_task(&mut self, task: Task) {
        self.drafts.message = None;
        let previous = self.docs.get(self.active).map(|d| d.id);
        match task {
            Task::List => {
                self.drafts.selected = None;
                self.drafts.result = None;
            }
            Task::Show(pane) => self.show_draft_tab(pane),
            Task::Check(i) => {
                let Some(row) = self.drafts.items.get_mut(i) else {
                    return;
                };
                self.drafts.result = None;
                self.drafts.selected = Some(i);
                let pane = Pane::DraftSource(row.id);
                if dock::has(&self.dock, pane) || self.settings.is_detached(pane) {
                    return;
                }
                if let Err(e) = row.start(self.ctx.clone(), &self.remotes) {
                    row.error = Some(e);
                }
            }
            Task::Copy(which) => {
                let mut tabs = Vec::new();
                let mut copies = Vec::new();
                for (i, row) in self.drafts.items.iter().enumerate() {
                    if which.is_some_and(|n| n != i) {
                        continue;
                    }
                    let doc = row.copy(self.next_id);
                    self.next_id += 1;
                    copies.push((doc.id, doc.version));
                    tabs.push((Pane::Doc(doc.id), doc.title()));
                    self.docs.push(doc);
                }
                let Some((first, _)) = tabs.first() else {
                    return;
                };
                self.show_draft_tab(*first);
                let title = if which.is_none() {
                    tr!("Открыты локальные копии")
                } else {
                    tr!("Открыта локальная копия")
                };
                self.drafts.result = Some(Outcome {
                    title,
                    tabs,
                    copies,
                    previous,
                    source: None,
                });
            }
            Task::Both(i) | Task::Keep(i) => {
                let Some(row) = self.drafts.items.get(i) else {
                    return;
                };
                let (id, name) = (row.id, row.title.clone());
                if !self.docs.iter().any(|d| d.id == id) {
                    self.draft_task(Task::Copy(Some(i)));
                    return;
                }
                let mut tabs = vec![(Pane::Doc(id), name)];
                let mut source = None;
                let title = if matches!(task, Task::Both(_)) && row.review.is_some() {
                    let pane = Pane::DraftSource(id);
                    if !dock::has(&self.dock, pane) && !self.settings.is_detached(pane) {
                        source = Some(id);
                    }
                    tabs.push((pane, self.drafts.source_title(id)));
                    self.show_draft_tab(pane);
                    tr!("Обе версии открыты")
                } else {
                    tr!("Черновик оставлен в редакторе")
                };
                self.show_draft_tab(Pane::Doc(id));
                self.drafts.result = Some(Outcome {
                    title,
                    tabs,
                    copies: Vec::new(),
                    previous,
                    source,
                });
            }
            Task::Undo => {
                let Some(result) = self.drafts.result.take() else {
                    return;
                };
                for (id, version) in result.copies {
                    if let Some(index) = self.docs.iter().position(|d| d.id == id) {
                        let doc = &self.docs[index];
                        if doc.version == version
                            && doc.is_new()
                            && doc.dirty()
                            && !doc.pinned
                            && !self.file_jobs.writing(id)
                        {
                            self.remove_doc(index);
                        } else {
                            self.drafts.message =
                                Some(tr!("Изменённые копии оставлены открытыми").into());
                        }
                    }
                }
                if let Some(id) = result.source {
                    self.settings.attach(Pane::DraftSource(id));
                    dock::hide(&mut self.dock, Pane::DraftSource(id));
                }
                if let Some(id) = result
                    .previous
                    .filter(|id| self.docs.iter().any(|d| d.id == *id))
                {
                    self.show_draft_tab(Pane::Doc(id));
                }
            }
        }
        self.ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::uitest::{app, sandbox};
    use crate::text::recover::{Recovery, pending};
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn draft_review_tracks_source_without_overriding_the_server_save_guard() {
        let root = tempfile::tempdir().unwrap();
        let data = b"alpha\nbeta\n";
        let mut doc = Document::open_remote(12, "demo", "/a.js", data.to_vec()).unwrap();
        doc.set_text("alpha\nupdated\nnew\n");
        Recovery::default().snapshot(root.path(), &[doc]).unwrap();
        let (entry, body) = pending(root.path()).pop().unwrap();
        assert_eq!(entry.base, Some(content_hash(data)));
        let text = Rope::from_str(&body);
        let same = Review::build(data.to_vec(), &text, entry.base).unwrap();
        assert_eq!(same.changed, Some(false));
        assert_eq!(same.rows, vec![[Some(1), Some(1)], [None, Some(2)]]);
        let conflict = Review::build(b"changed".to_vec(), &text, entry.base).unwrap();
        assert_eq!(conflict.changed, Some(true));
        let old: Entry =
            serde_json::from_str(r#"{"id":12,"path":null,"remote":["demo","/a.js"],"untitled":1}"#)
                .unwrap();
        assert_eq!(
            Review::build(data.to_vec(), &text, old.base)
                .unwrap()
                .changed,
            None
        );
    }

    #[test]
    #[ignore]
    fn ui_drafts_compare_offline_copy_and_undo_after_restart() {
        let root = sandbox("draft_restore");
        let file = root.join("changed.php");
        std::fs::write(&file, b"base").unwrap();
        let mut local = Document::open(100, &file).unwrap();
        local.set_text("mine");
        let mut remote = Document::open_remote(101, "test", "/style.css", b"old".to_vec()).unwrap();
        remote.set_text("new");
        let dir = crate::text::recover::dir().unwrap();
        Recovery::default()
            .snapshot(&dir, &[local, remote])
            .unwrap();
        std::fs::write(&file, b"theirs").unwrap();
        let mut h = app();
        assert!(dock::has(&h.state().dock, Pane::Drafts));
        h.get_by_label("Несохранённые изменения");
        let n = h.state().docs.len();
        let id = h.state().drafts.items[0].id;
        assert!(
            h.state()
                .drafts
                .needs_save_as(h.state().docs.iter().find(|d| d.id == id).unwrap())
        );
        assert!(!dir.join("100.txt").exists());
        assert_eq!(pending(&dir).len(), 2);
        assert!(
            h.state()
                .docs
                .iter()
                .any(|d| d.is_remote() && d.dirty() && d.server_hash.is_none())
        );
        h.state_mut().draft_task(Task::Check(0));
        for _ in 0..50 {
            h.step();
            if h.state().drafts.items[0].pending.is_none() {
                break;
            }
        }
        let review = h.state().drafts.items[0].review.as_ref().unwrap();
        assert_eq!(review.changed, Some(true));
        assert_eq!(review.source.to_string(), "theirs");
        h.get_by_label("Открыть обе версии").click();
        h.run_steps(4);
        assert!(dock::has(&h.state().dock, Pane::DraftSource(id)));
        h.state_mut().draft_task(Task::Show(Pane::DraftSource(id)));
        h.run_steps(2);
        h.get_by_label("Только чтение");
        let ctx = h.state().ctx.clone();
        h.state_mut().run(Action::Save, &ctx);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs");
        h.state_mut().draft_task(Task::Undo);
        assert!(!dock::has(&h.state().dock, Pane::DraftSource(id)));
        h.state_mut().draft_task(Task::Check(1));
        h.run_steps(3);
        h.get_by_label("Нет связи");
        h.get_by_label("Открыть локальную копию").click();
        h.run_steps(3);
        assert_eq!(h.state().docs.len(), n + 1);
        let copy = h.state().docs.last().unwrap();
        assert!(copy.dirty() && copy.is_new() && copy.server_hash.is_none());
        assert_eq!(copy.text(), "new");
        h.state_mut().draft_task(Task::Undo);
        assert_eq!(h.state().docs.len(), n);
        h.state_mut().draft_task(Task::Copy(None));
        assert_eq!(h.state().docs.len(), n + 2);
        h.state_mut().docs.last_mut().unwrap().set_text("edited");
        h.state_mut().draft_task(Task::Undo);
        assert_eq!(h.state().docs.len(), n + 1);
        assert_eq!(h.state().docs.last().unwrap().text(), "edited");
        assert_eq!(std::fs::read_to_string(file).unwrap(), "theirs");
    }

    #[test]
    #[ignore]
    fn ui_drafts_fit_narrow_and_wide_panels() {
        for (width, dark) in [(248., true), (980., false), (980., true), (248., false)] {
            let pal = crate::theme::palette(dark, 0, &Default::default());
            let mut drafts = Drafts::default();
            let doc = Document::from_text("draft");
            drafts.add(
                &doc,
                Entry {
                    id: 1,
                    path: None,
                    remote: Some((
                        "example.org".into(),
                        format!("/{}.css", "длинное".repeat(50)),
                    )),
                    untitled: 0,
                    name: None,
                    base: Some(0),
                },
                Path::new(""),
                false,
            );
            drafts.items[0].title = "long_name".repeat(45);
            let mut h = Harness::builder()
                .with_size(egui::vec2(width, 334.))
                .build_ui_state(
                    move |ui, panel: &mut Drafts| {
                        let right = ui.max_rect().right();
                        panel.ui(ui, &pal, &[], &[], &mut Vec::new());
                        assert!(
                            ui.min_rect().right() <= right + 1.,
                            "{width} {:?} vs {right}",
                            ui.min_rect()
                        );
                    },
                    drafts,
                );
            h.run_steps(3);
            h.state_mut().selected = Some(0);
            h.state_mut().items[0].error = Some(tr!("Нет связи").into());
            h.run_steps(3);
            h.state_mut().items[0].review =
                Some(Review::build(b"source".to_vec(), &doc.rope, Some(0)).unwrap());
            h.run_steps(3);
            h.state_mut().result = Some(Outcome {
                title: tr!("Открыта локальная копия"),
                tabs: vec![(Pane::Doc(1), "a".repeat(400))],
                copies: vec![],
                source: None,
                previous: None,
            });
            h.run_steps(3);
        }
    }
}
