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
    preview: Option<usize>,
}
struct Item {
    source: String,
    path: String,
    old: Option<Vec<u8>>,
    new: Vec<u8>,
    selected: bool,
}
#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    destination: String,
    entries: Vec<Saved>,
}
#[derive(Serialize, Deserialize)]
struct Saved {
    path: String,
    old: Option<String>,
    new: String,
    attempted: bool,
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
        }
    }
}
impl Record {
    fn commit(&self, dir: &Path) -> Result<()> {
        save(
            &dir.join("latest.json"),
            &serde_json::to_vec(self).map_err(io)?,
        )
    }
    fn attempted(&mut self, n: usize, dir: &Path) -> Result<()> {
        self.entries.get_mut(n).ok_or_else(invalid)?.attempted = true;
        self.commit(dir)
    }
    fn prepare(plan: &Plan, dir: &Path) -> Result<Self> {
        let mut entries = Vec::new();
        for (i, item) in plan.items.iter().filter(|x| x.selected).enumerate() {
            if let Some(data) = &item.old {
                let path = dir.join(format!("{}-{i}.bak", plan.id));
                save(&path, data)?;
                if load(&path, MAX)? != *data {
                    return Err(invalid());
                }
            }
            entries.push(Saved::from_item(item))
        }
        if entries.is_empty() {
            return Err(invalid());
        }
        let record = Self {
            id: plan.id.clone(),
            destination: plan.target.identity(),
            entries,
        };
        record.commit(dir)?;
        Ok(record)
    }
    fn reopen(target: Endpoint) -> Result<Plan> {
        let dir = store(&target)?;
        let record: Self =
            serde_json::from_slice(&load(&dir.join("latest.json"), 512 * 1024)?).map_err(io)?;
        if record.destination != target.identity()
            || record.entries.len() > 64
            || record.id.len() != 23
            || !record.id.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(invalid());
        }
        let mut conn = target.open()?;
        let mut items = Vec::new();
        let mut budget = TOTAL;
        for (i, e) in record.entries.iter().enumerate() {
            if !e.attempted {
                continue;
            }
            let current = conn.file(&e.path, MAX)?;
            let now = current.as_deref().map(digest);
            if now == e.old {
                continue;
            }
            if now.as_ref() != Some(&e.new) {
                return Err(mismatch(&e.path));
            }
            let new = current.ok_or_else(invalid)?;
            let old = if let Some(hash) = &e.old {
                let data = load(&dir.join(format!("{}-{i}.bak", record.id)), MAX)?;
                if digest(&data) != *hash {
                    return Err(invalid());
                }
                Some(data)
            } else {
                None
            };
            budget = budget
                .checked_sub(new.len() + old.as_ref().map_or(0, Vec::len))
                .ok_or_else(invalid)?;
            items.push(Item {
                source: String::new(),
                path: e.path.clone(),
                old,
                new,
                selected: true,
            });
        }
        if items.is_empty() {
            return Err(tr!("Нет изменений для отката.").into());
        }
        Ok(Plan {
            title: target.description(),
            target,
            source: None,
            id: record.id,
            items,
            step: Step::Undo,
            preview: None,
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
            id: chrono::Utc::now().format("%Y%m%d%H%M%S%9f").to_string(),
            step: Step::Choose,
            preview: None,
        })
    }
    fn apply(mut self) -> Result<Self> {
        let undo = self.step == Step::Undo;
        if !undo && self.step != Step::Review {
            return Err(invalid());
        }
        let mut to = self.target.open()?;
        let mut from = if undo {
            None
        } else {
            Some(self.source.as_ref().ok_or_else(invalid)?.open()?)
        };
        self.items.retain(|i| i.selected);
        for i in &self.items {
            if let Some(conn) = &mut from
                && conn.file(&i.source, MAX)?.as_ref() != Some(&i.new)
            {
                return Err(mismatch(&i.source));
            }
            i.verify(&mut to, undo)?;
        }
        let dir = store(&self.target)?;
        let mut record = if undo {
            None
        } else {
            Some(Record::prepare(&self, &dir)?)
        };
        for (n, item) in self.items.iter().enumerate() {
            item.verify(&mut to, undo)?;
            if let Some(r) = &mut record {
                r.attempted(n, &dir)?
            }
            to.replace(
                &item.path,
                if undo {
                    item.old.as_deref()
                } else {
                    Some(&item.new)
                },
            )?;
            item.verify(&mut to, !undo)?;
        }
        self.step = if undo { Step::Restored } else { Step::Done };
        self.preview = None;
        Ok(self)
    }
    fn ui(&mut self, ui: &mut Ui, pal: &Palette) -> bool {
        let choose = self.step == Step::Choose;
        let undo = self.step == Step::Undo;
        let finished = matches!(self.step, Step::Done | Step::Restored);
        ui.strong(&self.title);
        if finished || undo {
            ui.label(format!("#{}", self.id));
        }
        if choose {
            ui.label(tr!(
                "Отличающиеся версии пропущены. Сравните их и отметьте файлы для замены."
            ));
        } else if finished {
            ui.colored_label(
                widgets::ok_color(ui),
                if self.step == Step::Done {
                    tr!("Выкладка завершена. SHA-256 проверен.")
                } else {
                    tr!("Откат завершён. SHA-256 проверен.")
                },
            );
        } else if undo {
            ui.colored_label(
                pal.warn,
                tr!("Новые файлы будут удалены, заменённые восстановлены. Проверьте список."),
            );
        } else {
            ui.label(tr!(
                "Перед записью проверим версии и сохраним резервные копии на компьютере."
            ));
        }
        let n = self.items.iter().filter(|i| i.selected).count();
        let mut run = false;
        ui.horizontal_wrapped(|ui| {
            if choose {
                if ui
                    .add_enabled(
                        n > 0,
                        widgets::primary(tf!("Проверить ({n})", "Review ({n})"), pal),
                    )
                    .clicked()
                {
                    self.preview = None;
                    self.step = Step::Review
                }
            } else if self.step == Step::Review {
                if ui
                    .add(widgets::secondary(tr!("Изменить состав"), pal))
                    .clicked()
                {
                    self.step = Step::Choose
                }
                if ui
                    .add(widgets::danger(tr!("Подтвердить выкладку"), pal))
                    .clicked()
                {
                    run = true
                }
            } else if undo {
                if ui
                    .add(widgets::danger(tr!("Подтвердить откат"), pal))
                    .clicked()
                {
                    run = true
                }
            } else if self.step == Step::Done
                && ui
                    .add(widgets::secondary(tr!("Подготовить откат"), pal))
                    .clicked()
            {
                self.step = Step::Undo
            }
        });
        ui.separator();
        for (index, i) in self.items.iter_mut().enumerate() {
            if !choose && !i.selected {
                continue;
            }
            ui.horizontal_wrapped(|ui| {
                if choose {
                    ui.checkbox(&mut i.selected, "");
                }
                let label = if i.old.is_none() {
                    if undo || self.step == Step::Restored {
                        tr!("Удалить")
                    } else {
                        tr!("Создать")
                    }
                } else if undo || self.step == Step::Restored {
                    tr!("Восстановить")
                } else {
                    tr!("Заменить")
                };
                ui.colored_label(
                    if i.old.is_some() {
                        pal.warn
                    } else {
                        pal.accent
                    },
                    label,
                );
                let w = ui.available_width().max(80.);
                if ui
                    .add_sized([w, 25.], Button::new(&i.path).truncate())
                    .on_hover_text(&i.path)
                    .clicked()
                {
                    self.preview = if self.preview == Some(index) {
                        None
                    } else {
                        Some(index)
                    }
                }
            });
            if self.preview == Some(index) {
                i.diff(ui, undo)
            }
        }
        run
    }
}
impl Item {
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
    fn diff(&self, ui: &mut Ui, undo: bool) {
        let old = self.old.as_deref().unwrap_or_default();
        let (a, b) = if undo {
            (&self.new[..], old)
        } else {
            (old, &self.new[..])
        };
        ui.monospace(format!("{} B → {} B", a.len(), b.len()));
        if a.len() + b.len() <= 65536
            && let (Ok(x), Ok(y)) = (std::str::from_utf8(a), std::str::from_utf8(b))
        {
            let diff = similar::TextDiff::configure()
                .timeout(std::time::Duration::from_millis(12))
                .diff_lines(x, y);
            for line in diff
                .iter_all_changes()
                .filter(|l| l.tag() != similar::ChangeTag::Equal)
                .take(60)
            {
                let color = if line.tag() == similar::ChangeTag::Insert {
                    widgets::ok_color(ui)
                } else {
                    widgets::DANGER
                };
                ui.label(
                    RichText::new(line.to_string().chars().take(240).collect::<String>())
                        .monospace()
                        .color(color),
                );
            }
            ui.weak(tr!("Фрагмент сравнения. Выбирается весь файл."));
        } else {
            ui.monospace(format!("SHA-256\n{}\n{}", digest(a), digest(b)));
        }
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
    pub(crate) fn ui(&mut self, ui: &mut Ui, pal: &Palette, panels: &[RemotePanel]) {
        ScrollArea::vertical().auto_shrink([false,false]).show(ui,|ui|{
 if self.task.is_some(){ui.spinner();ui.label(tr!("Проверяем файлы на сервере…"));return}
 if !self.message.is_empty(){ui.colored_label(pal.warn,&self.message);ui.label(tr!("После частичной записи проверьте последнюю копию в журнале работ."));}
 if let Some(plan)=&mut self.plan{
 if plan.ui(ui,pal) && let Some(p)=self.plan.take(){self.start(ui.ctx(),move||p.apply())}
 }else{
 ui.label(tr!("Подключите два хоста. Выберите файлы на исходном хосте и нажмите правой кнопкой → Выкладка. На втором хосте откройте нужную папку."));
 }
 ui.separator();
 ui.strong(tr!("Журнал работ"));
 for panel in panels{
 if let Some(name)=panel.connected_profile() && ui.add(widgets::secondary(tf!("Последняя копия · {name}","Latest backup · {name}"),pal)).clicked() && let Some(dst)=panel.endpoint(){
 self.start(ui.ctx(),move||Record::reopen(dst))
 }
 }
 });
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
        let undo = Record::reopen(b.clone()).unwrap();
        dst.replace(&key, Some(b"late")).unwrap();
        assert!(undo.apply().is_err());
        dst.replace(&key, Some(b"src")).unwrap();
        Record::reopen(b).unwrap().apply().unwrap();
        assert_eq!(dst.file(&key, MAX).unwrap().unwrap(), b"other");
        assert!(dst.file(&added, MAX).unwrap().is_none());
        for path in [&key, &added] {
            src.replace(path, None).unwrap()
        }
        dst.replace(&key, None).unwrap();
    }
}
