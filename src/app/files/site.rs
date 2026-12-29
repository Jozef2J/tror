use super::*;
use crate::db::search::SiteRows;
use crate::remote::{
    self, SearchEvent, SearchJob, SearchParams,
    panel::{
        publish::changes::{Batch, Selection},
        snapshot::Endpoint,
    },
};
use std::collections::{BTreeMap, HashSet};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TryRecvError, channel},
};

mod related;

#[cfg(test)]
mod tests;

struct Row {
    path: String,
    line: usize,
    text: String,
    selected: bool,
    doc: Option<u64>,
}

#[derive(Default)]
struct Results {
    needle: String,
    mask: String,
    exclude: [bool; 3],
    case: bool,
    target: Option<Endpoint>,
    host: String,
    root: String,
    remote: Option<SearchJob>,
    stop: Arc<AtomicBool>,
    tabs: Option<Receiver<Vec<Row>>>,
    db: Option<SiteRows>,
    rows: Vec<Row>,
    status: String,
    note: String,
}

impl Drop for Results {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Results {
    fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(job) = &self.remote {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn busy(&self) -> bool {
        self.remote.is_some()
            || self.tabs.is_some()
            || self.db.as_ref().is_some_and(|db| db.waiting)
    }

    fn poll(&mut self) {
        if let Some(db) = &mut self.db {
            db.poll();
        }
        if let Some(rx) = &self.tabs {
            match rx.try_recv() {
                Ok(rows) => {
                    self.rows.extend(rows);
                    self.tabs = None;
                }
                Err(TryRecvError::Disconnected) => self.tabs = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some(job) = &self.remote else { return };
        for _ in 0..250 {
            match job.rx.try_recv() {
                Ok(SearchEvent::Hit {
                    path,
                    line: Some(line),
                    text,
                }) => {
                    if path
                        .strip_prefix(self.root.trim_end_matches('/'))
                        .is_some_and(|s| s.starts_with('/'))
                        && !path.split('/').any(|p| matches!(p, ".." | "."))
                        && !path.chars().any(char::is_control)
                    {
                        self.rows.push(Row {
                            path,
                            line,
                            text,
                            selected: true,
                            doc: None,
                        });
                    }
                }
                Ok(SearchEvent::Hit { .. }) => {}
                Ok(SearchEvent::Status(note)) => self.status = note,
                Ok(SearchEvent::Done(note) | SearchEvent::Failed(note)) => {
                    self.status = note;
                    self.remote = None;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.status = tr!("Нет связи").into();
                    self.remote = None;
                    break;
                }
            }
        }
    }

    fn selection(&self) -> Selection {
        let mut files = Selection::new();
        for row in &self.rows {
            if row.doc.is_none() && row.selected {
                files
                    .entry(row.path.clone())
                    .or_default()
                    .insert(row.line, row.text.clone());
            }
        }
        files
    }
}

#[derive(Default)]
struct Links {
    target: Option<Endpoint>,
    title: String,
    rx: Option<Receiver<Result<Vec<String>, String>>>,
    names: Vec<String>,
    error: String,
}

#[derive(Default)]
pub(in crate::app) struct Site {
    panel: usize,
    root: String,
    profile: String,
    mask: String,
    case: bool,
    exclude: [bool; 3],
    filter: usize,
    options: bool,
    replace: bool,
    replacement: String,
    results: Results,
    links: Option<Links>,
    task: Option<Receiver<Result<Batch, String>>>,
    review: Option<Batch>,
    done: bool,
    applying: bool,
    message: String,
}

impl Site {
    pub(in crate::app) fn writing(&self) -> bool {
        self.applying
    }
    pub(in crate::app) fn poll(&mut self, ctx: &egui::Context) {
        self.results.poll();
        if self.results.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(70));
        }
        if let Some(links) = &mut self.links
            && let Some(rx) = &links.rx
        {
            match rx.try_recv() {
                Ok(Ok(files)) => {
                    links.names = files;
                    links.rx = None;
                }
                Ok(Err(message)) => {
                    links.error = message;
                    links.rx = None;
                }
                Err(TryRecvError::Disconnected) => {
                    links.error = tr!("Нет связи").into();
                    links.rx = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.task {
            let result = match rx.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err(tr!("Нет связи").into()),
            };
            let writing = self.applying;
            self.done = writing && result.is_ok();
            self.applying = false;
            self.task = None;
            match result {
                Ok(batch) => self.review = Some(batch),
                Err(message) if writing => {
                    let recovery =
                        tr!("После частичной записи проверьте последнюю копию в журнале работ.");
                    self.message = format!("{message} {recovery}");
                }
                Err(message) => self.message = message,
            }
        }
    }

    fn launch(
        &mut self,
        ctx: &egui::Context,
        apply: bool,
        work: impl FnOnce() -> Result<Batch, String> + Send + 'static,
    ) {
        self.message.clear();
        self.applying = apply;
        self.done = false;
        let (tx, rx) = channel();
        self.task = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
    }

    fn host(&mut self, index: usize, panels: &[RemotePanel]) {
        self.panel = index;
        self.profile = panels
            .get(index)
            .and_then(|p| p.connected_profile())
            .unwrap_or_default()
            .into();
        self.root = panels
            .get(index)
            .map(|p| p.cwd().to_owned())
            .unwrap_or_default();
        if self.root.is_empty() {
            self.root = "/".into();
        }
    }

    fn reset(&mut self) {
        self.results = Results::default();
        self.review = None;
        self.done = false;
        self.message.clear();
        self.filter = 0;
    }
}

fn tabs(
    docs: &[Document],
    query: &str,
    case: bool,
    stop: Arc<AtomicBool>,
    ctx: egui::Context,
) -> Receiver<Vec<Row>> {
    let list = docs
        .iter()
        .map(|d| (d.id, d.title(), d.rope.clone()))
        .collect::<Vec<_>>();
    let (tx, rx) = channel();
    let query = query.to_owned();
    std::thread::spawn(move || {
        let mut rows = Vec::new();
        if let Ok(re) = crate::text::search::pattern(&query, false, case, false) {
            'files: for (id, title, rope) in list {
                for (n, line) in rope.lines().enumerate() {
                    if stop.load(Ordering::Relaxed) || rows.len() >= 2000 {
                        break 'files;
                    }
                    let line = line.to_string();
                    if re.is_match(&line) {
                        rows.push(Row {
                            doc: Some(id),
                            path: title.clone(),
                            line: n + 1,
                            text: line.trim().chars().take(200).collect(),
                            selected: false,
                        });
                    }
                }
            }
        }
        let _ = tx.send(rows);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    });
    rx
}

impl TrorApp {
    pub(in crate::app) fn open_site(&mut self, replace: bool) {
        self.find_files.search_tabs_only(false);
        self.find.scope = SITE_SCOPE;
        self.find.files = true;
        self.find.focus = true;
        let site = &mut self.site;
        site.links = None;
        if site.task.is_some() || site.review.is_some() {
            return;
        }
        site.replace = replace;
        if replace {
            site.exclude[0] = false;
        }
        site.filter = 0;
        if site.results.needle.is_empty() || site.profile.is_empty() {
            let current = self
                .docs
                .get(self.active)
                .and_then(|d| d.remote.as_ref())
                .map(|r| r.0.as_str());
            let panel = self
                .remotes
                .iter()
                .position(|p| p.connected_profile().is_some() && p.connected_profile() == current)
                .or_else(|| self.remotes.iter().position(|p| p.connected()));
            if let Some(index) = panel
                && (site.profile.is_empty()
                    || !self
                        .remotes
                        .get(site.panel)
                        .is_some_and(|p| p.connected_profile() == Some(&site.profile)))
            {
                site.host(index, &self.remotes);
            }
        }
    }

    pub(in crate::app) fn show_related(&mut self, id: u64, ctx: &egui::Context) {
        if self.site.task.is_some() || self.site.review.is_some() {
            self.open_site(false);
            return;
        }
        let Some(doc) = self.docs.iter().find(|doc| doc.id == id) else {
            return;
        };
        let (target, path) = if let Some((profile, path)) = &doc.remote {
            let Some(host) = self
                .remotes
                .iter()
                .find(|p| p.connected_profile() == Some(profile))
                .and_then(|p| p.endpoint())
            else {
                self.notify(tr!("Нет связи"), ctx.input(|i| i.time));
                return;
            };
            (Some(host), path.clone())
        } else if let Some(path) = &doc.path {
            (None, path.to_string_lossy().into_owned())
        } else {
            return;
        };
        let source = doc.prefix(262144);
        let (tx, rx) = channel();
        let links = Links {
            target: target.clone(),
            title: doc.title(),
            rx: Some(rx),
            ..Default::default()
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(related::find(path, source, target));
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
        self.search.close();
        self.open_site(false);
        self.site.links = Some(links);
    }

    fn start_site(&mut self, ctx: &egui::Context) {
        let needle = self.find_files.query().to_owned();
        if needle.is_empty() || self.site.task.is_some() {
            return;
        }
        let site = &mut self.site;
        site.reset();
        site.options = false;
        let r = &mut site.results;
        r.needle = needle.clone();
        r.case = site.case;
        r.mask = site.mask.clone();
        r.exclude = site.exclude;
        if site.replace
            && (site.exclude[0] || !self.remotes.get(site.panel).is_some_and(|p| p.connected()))
        {
            site.options = true;
            site.message = tr!("Выберите доступный источник поиска.").into();
            return;
        }
        if !site.exclude[0]
            && let Some(panel) = self.remotes.get(site.panel)
            && let Some(host) = panel.connected_profile()
            && let Some(target) = panel.endpoint()
        {
            let root = site.root.trim().trim_end_matches('/');
            let root = if root.is_empty() { "/" } else { root };
            if !root.starts_with('/')
                || root.split('/').any(|s| s == ".." || s == ".")
                || root.chars().any(char::is_control)
            {
                site.message = tr!("Проверьте путь, права и символьные ссылки.").into();
                return;
            }
            site.profile = host.to_owned();
            r.host = host.to_owned();
            r.root = root.to_owned();
            let params = SearchParams {
                root: r.root.clone(),
                query: needle.clone(),
                case: r.case,
                word: false,
                regex: false,
                content: true,
                files_only: true,
                mask: site.mask.clone(),
                excludes: panel.site_excludes(),
            };
            r.remote = Some(target.search(params, ctx.clone()));
            r.target = Some(target);
        }
        if !site.replace && !site.exclude[1] && self.db.site_label().is_some() {
            r.db = self.db.site_search(&needle, r.case, r.stop.clone());
            if r.db.is_none() {
                r.note = tr!("База данных занята").into();
            }
        }
        if !site.replace && !site.exclude[2] {
            r.tabs = Some(tabs(
                &self.docs,
                &needle,
                r.case,
                r.stop.clone(),
                ctx.clone(),
            ));
        }
        if !r.busy() {
            site.message = tr!("Выберите доступный источник поиска.").into();
        }
    }
}

use crate::remote::findfiles::Out;
use crate::widgets::{chip, primary};

fn link(ui: &mut Ui, title: &str, text: &str, pal: &Palette) -> bool {
    let label = if text.is_empty() {
        title.to_owned()
    } else {
        format!("{title}   ·   {text}")
    };
    let clicked = ui
        .add(
            egui::Label::new(RichText::new(label).color(pal.accent))
                .truncate()
                .sense(Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{title}\n{text}"));
    clicked.clicked()
}

fn dirty(docs: &[Document], host: &str, path: &str) -> bool {
    docs.iter().any(|d| {
        d.remote
            .as_ref()
            .is_some_and(|(name, file)| name == host && file == path)
            && d.dirty()
    })
}

fn choose(rows: &mut [Row], indices: &[usize], value: bool) {
    for &idx in indices {
        rows[idx].selected = value;
    }
}

impl Site {
    fn options(&mut self, ui: &mut Ui, panels: &[RemotePanel], db: &DbPanel) {
        let hosts = panels
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((i, p.connected_profile()?)))
            .collect::<Vec<_>>();
        let mut selected = self.panel;
        if !hosts.iter().any(|p| p.0 == selected)
            && let Some(first) = hosts.first()
        {
            selected = first.0;
        }
        ui.horizontal(|ui| {
            let mut active = !self.exclude[0];
            ui.add_enabled(
                !hosts.is_empty(),
                egui::Checkbox::new(&mut active, tr!("Файлы хоста")),
            );
            self.exclude[0] = !active;
            egui::ComboBox::from_id_salt("site_host")
                .width(145.0)
                .selected_text(
                    panels
                        .get(selected)
                        .and_then(|p| p.connected_profile())
                        .unwrap_or(tr!("Нет связи")),
                )
                .show_ui(ui, |ui| {
                    for &(i, name) in &hosts {
                        ui.selectable_value(&mut selected, i, name);
                    }
                });
            if selected != self.panel
                || panels
                    .get(selected)
                    .and_then(|p| p.connected_profile())
                    .unwrap_or_default()
                    != self.profile
            {
                self.host(selected, panels);
            }
            ui.add(
                TextEdit::singleline(&mut self.root)
                    .desired_width(135.0)
                    .hint_text(tr!("Папка")),
            );
            ui.add(
                TextEdit::singleline(&mut self.mask)
                    .desired_width(ui.available_width() - 5.0)
                    .hint_text("*.php, *.twig"),
            );
        });
        if !self.replace {
            let label = db.site_label();
            ui.horizontal(|ui| {
                let mut active = !self.exclude[1];
                ui.add_enabled(
                    label.is_some(),
                    egui::Checkbox::new(&mut active, tr!("База данных")),
                );
                self.exclude[1] = !active;
                ui.add_sized(
                    [220.0, 22.0],
                    egui::Label::new(label.as_deref().unwrap_or(tr!("Нет связи"))).truncate(),
                );
                let mut tabs = !self.exclude[2];
                ui.checkbox(&mut tabs, tr!("Открытые вкладки"));
                self.exclude[2] = !tabs;
            });
        }
    }

    fn header(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        find: &mut remote::findfiles::FindFiles,
        panels: &[RemotePanel],
        db: &DbPanel,
    ) -> bool {
        let mut start = false;
        ui.horizontal(|ui| {
            start = find.site_field(ui);
            ui.toggle_value(&mut self.case, "Aa")
                .on_hover_text(tr!("Учитывать регистр"));
            if ui
                .selectable_label(self.options, tr!("Область поиска"))
                .clicked()
            {
                self.options = !self.options;
            }
            if ui.selectable_label(self.replace, tr!("Замена")).clicked() {
                self.replace = !self.replace;
                if self.replace {
                    self.exclude[0] = false;
                }
                self.filter = 0;
            }
            if self.results.busy() {
                if ui.button(tr!("Стоп")).clicked() {
                    self.results.cancel();
                }
            } else if ui
                .add_enabled(!find.query().is_empty(), primary(tr!("Найти"), pal))
                .clicked()
            {
                start = true;
            }
        });
        if self.options {
            self.options(ui, panels, db);
        }
        if self.replace {
            ui.horizontal(|ui| {
                ui.add(
                    TextEdit::singleline(&mut self.replacement)
                        .hint_text(tr!("Заменить на"))
                        .desired_width(265.0),
                );
                ui.small(tr!("Только файлы хоста. БД и вкладки исключены."));
            });
        }
        let name = panels
            .get(self.panel)
            .and_then(|p| p.connected_profile())
            .unwrap_or(tr!("Нет связи"));
        ui.horizontal(|ui| {
            if !self.exclude[0] && panels.get(self.panel).is_some_and(|p| p.connected()) {
                ui.add_sized(
                    [270.0, 20.0],
                    egui::Label::new(
                        RichText::new(format!("{name}  ›  {}", self.root))
                            .color(pal.subtext)
                            .small(),
                    )
                    .truncate(),
                );
            }
            if !self.replace
                && !self.exclude[1]
                && let Some(label) = db.site_label()
            {
                ui.add(
                    egui::Label::new(RichText::new(label).small().color(pal.subtext)).truncate(),
                );
            }
        });
        start
    }

    fn prepare(&mut self, ctx: &egui::Context, docs: &[Document], panels: &[RemotePanel]) {
        let r = &self.results;
        let Some(target) = r
            .target
            .clone()
            .filter(|t| panels.iter().any(|p| p.matches_endpoint(t)))
        else {
            self.message = tr!("Нет связи").into();
            return;
        };
        let selection = r.selection();
        if let Some(path) = selection.keys().find(|p| dirty(docs, &r.host, p)) {
            self.message = tf!(
                "Есть несохранённые изменения: {path}",
                "Unsaved changes: {path}"
            );
            return;
        }
        let needle = r.needle.clone();
        let case = r.case;
        let replacement = self.replacement.clone();
        self.launch(ctx, false, move || {
            Batch::prepare(target, selection, needle, case, replacement)
        });
    }
}

impl TrorApp {
    pub(in crate::app) fn site_ui(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        actions: &mut Vec<Action>,
    ) {
        ui.spacing_mut().item_spacing.y = 5.0;
        if self.site.task.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if self.site.applying {
                    tr!("Запись и проверка файлов…")
                } else {
                    tr!("Проверка файлов…")
                });
            });
            return;
        }
        if self.site.review.is_some() {
            self.site_review(ui, pal, actions);
            return;
        }
        if self.site.links.is_some() {
            self.related_ui(ui, pal);
            return;
        }
        if self
            .site
            .header(ui, pal, &mut self.find_files, &self.remotes, &self.db)
        {
            self.start_site(ui.ctx());
        }
        if !self.site.message.is_empty() {
            ui.add(egui::Label::new(RichText::new(&self.site.message).color(pal.warn)).truncate())
                .on_hover_text(&self.site.message);
        }
        let r = &self.site.results;
        if r.needle.is_empty() {
            ui.separator();
            ui.label(if self.site.replace {
                tr!("Выберите папку хоста. Перед записью появится список изменений.")
            } else {
                tr!("Поиск в файлах хоста, подключённой базе и открытых вкладках")
            });
            if let Some(doc) = self.docs.get(self.active)
                && doc.has_file()
                && ui.button(tr!("Связанные файлы")).clicked()
            {
                actions.push(Action::Related(doc.id));
            }
            return;
        }
        if r.needle != self.find_files.query()
            || r.case != self.site.case
            || r.mask != self.site.mask
            || r.exclude != self.site.exclude
            || (r.target.is_some()
                && (r.root.trim_end_matches('/') != self.site.root.trim_end_matches('/')
                    || r.host != self.site.profile))
        {
            ui.label(tr!("Параметры изменились. Повторите поиск."));
            return;
        }
        self.site_rows(ui, pal, actions);
    }

    fn related_ui(&mut self, ui: &mut Ui, pal: &Palette) {
        let Some(links) = &mut self.site.links else {
            return;
        };
        let mut back = false;
        ui.horizontal(|ui| {
            back = ui.button(tr!("К поиску")).clicked();
            ui.strong(tr!("Связанные файлы"));
            ui.add(egui::Label::new(&links.title).truncate());
        });
        if links.rx.is_some() {
            ui.spinner();
        } else if !links.error.is_empty() {
            ui.colored_label(pal.warn, &links.error);
        } else if links.names.is_empty() {
            ui.label(tr!("Связанные файлы не найдены."));
        }
        let mut open = None;
        ScrollArea::vertical().id_salt("site_links").show(ui, |ui| {
            for path in &links.names {
                if link(ui, remote::file_name(path), path, pal) {
                    open = Some(path.clone());
                }
            }
        });
        if let Some(path) = open {
            if let Some(target) = &links.target {
                if let Some(panel) = self.remotes.iter_mut().find(|p| p.matches_endpoint(target)) {
                    panel.open_remote(path);
                } else {
                    links.error = tr!("Нет связи").into();
                }
            } else {
                self.find_out = Some(Out::Open(PathBuf::from(path), 1));
            }
        }
        if back {
            self.site.links = None;
        }
    }

    fn site_rows(&mut self, ui: &mut Ui, pal: &Palette, actions: &mut Vec<Action>) {
        let site = &mut self.site;
        let r = &mut site.results;
        let mut files = BTreeMap::<&str, Vec<usize>>::new();
        let mut tabs = Vec::new();
        let mut seen = HashSet::new();
        for row in &r.rows {
            if row.doc.is_none() {
                seen.insert((row.path.as_str(), row.line, row.text.as_str()));
            }
        }
        for (i, row) in r.rows.iter().enumerate() {
            if let Some(id) = row.doc {
                if !self
                    .docs
                    .iter()
                    .find(|d| d.id == id)
                    .and_then(|d| d.remote.as_ref())
                    .is_some_and(|(host, path)| {
                        host == &r.host
                            && seen.contains(&(path.as_str(), row.line, row.text.as_str()))
                    })
                {
                    tabs.push(i);
                }
            } else {
                files.entry(&row.path).or_default().push(i);
            }
        }
        let db_count =
            r.db.as_ref()
                .map_or(0, |db| db.hits.iter().map(|h| h.1).sum::<u64>());
        let count = files.values().map(Vec::len).sum::<usize>();
        let mut prepare = false;
        let mut toggle = None;
        if site.replace {
            let checked = r
                .rows
                .iter()
                .filter(|row| row.doc.is_none() && row.selected)
                .count();
            ui.horizontal(|ui| {
                let mut all = checked == count && count > 0;
                if ui
                    .checkbox(
                        &mut all,
                        tf!(
                            "Выбрано строк: {checked} из {count}",
                            "Selected lines: {checked} of {count}"
                        ),
                    )
                    .changed()
                {
                    toggle = Some((files.values().flatten().copied().collect::<Vec<_>>(), all));
                }
                prepare = ui
                    .add_enabled(
                        checked != 0 && !r.busy() && site.replacement != r.needle,
                        primary(tr!("Проверить замену"), pal),
                    )
                    .clicked();
                if site.replacement.is_empty() {
                    ui.colored_label(pal.warn, tr!("Удаление текста"));
                }
            });
        } else {
            ui.horizontal(|ui| {
                for (i, (label, n)) in [
                    (tr!("Все"), count as u64 + db_count + tabs.len() as u64),
                    (tr!("Хост"), count as u64),
                    (tr!("БД"), db_count),
                    (tr!("Вкладки"), tabs.len() as u64),
                ]
                .into_iter()
                .enumerate()
                {
                    if chip(ui, pal, site.filter == i, None, &format!("{label}  {n}")).clicked() {
                        site.filter = i;
                    }
                }
                if let Some(doc) = self.docs.get(self.active)
                    && ui.button(tr!("Связанные файлы")).clicked()
                {
                    actions.push(Action::Related(doc.id));
                }
            });
        }
        ui.horizontal(|ui| {
            if r.busy() {
                ui.spinner();
            }
            let status = format!("{} {}", r.status, r.note);
            ui.add(egui::Label::new(RichText::new(&status).small().color(pal.subtext)).truncate())
                .on_hover_text(status);
        });
        let mut open = None;
        let mut db_open = None;
        enum ResultLine<'a> {
            Title(String),
            Table(usize, &'a str, u64),
            File(&'a str, &'a [usize]),
            Hit(usize),
        }
        let mut lines = Vec::new();
        if !site.replace
            && matches!(site.filter, 0 | 2)
            && let Some(db) = &r.db
        {
            lines.push(ResultLine::Title(format!(
                "{}  ·  {}  {}",
                tr!("База данных"),
                db.label,
                db.error
            )));
            for (index, (table, n, _)) in db.hits.iter().enumerate() {
                lines.push(ResultLine::Table(index, table, *n));
            }
        }
        if site.replace || matches!(site.filter, 0 | 1) {
            for (path, indices) in &files {
                lines.push(ResultLine::File(path, indices));
                lines.extend(indices.iter().copied().map(ResultLine::Hit));
            }
        }
        if !site.replace && matches!(site.filter, 0 | 3) && !tabs.is_empty() {
            lines.push(ResultLine::Title(tr!("Открытые вкладки").into()));
            lines.extend(tabs.into_iter().map(ResultLine::Hit));
        }
        if !r.busy()
            && !lines
                .iter()
                .any(|entry| matches!(entry, ResultLine::Hit(_) | ResultLine::Table(..)))
        {
            lines.push(ResultLine::Title(tr!("Нет совпадений").into()));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .id_salt(("site_matches", site.filter, site.replace, &r.needle))
            .auto_shrink(false)
            .show_rows(ui, 27.0, lines.len(), |ui, visible| {
                for n in visible {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 27.0),
                        Layout::left_to_right(Align::Center),
                        |ui| match lines[n] {
                            ResultLine::Title(ref title) => {
                                ui.add(egui::Label::new(RichText::new(title).strong()).truncate())
                                    .on_hover_text(title);
                            }
                            ResultLine::Table(index, table, total) => {
                                if link(ui, table, &tf!("строк: {total}", "rows: {total}"), pal)
                                {
                                    db_open = Some(index);
                                }
                            }
                            ResultLine::File(path, indices) => {
                                if site.replace {
                                    let mut all = indices.iter().all(|i| r.rows[*i].selected);
                                    if ui.checkbox(&mut all, "").on_hover_text(path).changed() {
                                        toggle = Some((indices.to_vec(), all));
                                    }
                                }
                                ui.add(egui::Label::new(RichText::new(path).strong()).truncate())
                                    .on_hover_text(path);
                            }
                            ResultLine::Hit(idx) => {
                                let row = &r.rows[idx];
                                if site.replace {
                                    let mut selected = row.selected;
                                    if ui
                                        .checkbox(&mut selected, "")
                                        .on_hover_text(&row.text)
                                        .changed()
                                    {
                                        toggle = Some((vec![idx], selected));
                                    }
                                }
                                let title = if row.doc.is_some() {
                                    format!("{}  ·  {}", row.path, row.line)
                                } else {
                                    row.line.to_string()
                                };
                                if !site.replace {
                                    ui.add_space(16.0);
                                }
                                if link(ui, &title, &row.text, pal) {
                                    open = Some(idx);
                                }
                            }
                        },
                    );
                }
            });
        if let Some((indices, on)) = toggle {
            choose(&mut r.rows, &indices, on);
        }
        if let Some(idx) = open {
            let row = &r.rows[idx];
            if let Some(id) = row.doc {
                self.find_out = Some(Out::OpenDoc(id, row.line));
            } else if let Some(panel) = self
                .remotes
                .iter_mut()
                .find(|p| r.target.as_ref().is_some_and(|t| p.matches_endpoint(t)))
            {
                panel.open_remote_at(row.path.clone(), Some(row.line));
            } else {
                site.message = tr!("Нет связи").into();
            }
        }
        if let Some(index) = db_open
            && let Some(db) = &r.db
        {
            if self.db.open_site_rows(db, index) {
                actions.push(Action::Show(Pane::Db));
            } else {
                site.message = tr!("Проверьте подключение к базе и повторите поиск.").into();
            }
        }
        if prepare {
            site.prepare(ui.ctx(), &self.docs, &self.remotes);
        }
    }

    fn site_review(&mut self, ui: &mut Ui, pal: &Palette, actions: &mut Vec<Action>) {
        let site = &mut self.site;
        let Some(batch) = &site.review else { return };
        let host = &site.results.host;
        let n = batch.count;
        let files = batch.paths().count();
        if site.results.target.as_ref().is_some_and(|t| t.production()) {
            ui.colored_label(pal.warn, tr!("Рабочий сервер (PROD)"));
        }
        let mut skip = false;
        let mut refresh = false;
        let mut apply = false;
        let mut back = false;
        ui.strong(tf!(
            "{host} · файлов: {files} · замен: {n}",
            "{host} · files: {files} · replacements: {n}"
        ));
        if site.done {
            ui.label(tr!("Замена выполнена. Копии сохранены в журнале работ."));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!self.publish.busy(), primary(tr!("Проверить откат"), pal))
                    .clicked()
                {
                    batch.review_undo(&mut self.publish, ui.ctx());
                    actions.push(Action::Show(Pane::Publish));
                    actions.push(Action::CloseSearch);
                }
                back = ui.button(tr!("К поиску")).clicked();
            });
        } else if batch.conflicts().len() > 0 {
            ui.colored_label(
                pal.warn,
                tr!("Файлы изменились или недоступны. Ничего не записано."),
            );
            ui.horizontal(|ui| {
                skip = ui
                    .add_enabled(files > 0, Button::new(tr!("Исключить и проверить")))
                    .clicked();
                refresh = ui.button(tr!("Повторить поиск")).clicked();
                back = ui.button(tr!("К результатам")).clicked();
            });
        } else {
            ui.label(tr!(
                "Перед записью будут созданы резервные копии. База и вкладки не изменятся."
            ));
            if site.replacement.is_empty() {
                ui.colored_label(pal.warn, tr!("Удаление текста"));
            }
            ui.horizontal(|ui| {
                back = ui.button(tr!("К результатам")).clicked();
                apply = ui
                    .add_enabled(
                        !self.publish.busy(),
                        primary(tr!("Подтвердить замену"), pal),
                    )
                    .clicked();
            });
        }
        ScrollArea::vertical()
            .id_salt("site_preview")
            .show(ui, |ui| {
                for path in batch.conflicts() {
                    ui.colored_label(pal.warn, path);
                }
                if site.done {
                    for path in batch.paths() {
                        ui.label(path);
                    }
                }
                for (file, line, before, after) in &batch.rows {
                    ui.strong(format!("{file} · {line}"));
                    ui.colored_label(pal.warn, format!("− {before}"));
                    ui.colored_label(pal.accent, format!("+ {after}"));
                }
            });
        if skip {
            for row in &mut site.results.rows {
                if batch.conflicts().any(|path| path == row.path) {
                    row.selected = false;
                }
            }
            site.review = None;
            site.prepare(ui.ctx(), &self.docs, &self.remotes);
        } else if refresh {
            self.start_site(ui.ctx());
        } else if apply {
            if !self.remotes.iter().any(|p| {
                site.results
                    .target
                    .as_ref()
                    .is_some_and(|t| p.matches_endpoint(t))
            }) || batch.paths().any(|p| dirty(&self.docs, host, p))
            {
                site.message = tr!("Проверьте подключение и несохранённые изменения.").into();
                site.review = None;
            } else if let Some(review) = site.review.take() {
                site.launch(ui.ctx(), true, move || review.apply());
            }
        } else if back {
            if site.done {
                site.reset();
            } else {
                site.review = None;
            }
        }
    }
}
