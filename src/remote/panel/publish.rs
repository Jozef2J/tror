pub(crate) mod changes;
use super::{
    snapshot::{Connection, Endpoint, digest, safe_path},
    *,
};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver};
const MAX: usize = 4 * 1024 * 1024;
const TOTAL: usize = 24 * 1024 * 1024;
type Result<T> = std::result::Result<T, String>;
#[derive(Default)]
pub(crate) struct Publish {
    task: Option<Receiver<Result<Plan>>>,
    plan: Option<Plan>,
    message: String,
}
#[derive(Clone, Copy, PartialEq, Default)]
enum Step {
    #[default]
    Choose,
    Review,
    Done,
    History,
    Select,
    Undo,
    Restored,
}
struct Plan {
    source: Option<Endpoint>,
    target: Endpoint,
    title: String,
    id: String,
    items: Vec<Item>,
    step: Step,
    preview: Option<(usize, Comparison)>,
    history: History,
}
#[derive(Default)]
struct Item {
    state: State,
    source: String,
    path: String,
    old: Option<Vec<u8>>,
    new: Vec<u8>,
    selected: bool,
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Ready,
    Changed,
    Missing,
    Unreadable,
    Damaged,
    Reverted,
    Unverified,
    Skipped,
    Restored,
    Deleted,
}
#[derive(Default)]
struct History {
    rows: Vec<Summary>,
    damaged: usize,
    record: Option<Record>,
    restored: HashSet<String>,
}
struct Summary {
    id: String,
    label: String,
    count: usize,
}
#[derive(Serialize, Deserialize, PartialEq, Clone)]
struct Record {
    id: String,
    destination: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    rollback_of: Option<String>,
    entries: Vec<Saved>,
}
#[derive(Serialize, Deserialize, PartialEq, Clone)]
struct Saved {
    path: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    old: Option<String>,
    new: String,
    attempted: bool,
    #[serde(default)]
    verified: Option<bool>,
    #[serde(default)]
    skipped: bool,
}
fn timestamp(id: &str) -> Option<String> {
    if id.len() != 23 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let date = chrono::NaiveDateTime::parse_from_str(id, "%Y%m%d%H%M%S%9f").ok()?;
    Some(
        date.and_utc()
            .with_timezone(&chrono::Local)
            .format("%d.%m.%Y %H:%M:%S")
            .to_string(),
    )
}
fn short_id(id: &str) -> String {
    format!("#{}", id.get(8..18).unwrap_or(id))
}
fn lock(dir: &Path) -> Result<std::fs::File> {
    let path = dir.join("journal.lock");
    if path.is_symlink() || (path.exists() && !path.is_file()) {
        return Err(invalid());
    }
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(io)?;
    lock.try_lock()
        .map_err(|_| tr!("Журнал занят. Повторите попытку.").to_owned())?;
    Ok(lock)
}

fn mismatch(path: &str) -> String {
    tf!(
        "Файл изменился. Операция остановлена. {path}",
        "File changed. Operation stopped. {path}"
    )
}
fn invalid() -> String {
    tr!("Не удалось проверить путь или резервную копию.").into()
}
fn io(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn store(target: &Endpoint) -> Result<PathBuf> {
    let root = remote::backups_dir().ok_or_else(invalid)?.join("deploy");
    let dir = root.join(target.identity());
    remote::backup_directory(&root, &dir, true)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(io)?;
    }
    Ok(dir)
}
fn save(path: &Path, data: &[u8]) -> Result<()> {
    if path.is_symlink() {
        return Err(invalid());
    }
    crate::text::document::write_safely(path, data).map_err(io)
}
fn load(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let m = path.symlink_metadata().map_err(io)?;
    if !m.is_file() || m.len() > limit as u64 {
        return Err(invalid());
    }
    std::fs::read(path).map_err(io)
}
impl Saved {
    fn from_item(i: &Item) -> Self {
        Self {
            path: i.path.clone(),
            old: i.old.as_deref().map(digest),
            new: digest(&i.new),
            attempted: false,
            verified: Some(false),
            skipped: false,
        }
    }
}
impl Record {
    fn commit(&self, dir: &Path) -> Result<()> {
        let bytes = serde_json::to_vec(self).map_err(io)?;
        if bytes.len() > 512 * 1024 {
            return Err(invalid());
        }
        save(&dir.join(format!("{}.json", self.id)), &bytes)
    }
    fn mark(&mut self, n: usize, verified: bool, dir: &Path) -> Result<()> {
        let entry = self.entries.get_mut(n).ok_or_else(invalid)?;
        entry.attempted = true;
        entry.verified = Some(verified);
        self.commit(dir)
    }
    fn read(path: &Path, target: &str) -> Result<Self> {
        let r: Self = serde_json::from_slice(&load(path, 512 * 1024)?).map_err(io)?;
        let mut names = HashSet::new();
        let hash = |s: &String| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        if r.destination != target
            || timestamp(&r.id).is_none()
            || (path.file_stem().and_then(|s| s.to_str()) != Some("latest")
                && path.file_stem().and_then(|s| s.to_str()) != Some(&r.id))
            || r.rollback_of
                .as_ref()
                .is_some_and(|id| timestamp(id).is_none() || id == &r.id)
            || r.entries.is_empty()
            || r.entries.len() > 64
            || r.title.len() > 8192
            || r.entries.iter().any(|e| {
                !safe_path(&e.path)
                    || !names.insert(e.path.to_lowercase())
                    || !hash(&e.new)
                    || e.old.as_ref().is_some_and(|h| !hash(h))
                    || (e.skipped && (r.rollback_of.is_none() || e.attempted))
                    || (e.verified == Some(true) && !e.attempted)
            })
        {
            return Err(invalid());
        }
        Ok(r)
    }
    fn prepare(plan: &Plan, dir: &Path) -> Result<Self> {
        let id = chrono::Utc::now().format("%Y%m%d%H%M%S%9f").to_string();
        if dir.join(format!("{id}.json")).try_exists().map_err(io)? || plan.title.len() > 8192 {
            return Err(invalid());
        }
        let mut entries = Vec::new();
        let undo = plan.step == Step::Undo;
        if undo {
            let history = History::read(dir, &plan.target, Some(&plan.id))?;
            let original = history.record.as_ref().ok_or_else(invalid)?;
            if history.record != plan.history.record
                || original.rollback_of.is_some()
                || plan.items.len() != original.entries.len()
            {
                return Err(invalid());
            }
            for (i, (item, e)) in plan.items.iter().zip(&original.entries).enumerate() {
                if item.selected
                    && (item.state != State::Ready
                        || !e.attempted
                        || e.verified == Some(false)
                        || history.restored.contains(&e.path)
                        || item.path != e.path
                        || digest(&item.new) != e.new
                        || e.backup(dir, &plan.id, i)? != item.old)
                {
                    return Err(invalid());
                }
                entries.push(Saved {
                    attempted: false,
                    verified: Some(false),
                    skipped: !item.selected,
                    ..e.clone()
                });
            }
        } else {
            for (i, item) in plan.items.iter().enumerate() {
                if let Some(data) = &item.old {
                    let path = dir.join(format!("{id}-{i}.bak"));
                    if path.try_exists().map_err(io)? {
                        return Err(invalid());
                    }
                    save(&path, data)?;
                    if load(&path, MAX)? != *data {
                        return Err(invalid());
                    }
                }
                entries.push(Saved::from_item(item))
            }
        }
        let record = Self {
            id,
            destination: plan.target.identity(),
            entries,
            title: plan.title.clone(),
            rollback_of: undo.then(|| plan.id.clone()),
        };
        record.commit(dir)?;
        Ok(record)
    }
}
impl Saved {
    fn backup(&self, dir: &Path, id: &str, i: usize) -> Result<Option<Vec<u8>>> {
        let Some(expected) = &self.old else {
            return Ok(None);
        };
        let bytes = load(&dir.join(format!("{id}-{i}.bak")), MAX)?;
        if digest(&bytes) != *expected {
            return Err(invalid());
        }
        Ok(Some(bytes))
    }
    fn result(&self) -> State {
        if self.skipped {
            State::Skipped
        } else if self.verified != Some(true) {
            State::Unverified
        } else if self.old.is_some() {
            State::Restored
        } else {
            State::Deleted
        }
    }
    fn inspect(
        &self,
        conn: &mut Connection,
        backup: Result<Option<Vec<u8>>>,
        restored: bool,
        budget: &mut usize,
    ) -> Item {
        let mut item = Item {
            path: self.path.clone(),
            ..Default::default()
        };
        let state = if !self.attempted || self.verified == Some(false) {
            State::Unverified
        } else if restored {
            State::Reverted
        } else if let Ok(old) = backup {
            let current = conn.file(&self.path, MAX);
            match current {
                Ok(data) => {
                    let bytes =
                        old.as_ref().map_or(0, Vec::len) + data.as_ref().map_or(0, Vec::len);
                    if let Some(left) = budget.checked_sub(bytes) {
                        *budget = left;
                        let hash = data.as_deref().map(digest);
                        item.old = old;
                        item.new = data.unwrap_or_default();
                        if hash == self.old {
                            State::Reverted
                        } else if hash.is_none() {
                            State::Missing
                        } else if hash.as_ref() == Some(&self.new) {
                            State::Ready
                        } else {
                            State::Changed
                        }
                    } else {
                        State::Unreadable
                    }
                }
                Err(_) => State::Unreadable,
            }
        } else {
            State::Damaged
        };
        Item {
            state,
            selected: state == State::Ready,
            ..item
        }
    }
}
impl History {
    fn read(dir: &Path, target: &Endpoint, id: Option<&str>) -> Result<Self> {
        let identity = target.identity();
        let mut history = Self::default();
        let mut rollbacks = Vec::new();
        let mut seen = HashSet::new();
        for entry in std::fs::read_dir(dir).map_err(io)? {
            let path = entry.map_err(io)?.path();
            if path.extension().is_none_or(|s| s != "json") {
                continue;
            }
            let Ok(record) = Record::read(&path, &identity) else {
                history.damaged += 1;
                continue;
            };
            if !seen.insert(record.id.clone()) {
                return Err(invalid());
            }
            let label = if let Some(source) = &record.rollback_of {
                let key = short_id(source);
                rollbacks.push((source.clone(), path));
                tf!("Откат {key}", "Rollback {key}")
            } else {
                record.entries[0]
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            };
            history.rows.push(Summary {
                id: record.id.clone(),
                label,
                count: record.entries.len(),
            });
            if id.map_or_else(
                || history.record.as_ref().is_none_or(|r| record.id > r.id),
                |v| v == record.id,
            ) {
                history.record = Some(record)
            }
        }
        history.rows.sort_unstable_by(|a, b| b.id.cmp(&a.id));
        if id.is_some() && history.record.is_none() {
            return Err(invalid());
        }
        if let Some(selected) = &history.record {
            for (source, path) in rollbacks {
                if source == selected.id {
                    for e in Record::read(&path, &identity)?.entries {
                        if e.verified == Some(true) {
                            history.restored.insert(e.path);
                        }
                    }
                }
            }
        }
        Ok(history)
    }
    fn open(target: Endpoint, id: Option<&str>) -> Result<Plan> {
        let dir = store(&target)?;
        let history = Self::read(&dir, &target, id)?;
        let mut items = Vec::new();
        let mut step = Step::History;
        let mut title = target.description();
        let mut key = String::new();
        if let Some(r) = &history.record {
            key = r.id.clone();
            if !r.title.is_empty() {
                title = r.title.clone()
            }
            if r.rollback_of.is_some() {
                step = Step::Restored;
                items = r
                    .entries
                    .iter()
                    .map(|e| Item {
                        path: e.path.clone(),
                        state: e.result(),
                        ..Default::default()
                    })
                    .collect();
            } else {
                let mut conn = target.open()?;
                let mut budget = TOTAL;
                for (i, e) in r.entries.iter().enumerate() {
                    items.push(e.inspect(
                        &mut conn,
                        e.backup(&dir, &r.id, i),
                        history.restored.contains(&e.path),
                        &mut budget,
                    ))
                }
            }
        }
        Ok(Plan {
            title,
            target,
            source: None,
            id: key,
            items,
            step,
            preview: None,
            history,
        })
    }
}

impl Plan {
    fn scan(
        source: Endpoint,
        target: Endpoint,
        base: String,
        to: String,
        paths: Vec<String>,
    ) -> Result<Self> {
        if paths.is_empty() || paths.len() > 64 || target.identity() == source.identity() {
            return Err(tr!("Выберите от 1 до 64 файлов и два разных подключения.").into());
        }
        let mut from = source.open()?;
        let mut dest = target.open()?;
        let mut budget = TOTAL;
        let mut items = Vec::new();
        let mut names = HashSet::new();
        for path in paths {
            let relative = path
                .strip_prefix(&remote::join(&base, ""))
                .ok_or_else(invalid)?;
            let out = remote::join(&to, relative);
            if !safe_path(&out) || !names.insert(out.to_lowercase()) {
                return Err(invalid());
            }
            let data = from.file(&path, MAX)?.ok_or_else(invalid)?;
            let old = dest.file(&out, MAX)?;
            budget = budget
                .checked_sub(data.len() + old.as_ref().map_or(0, Vec::len))
                .ok_or_else(|| tr!("Суммарный размер выше 24 МиБ.").to_owned())?;
            if old.as_ref() == Some(&data) {
                continue;
            }
            items.push(Item {
                source: path,
                state: State::Ready,
                path: out,
                selected: old.is_none(),
                old,
                new: data,
            });
        }
        if items.is_empty() {
            return Err(tr!("Всё уже совпадает").into());
        }
        Ok(Self {
            title: format!(
                "{}  {base}  →  {}  {to}",
                source.description(),
                target.description()
            ),
            source: Some(source),
            target,
            items,
            id: String::new(),
            history: History::default(),
            step: Step::Choose,
            preview: None,
        })
    }
    fn apply(self) -> Result<Self> {
        self.apply_checked(false)
    }
    fn apply_checked(mut self, replacement: bool) -> Result<Self> {
        let undo = self.step == Step::Undo;
        if (!undo && self.step != Step::Review) || !self.items.iter().any(|i| i.selected) {
            return Err(invalid());
        }
        let dir = store(&self.target)?;
        let _lock = lock(&dir)?;
        let mut to = self.target.open()?;
        let mut from = if undo {
            None
        } else {
            self.items.retain(|i| i.selected);
            if replacement {
                if self.source.is_some() || self.items.iter().any(|i| i.old.is_none() || !i.source.is_empty()) {
                    return Err(invalid());
                }
                None
            } else {
                Some(self.source.as_ref().ok_or_else(invalid)?.open()?)
            }
        };
        for item in self.items.iter().filter(|i| i.selected) {
            if let Some(conn) = &mut from
                && conn.file(&item.source, MAX)?.as_ref() != Some(&item.new)
            {
                return Err(mismatch(&item.source));
            }
            item.verify(&mut to, undo)?;
        }
        let mut record = Record::prepare(&self, &dir)?;
        for (n, item) in self.items.iter().enumerate().filter(|(_, i)| i.selected) {
            record.mark(n, false, &dir)?;
            item.verify(&mut to, undo)?;
            to.replace(
                &item.path,
                if undo {
                    item.old.as_deref()
                } else {
                    Some(&item.new)
                },
            )?;
            item.verify(&mut to, !undo)?;
            record.mark(n, true, &dir)?;
        }
        if undo {
            return History::open(self.target, Some(&record.id));
        }
        self.step = Step::Done;
        self.id = record.id;
        self.preview = None;
        Ok(self)
    }
    fn select(&mut self, step: Step) {
        self.preview = None;
        self.step = step;
        if step == Step::Select {
            for i in &mut self.items {
                i.selected = i.state == State::Ready
            }
        }
    }
    fn rows(&self, ui: &mut Ui) -> Option<String> {
        let mut open = None;
        ui.strong(tr!("Выкладки и откаты"));
        for row in &self.history.rows {
            let time = timestamp(&row.id).unwrap_or_default();
            let label = if row.label.chars().count() > 20 {
                format!("{}…", row.label.chars().take(19).collect::<String>())
            } else {
                row.label.clone()
            };
            let text = format!("{label} · {}\n{time}", row.count);
            if ui
                .push_id(&row.id, |ui| {
                    ui.add_sized(
                        [ui.available_width(), 42.],
                        Button::new(text).selected(row.id == self.id).wrap(),
                    )
                    .on_hover_text(format!("{}\n{time}\n#{}", row.label, row.id))
                })
                .inner
                .clicked()
            {
                open = Some(row.id.clone())
            }
        }
        open
    }
    fn ui(&mut self, ui: &mut Ui, pal: &Palette) -> Option<Request> {
        let mut req = None;
        let history = !self.history.rows.is_empty();
        let wide = history && ui.available_width() >= 680.;
        if wide {
            let h = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(210., h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt("records")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if let Some(id) = self.rows(ui) {
                                    req = Some(Request::Open(id))
                                }
                            });
                    },
                );
                ui.separator();
                ui.vertical(|ui| {
                    ScrollArea::vertical()
                        .id_salt(("detail", &self.id))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if let Some(action) = self.detail(ui, pal) {
                                req = Some(action)
                            }
                        });
                });
            });
        } else {
            ScrollArea::vertical()
                .id_salt(("single", &self.id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if history {
                        egui::ComboBox::from_id_salt("operations")
                            .width(ui.available_width())
                            .selected_text(tr!("Выкладки и откаты"))
                            .show_ui(ui, |ui| {
                                if let Some(id) = self.rows(ui) {
                                    req = Some(Request::Open(id));
                                    ui.close()
                                }
                            })
                            .response
                            .accessible_name(tr!("Выкладки и откаты"));
                    }
                    if let Some(action) = self.detail(ui, pal) {
                        req = Some(action)
                    }
                });
        }
        req
    }
    fn detail(&mut self, ui: &mut Ui, pal: &Palette) -> Option<Request> {
        let step = self.step;
        let select = step == Step::Select;
        let undo = step == Step::Undo;
        let mut req = None;
        if self.history.damaged > 0 {
            let count = self.history.damaged;
            ui.colored_label(
                pal.warn,
                tf!(
                    "Повреждённых записей пропущено · {count}",
                    "Skipped damaged records · {count}"
                ),
            );
        }
        ui.strong(&self.title);
        if self.items.is_empty() {
            ui.weak(tr!("История выкладок пуста."));
            return None;
        }
        if let Some(date) = timestamp(&self.id) {
            ui.weak(format!("{date} · {}", short_id(&self.id)))
                .on_hover_text(&self.id);
        }
        let n = self.items.iter().filter(|i| i.selected).count();
        let total = self.items.len();
        match step {
            Step::Choose => {
                ui.label(tr!(
                    "Отличающиеся версии пропущены. Сравните их и отметьте файлы для замены."
                ));
            }
            Step::Done => {
                ui.colored_label(
                    widgets::ok_color(ui),
                    tr!("Выкладка завершена. SHA-256 проверен."),
                );
            }
            Step::Review => {
                ui.label(tr!(
                    "Перед записью проверим версии и сохраним резервные копии на компьютере."
                ));
            }
            Step::Restored => {
                let verified = self
                    .items
                    .iter()
                    .filter(|i| matches!(i.state, State::Restored | State::Deleted))
                    .count();
                let skipped = self
                    .items
                    .iter()
                    .filter(|i| i.state == State::Skipped)
                    .count();
                if verified + skipped == total {
                    ui.colored_label(
                        widgets::ok_color(ui),
                        tr!("Откат завершён. SHA-256 проверен."),
                    );
                } else {
                    ui.colored_label(
                        pal.warn,
                        tr!("Откат не завершён. Проверьте файлы на сервере."),
                    );
                }
                ui.label(tf!(
                    "Проверено · {verified}  Пропущено · {skipped}",
                    "Verified · {verified}  Skipped · {skipped}"
                ));
            }
            Step::History | Step::Select => {
                ui.weak(tr!("До выкладки · локальная копия"));
                if self.items.iter().any(|i| i.state == State::Changed) {
                    ui.colored_label(
                        pal.warn,
                        tr!("Файлы с более поздними правками исключены из отката."),
                    );
                }
                if select {
                    ui.label(tf!("Выбрано {n} из {total}", "Selected {n} of {total}"));
                }
            }
            Step::Undo => {
                ui.colored_label(
                    pal.warn,
                    tr!("Новые файлы будут удалены, заменённые восстановлены. Проверьте список."),
                );
                ui.strong(self.target.description());
            }
        }
        if let Some((index, diff)) = &self.preview
            && let Some(item) = self.items.get(*index)
        {
            ui.separator();
            ui.strong(&item.path);
            if item.state == State::Changed {
                ui.colored_label(pal.warn, tr!("Изменён позже"));
            }
            diff.ui(ui, step);
            if ui.add(widgets::secondary(tr!("К списку"), pal)).clicked() {
                self.preview = None
            }
        } else {
            for (index, item) in self.items.iter_mut().enumerate() {
                if (undo || step == Step::Review) && !item.selected {
                    continue;
                }
                ui.separator();
                if ui.push_id(index, |ui| item.row(ui, pal, step)).inner {
                    self.preview = Some((index, Comparison::new(item, undo || select)))
                }
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| match step {
            Step::Choose => {
                if ui
                    .add_enabled(
                        n > 0,
                        widgets::primary(tf!("Проверить ({n})", "Review ({n})"), pal),
                    )
                    .clicked()
                {
                    self.select(Step::Review)
                }
            }
            Step::Review | Step::Undo => {
                if ui
                    .add(widgets::secondary(tr!("Изменить состав"), pal))
                    .clicked()
                {
                    self.step = if undo { Step::Select } else { Step::Choose };
                    self.preview = None;
                }
                if self.preview.is_none()
                    && ui
                        .add_enabled(
                            n > 0,
                            widgets::danger(
                                if undo {
                                    tr!("Подтвердить откат")
                                } else {
                                    tr!("Подтвердить выкладку")
                                },
                                pal,
                            ),
                        )
                        .clicked()
                {
                    req = Some(Request::Apply)
                }
            }
            Step::Done => {
                if ui
                    .add(widgets::secondary(tr!("Открыть в журнале"), pal))
                    .clicked()
                {
                    req = Some(Request::Open(self.id.clone()))
                }
            }
            Step::History => {
                let available = self.items.iter().any(|i| i.state == State::Ready);
                if ui
                    .add_enabled(available, widgets::primary(tr!("Подготовить откат"), pal))
                    .clicked()
                {
                    self.select(Step::Select)
                }
                if ui.add(widgets::secondary(tr!("Обновить"), pal)).clicked() {
                    req = Some(Request::Open(self.id.clone()))
                }
            }
            Step::Select => {
                if ui.add(widgets::secondary(tr!("Отмена"), pal)).clicked() {
                    self.select(Step::History)
                }
                if ui
                    .add_enabled(n > 0, widgets::primary(tr!("Проверить и откатить"), pal))
                    .clicked()
                {
                    self.select(Step::Undo)
                }
            }
            Step::Restored => {
                if let Some(id) = self
                    .history
                    .record
                    .as_ref()
                    .and_then(|r| r.rollback_of.as_ref())
                {
                    let key = short_id(id);
                    if ui
                        .add(
                            widgets::secondary(
                                tf!("Исходная выкладка {key}", "Original deployment {key}"),
                                pal,
                            )
                            .wrap(),
                        )
                        .clicked()
                    {
                        req = Some(Request::Open(id.to_string()))
                    }
                }
            }
        });
        req
    }
}
enum Request {
    Apply,
    Open(String),
}
impl Item {
    fn row(&mut self, ui: &mut Ui, pal: &Palette, step: Step) -> bool {
        let mut clicked = false;
        let label = match self.state {
            State::Changed => tr!("Изменён позже"),
            State::Reverted => tr!("Уже восстановлен"),
            State::Missing => tr!("Нет на сервере"),
            State::Damaged => tr!("Копия повреждена"),
            State::Unreadable => tr!("Не удалось прочитать"),
            State::Unverified => tr!("Не подтверждено"),
            State::Skipped => tr!("Пропущен"),
            State::Restored => tr!("Восстановлен"),
            State::Deleted => tr!("Удалён"),
            State::Ready => match (step, self.old.is_some()) {
                (Step::Undo | Step::Select, true) => tr!("Восстановить"),
                (Step::Undo | Step::Select, false) => tr!("Удалить"),
                (Step::History | Step::Done, true) => tr!("Заменён"),
                (Step::History | Step::Done, false) => tr!("Создан"),
                (_, true) => tr!("Заменить"),
                (_, false) => tr!("Создать"),
            },
        };
        let compare = matches!(self.state, State::Ready | State::Changed | State::Missing);
        let width = ui.available_width();
        let narrow = width < 465.;
        let mut path = |ui: &mut Ui| {
            if matches!(step, Step::Select | Step::Choose) {
                ui.add_enabled(
                    self.state == State::Ready,
                    egui::Checkbox::without_text(&mut self.selected),
                )
                .accessible_name(&self.path)
                .on_hover_text(&self.path);
            }

            let text = RichText::new(&self.path).strong();
            ui.add(egui::Label::new(text).truncate())
                .on_hover_text(&self.path);
        };
        let mut status = |ui: &mut Ui| {
            if compare && self.state != State::Missing {
                ui.weak(size_label(self.new.len()));
            }
            let color = match self.state {
                State::Restored | State::Deleted => widgets::ok_color(ui),
                State::Ready => pal.accent,
                State::Skipped | State::Reverted => ui.visuals().weak_text_color(),
                _ => pal.warn,
            };
            ui.colored_label(color, label);
            if compare && ui.add(widgets::secondary(tr!("Сравнить"), pal)).clicked() {
                clicked = true
            }
        };
        if narrow {
            ui.horizontal(path);
            ui.horizontal_wrapped(status);
        } else {
            ui.horizontal(|ui| {
                let w = width - 315.;
                ui.allocate_ui_with_layout(
                    egui::vec2(w, 25.),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(w);
                        path(ui)
                    },
                );
                status(ui)
            });
        }
        clicked
    }

    fn verify(&self, c: &mut Connection, new: bool) -> Result<()> {
        let actual = c.file(&self.path, MAX)?;
        let expected = if new {
            Some(&self.new)
        } else {
            self.old.as_ref()
        };
        if actual.as_deref().map(digest) != expected.map(|v| digest(v)) {
            return Err(mismatch(&self.path));
        }
        Ok(())
    }
}

struct Comparison {
    sides: [String; 2],
}
impl Comparison {
    fn new(item: &Item, reverse: bool) -> Self {
        let old = item.old.as_deref();
        let now = (item.state != State::Missing).then_some(item.new.as_slice());
        let [a, b] = if reverse { [now, old] } else { [old, now] };
        let mut sides = [a, b].map(|s| {
            s.map_or_else(
                || tr!("Файл отсутствует").to_owned(),
                |v| size_label(v.len()),
            )
        });
        let x = a.unwrap_or_default();
        let y = b.unwrap_or_default();
        if x.len() + y.len() <= 65536
            && !x.contains(&0)
            && !y.contains(&0)
            && let (Ok(x), Ok(y)) = (std::str::from_utf8(x), std::str::from_utf8(y))
        {
            let diff = similar::TextDiff::configure()
                .timeout(std::time::Duration::from_millis(12))
                .diff_lines(x, y);
            for (index, tag) in [similar::ChangeTag::Delete, similar::ChangeTag::Insert]
                .into_iter()
                .enumerate()
            {
                for change in diff.iter_all_changes().filter(|l| l.tag() == tag).take(60) {
                    sides[index].push('\n');
                    sides[index].extend(
                        change
                            .to_string()
                            .trim_end_matches(['\r', '\n'])
                            .chars()
                            .take(240),
                    )
                }
            }
        } else {
            for (side, data) in sides.iter_mut().zip([a, b]) {
                if let Some(bytes) = data {
                    side.push_str(&format!("\nSHA-256\n{}", digest(bytes)))
                }
            }
        }
        Self { sides }
    }
    fn ui(&self, ui: &mut Ui, step: Step) {
        let labels = match step {
            Step::History => [tr!("До выкладки"), tr!("Сейчас на сервере")],
            Step::Select | Step::Undo => [tr!("Сейчас на сервере"), tr!("После отката")],
            _ => [tr!("До выкладки"), tr!("После выкладки")],
        };
        let draw = |ui: &mut Ui, n: usize| {
            ui.strong(labels[n]);
            let color = if n == 0 {
                widgets::DANGER
            } else {
                widgets::ok_color(ui)
            };
            ui.add(egui::Label::new(RichText::new(&self.sides[n]).monospace().color(color)).wrap());
        };
        if ui.available_width() >= 440. {
            ui.columns(2, |cols| {
                draw(&mut cols[0], 0);
                draw(&mut cols[1], 1)
            });
        } else {
            draw(ui, 0);
            draw(ui, 1)
        }
        ui.weak(tr!("Фрагмент сравнения. Выбирается весь файл."));
    }
}
impl Publish {
    pub(crate) fn busy(&self) -> bool {
        self.task.is_some()
    }
    fn start(&mut self, ctx: &egui::Context, f: impl FnOnce() -> Result<Plan> + Send + 'static) {
        if self.task.is_some() {
            return;
        }
        self.plan = None;
        self.message.clear();
        let (tx, rx) = mpsc::channel();
        self.task = Some(rx);
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            wake.request_repaint();
        });
    }
    pub(crate) fn scan(
        &mut self,
        ctx: &egui::Context,
        panels: &[RemotePanel],
        from: usize,
        to: usize,
        paths: Vec<String>,
    ) {
        let route = panels.get(from).zip(panels.get(to)).and_then(|(a, b)| {
            Some((
                a.endpoint()?,
                b.endpoint()?,
                a.cwd().to_owned(),
                b.cwd().to_owned(),
            ))
        });
        self.start(ctx, move || {
            let (a, b, base, dir) = route.ok_or_else(invalid)?;
            Plan::scan(a, b, base, dir, paths)
        });
    }
    pub(crate) fn poll(&mut self) {
        let Some(rx) = &self.task else { return };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(Ok(p)) => self.plan = Some(p),
            Ok(Err(e)) => self.message = e,
            Err(_) => self.message = tr!("Операция прервана.").into(),
        }
        self.task = None;
    }
    pub(crate) fn history_buttons(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        panels: &[RemotePanel],
    ) -> bool {
        for panel in panels {
            if let Some(name) = panel.connected_profile()
                && ui
                    .add_enabled(
                        !self.busy(),
                        widgets::secondary(
                            tf!("История выкладок · {name}", "Deployment history · {name}"),
                            pal,
                        )
                        .truncate(),
                    )
                    .on_hover_text(name)
                    .clicked()
                && let Some(dst) = panel.endpoint()
            {
                self.start(ui.ctx(), move || History::open(dst, None));
                return true;
            }
        }
        false
    }
    pub(crate) fn ui(&mut self, ui: &mut Ui, pal: &Palette, panels: &[RemotePanel]) {
        if self.busy() {
            ui.spinner();
            ui.label(tr!("Проверяем файлы на сервере…"));
            return;
        }
        if let Some(plan) = &mut self.plan {
            match plan.ui(ui, pal) {
                Some(Request::Apply) => {
                    if let Some(p) = self.plan.take() {
                        self.start(ui.ctx(), move || p.apply())
                    }
                }
                Some(Request::Open(id)) => {
                    let target = plan.target.clone();
                    self.start(ui.ctx(), move || History::open(target, Some(&id)))
                }
                None => {}
            }
        } else {
            ScrollArea::vertical().auto_shrink([false,false]).show(ui,|ui|{
                if !self.message.is_empty(){
                    ui.colored_label(pal.warn,&self.message);
                    ui.label(tr!("После частичной записи проверьте последнюю копию в журнале работ."));
                }
                ui.label(tr!("Подключите два хоста. Выберите файлы на исходном хосте и нажмите правой кнопкой → Выкладка. На втором хосте откройте нужную папку."));
                ui.separator();
                ui.strong(tr!("Журнал работ"));
                self.history_buttons(ui,pal,panels);
            });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore]
    fn live_deploy_ftp_conflict_and_undo() {
        let guard = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let a = Endpoint::fixture(2121, &guard);
        let b = Endpoint::fixture(2122, &guard);
        let mut src = a.open().unwrap();
        let mut dst = b.open().unwrap();
        let key = format!("/test-{}", std::process::id());
        let added = format!("{key}-new");
        src.replace(&key, Some(b"src")).unwrap();
        src.replace(&added, Some(b"add")).unwrap();
        dst.replace(&key, Some(b"old")).unwrap();
        let preview = || {
            let mut plan = Plan::scan(
                a.clone(),
                b.clone(),
                "/".into(),
                "/".into(),
                vec![key.clone(), added.clone()],
            )
            .unwrap();
            assert!(!plan.items[0].selected);
            plan.items[0].selected = true;
            plan.step = Step::Review;
            plan
        };
        let first = preview();
        dst.replace(&key, Some(b"other")).unwrap();
        assert!(first.apply().is_err());
        assert_eq!(dst.file(&key, MAX).unwrap().unwrap(), b"other");
        preview().apply().unwrap();
        assert_eq!(dst.file(&key, MAX).unwrap().unwrap(), b"src");
        let mut undo = History::open(b.clone(), None).unwrap();
        undo.select(Step::Undo);
        dst.replace(&key, Some(b"late")).unwrap();
        assert!(undo.apply().is_err());
        dst.replace(&key, Some(b"src")).unwrap();
        let mut undo = History::open(b, None).unwrap();
        undo.select(Step::Undo);
        undo.apply().unwrap();
        assert_eq!(dst.file(&key, MAX).unwrap().unwrap(), b"other");
        assert!(dst.file(&added, MAX).unwrap().is_none());
        for path in [&key, &added] {
            src.replace(path, None).unwrap()
        }
        dst.replace(&key, None).unwrap();
    }
    #[test]
    fn legacy_snapshot_requires_matching_destination_names_and_hashes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latest.json");
        let id = "20261028231809123456789";
        let e = serde_json::json!({"path":"/www/main.js","old":digest(b"before"),"new":digest(b"now"),"attempted":true});
        let metadata = serde_json::json!({"id":id,"destination":"host","entries":[e.clone()]});
        save(&path, &serde_json::to_vec(&metadata).unwrap()).unwrap();
        assert!(Record::read(&path, "other").is_err());
        let r = Record::read(&path, "host").unwrap();
        assert!(r.rollback_of.is_none());
        let bak = dir.path().join(format!("{id}-0.bak"));
        assert!(r.entries[0].backup(dir.path(), id, 0).is_err());
        save(&bak, b"broken").unwrap();
        assert!(r.entries[0].backup(dir.path(), id, 0).is_err());
        save(&bak, b"before").unwrap();
        assert_eq!(
            r.entries[0].backup(dir.path(), id, 0).unwrap().unwrap(),
            b"before"
        );
        for bad in ["/../file", "/tmp//x", "/a/../../b", "relative"] {
            let mut data = metadata.clone();
            data["entries"][0]["path"] = bad.into();
            save(&path, &serde_json::to_vec(&data).unwrap()).unwrap();
            assert!(Record::read(&path, "host").is_err())
        }
        let mut missing = metadata.clone();
        missing["entries"][0].as_object_mut().unwrap().remove("old");
        save(&path, &serde_json::to_vec(&missing).unwrap()).unwrap();
        assert!(Record::read(&path, "host").is_err());
        let mut data = metadata;
        data["entries"] = serde_json::json!([e, e]);
        save(&path, &serde_json::to_vec(&data).unwrap()).unwrap();
        assert!(Record::read(&path, "host").is_err());
        assert!(timestamp("20269999231809123456789").is_none());
    }
    #[test]
    #[ignore]
    fn live_deploy_ftp_selective_rollback() {
        let guard = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let a = Endpoint::fixture(2121, &guard);
        let b = Endpoint::fixture(2122, &guard);
        let mut src = a.open().unwrap();
        let mut dst = b.open().unwrap();
        let paths = ["export.php", "cart.js", "feed.json", "other.txt"]
            .map(|s| format!("/{}-{s}", std::process::id()));
        for p in &paths {
            src.replace(p, Some(b"new")).unwrap()
        }
        dst.replace(&paths[0], Some(b"before")).unwrap();
        dst.replace(&paths[1], Some(b"first")).unwrap();
        let deploy = |names: &[String]| {
            let mut p =
                Plan::scan(a.clone(), b.clone(), "/".into(), "/".into(), names.to_vec()).unwrap();
            for i in &mut p.items {
                i.selected = true
            }
            p.step = Step::Review;
            p.apply().unwrap().id
        };
        let id = deploy(&paths[..3]);
        let second = deploy(&paths[3..]);
        assert_eq!(History::open(b.clone(), None).unwrap().id, second);
        dst.replace(&paths[1], Some(b"edit")).unwrap();
        let open = || History::open(b.clone(), Some(&id)).unwrap();
        let mut plan = open();
        assert!(plan.items[1].state == State::Changed && !plan.items[1].selected);
        plan.select(Step::Select);
        plan.items[2].selected = false;
        plan.select(Step::Undo);
        let bak = store(&b).unwrap().join(format!("{id}-0.bak"));
        save(&bak, b"bad").unwrap();
        assert!(plan.apply().is_err());
        assert!(open().items[0].state == State::Damaged);
        assert_eq!(dst.file(&paths[0], MAX).unwrap().unwrap(), b"new");
        save(&bak, b"before").unwrap();
        let mut plan = open();
        plan.select(Step::Select);
        plan.items[2].selected = false;
        plan.select(Step::Undo);
        let done = plan.apply().unwrap();
        let result = History::open(b.clone(), Some(&done.id)).unwrap();
        assert!(result.step == Step::Restored);
        assert!(result.items[0].state == State::Restored);
        assert!(result.items[1..].iter().all(|i| i.state == State::Skipped));
        assert_eq!(result.history.record.unwrap().rollback_of, Some(id.clone()));
        assert_eq!(dst.file(&paths[0], MAX).unwrap().unwrap(), b"before");
        assert_eq!(dst.file(&paths[1], MAX).unwrap().unwrap(), b"edit");
        assert_eq!(dst.file(&paths[2], MAX).unwrap().unwrap(), b"new");
        dst.replace(&paths[0], Some(b"new")).unwrap();
        let mut remaining = open();
        remaining.select(Step::Select);
        assert!(remaining.items[0].state == State::Reverted && !remaining.items[0].selected);
        remaining.select(Step::Undo);
        remaining.apply().unwrap();
        assert!(dst.file(&paths[2], MAX).unwrap().is_none());
        assert_eq!(dst.file(&paths[0], MAX).unwrap().unwrap(), b"new");
        for (i, p) in paths.iter().enumerate() {
            src.replace(p, None).unwrap();
            if i != 2 {
                dst.replace(p, None).unwrap()
            }
        }
    }
    #[test]
    #[ignore]
    fn ui_deploy_history_compare_and_confirm() {
        use egui_kittest::{Harness, kittest::Queryable};
        let guard = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        for (width, dark) in [(240., true), (980., true), (240., false), (980., false)] {
            let id = "20261227143201000000000".to_owned();
            let items = ["/www/export.php", "/www/cart.js", "/www/feed.json"]
                .into_iter()
                .enumerate()
                .map(|(i, path)| Item {
                    path: path.into(),
                    selected: i != 1,
                    old: (i != 2).then(|| b"$limit = 100;".to_vec()),
                    new: b"$limit = 500;".to_vec(),
                    state: if i == 1 { State::Changed } else { State::Ready },
                    ..Default::default()
                })
                .collect();
            let history = History {
                rows: vec![
                    Summary {
                        id: id.clone(),
                        label: "export.php".into(),
                        count: 3,
                    },
                    Summary {
                        id: "20261226140802000000000".into(),
                        label: "style.css".into(),
                        count: 2,
                    },
                ],
                ..Default::default()
            };
            let plan = Plan {
                target: Endpoint::fixture(2122, &guard),
                source: None,
                items,
                step: Step::History,
                history,
                title: "stage.example /www → shop.example /www".into(),
                preview: None,
                id,
            };
            let mut h = Harness::builder()
                .with_context_setup(|ctx| {
                    crate::theme::install_fonts(ctx, None, None, &[], 4).unwrap()
                })
                .with_size(egui::vec2(width, 650.))
                .build_ui_state(
                    move |ui, p: &mut Plan| {
                        let pal = crate::theme::palette(dark, 0, &Default::default());
                        crate::theme::apply(ui.ctx(), &pal, dark, 6, 14.);
                        assert!(p.ui(ui, &pal).is_none());
                    },
                    plan,
                );
            h.run_steps(4);
            if width > 680. {
                let first = h.get_by_label_contains("export.php · 3").rect();
                let next = h.get_by_label_contains("style.css · 2").rect();
                assert!(first.bottom() <= next.top() && first.width() > 160.);
            }
            h.get_by_label("Изменён позже");
            h.get_all_by_label("Сравнить").next().unwrap().click();
            h.run_steps(4);
            h.get_by_label("До выкладки");
            h.get_by_label("Сейчас на сервере");
            h.get_by_label("Подготовить откат").click();
            h.run_steps(4);
            h.get_by_label("Выбрано 2 из 3");
            h.get_by_label("Отмена").click();
            h.run_steps(4);
            h.get_by_label("Подготовить откат").click();
            h.run_steps(4);
            h.get_by_label("Проверить и откатить").click();
            h.run_steps(4);
            h.get_by_label("Восстановить");
            h.get_by_label("Удалить");
            h.get_by_label("Подтвердить откат");
            assert!(h.query_by_label("/www/cart.js").is_none());
        }
    }
}
