use std::collections::{BTreeSet, HashMap, HashSet};
use crate::widgets::Lit;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Button, Key, Rect, RichText, ScrollArea, Sense, TextEdit, Ui};

use crate::widgets::{dialog, dialog_button, size_label};
use crate::remote::{self, Attrs, Cmd, Connection, Entry, Event, Profile, Protocol, Store};
use crate::theme::Palette;
mod deploy;
mod lanes;
mod dialogs;
mod listing;
mod search;
mod sync_ui;
mod transfers;
mod undo;
mod view;

use crate::widgets::{self, chevron, date_label, dots_button, paint_icon, refresh_button};

pub enum PanelEvent {
    Open {
        profile: String,
        path: String,
        data: Vec<u8>,
        line: Option<usize>,
    },
    Uploaded {
        change: Option<Box<remote::SavedChange>>,
        doc: (u64, u64),
        path: String,
    },
    Conflict {
        profile: String,
        doc: (u64, u64),
        path: String,
        server: Vec<u8>,
    },
    Listed {
        profile: String,
        dir: String,
        names: Vec<String>,
    },
    Toast(String),
    LocalChanged,
    Tree(bool),
    FindFiles,
    Send {
        target: u8,
        files: Vec<(String, bool)>,
    },
    Receive(Dragged),
    Compare {
        profile: String,
        path: String,
        server: Vec<u8>,
    },
    Console(Box<remote::TermProfile>),
    Follow(String),
    Relay {
        target: u8,
        path: String,
        data: Vec<u8>,
    },
}

enum Walk {
    Size,
    Download(PathBuf),
    Relay(u8, String),
}

#[derive(Clone)]
pub struct Dragged {
    pub panel: u8,
    pub paths: Vec<(String, bool)>,
}

enum Prompt {
    NewFolder(String, String),
    NewFile(String, String),
    Rename { from: String, name: String },
    Delete(Vec<(String, bool)>),
    Extract(Vec<String>, String),
    Move(Vec<(String, String)>),
    Upload(Vec<PathBuf>, String),
}

struct AttrsDialog {
    items: Vec<(String, bool)>,
    loaded: bool,
    info: Option<Attrs>,
    mode: u32,
    octal: String,
    recursive: bool,
    dirs: bool,
    files: bool,
    mtime: String,
    mtime_was: String,
}

const SAVER_IDLE: std::time::Duration = std::time::Duration::from_secs(30);

struct Saver {
    conn: Connection,
    connected: bool,
    waiting: usize,
    idle: Option<std::time::Instant>,
}

struct Transfer {
    cmd: Cmd,
    label: String,
    error: String,
}

impl Transfer {
    fn path(&self) -> &str {
        match &self.cmd {
            Cmd::Download(path) | Cmd::Upload { path, .. } | Cmd::Touch { path, .. } => path,
            _ => "",
        }
    }
}

struct Batch {
    folder: Option<PathBuf>,
    target: String,
    downloads: bool,
    uploads: bool,
    start: std::time::Instant,
    files: usize,
    done: usize,
    total: u64,
    bytes: u64,
    sizes: HashMap<String, u64>,
    upload_times: HashMap<String, u64>,
    cleanup: Option<Box<remote::sync::Dialog>>,
    cleaning: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    cleanup_failed: bool,
    failed: HashSet<String>,
    walking: usize,
    folder_errors: usize,
    cancelled: bool,
    lost: bool,
    finished: Option<std::time::Duration>,
    open: bool,
    drag: bool,
}

impl Drop for Batch {
    fn drop(&mut self) {
        self.stop_cleanup();
    }
}

impl Batch {
    fn new() -> Batch {
        Batch {
            folder: None,
            target: String::new(),
            downloads: false,
            uploads: false,
            start: std::time::Instant::now(),
            files: 0,
            done: 0,
            total: 0,
            bytes: 0,
            sizes: HashMap::new(),
            upload_times: HashMap::new(),
            cleanup: None,
            cleaning: None,
            cleanup_failed: false,
            failed: HashSet::new(),
            walking: 0,
            folder_errors: 0,
            cancelled: false,
            lost: false,
            finished: None,
            open: true,
            drag: false,
        }
    }

    fn add(&mut self, path: String, size: u64) {
        self.files += 1;
        self.total += size;
        self.sizes.insert(path, size);
    }

    fn stop_cleanup(&mut self) {
        self.cleanup = None;
        if let Some(flag) = &self.cleaning {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn noun(&self) -> &'static str {
        match (self.downloads, self.uploads) {
            (true, false) => tr!("Скачивание с сервера"),
            (false, true) => tr!("Загрузка на сервер"),
            _ => tr!("Передача файлов"),
        }
    }

    fn idle(&self) -> bool {
        self.walking == 0 && self.sizes.len() == self.failed.len()
    }
}

fn duration_label(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

struct Row {
    path: String,
    name: String,
    depth: usize,
    entry: Option<Entry>,
}

pub struct RemotePanel {
    visible: bool,
    pub id: u8,
    tree: bool,
    peers: Vec<(u8, String)>,
    relay: HashMap<String, (u8, String)>,
    sort: crate::widgets::Sort,
    area: Rect,
    walks: HashMap<String, Walk>,
    sync: Option<crate::remote::sync::Dialog>,
    sync_times: HashMap<PathBuf, u64>,
    no_times: bool,
    pending: usize,
    progress: Option<(u64, u64)>,
    store_seen: u64,
    pub store: Store,
    selected: usize,
    conn: Option<Connection>,
    connected: bool,
    queue: Vec<Cmd>,
    transfers: std::collections::VecDeque<Transfer>,
    running: Option<Transfer>,
    lanes: Vec<lanes::Lane>,
    lanes_refused: bool,
    wake: Option<egui::Context>,
    failed: Vec<Transfer>,
    paused: bool,
    saver: Option<Saver>,
    cwd: String,
    path_input: String,
    filter: String,
    path_edit: bool,
    quick: String,
    footer_open: bool,
    footer_h: f32,
    open_files: HashSet<String>,
    rate: (Option<(std::time::Instant, u64)>, f64),
    entries: Vec<Entry>,
    children: HashMap<String, Vec<Entry>>,
    expanded: BTreeSet<String>,
    loading: HashSet<String>,
    marked: BTreeSet<String>,
    anchor: Option<String>,
    busy: Option<String>,
    prompt: Option<Prompt>,
    clip: Option<(Vec<String>, bool)>,
    undo: undo::Undo,
    hidden: bool,
    notes: Vec<PanelEvent>,
    attrs: Option<AttrsDialog>,
    host_key: Option<(String, bool)>,
    save_to: HashMap<String, PathBuf>,
    compare: HashSet<String>,
    batch: Option<Batch>,
    out_drag: Option<(PathBuf, Vec<PathBuf>)>,
    out_items: Vec<(String, bool)>,
    promise: Option<std::sync::Arc<crate::system::promise::Promise>>,
    pub drag_done: std::sync::Arc<std::sync::Mutex<Option<bool>>>,
    notice: Option<String>,
    drop_zone: Option<Rect>,
    drop_dirs: Vec<(Rect, String)>,
    external_hover: Option<String>,
    search_query: String,
    search_mask: String,
    search_root: String,
    search_content: bool,
    search_case: bool,
    search_word: bool,
    search_regex: bool,
    search_excludes: String,
    search_job: Option<remote::SearchJob>,
    hits: Vec<(String, Option<usize>, String)>,
    folded: std::collections::HashSet<String>,
    root: String,
    search_status: String,
    open_at: HashMap<String, usize>,
    new_files: HashSet<String>,
}

const DEFAULT_EXCLUDES: &str = "bitrix/cache, bitrix/managed_cache, bitrix/stack_cache, bitrix/backup, upload/resize_cache, node_modules, .git";

impl RemotePanel {
    pub fn new(id: u8) -> Self {
        let path = eframe::storage_dir("Tror").map(|dir| dir.join("connections.json"));
        let store = Store::load(path);
        Self {
            visible: false,
            id,
            tree: false,
            peers: Vec::new(),
            relay: HashMap::new(),
            sort: Default::default(),
            area: Rect::NOTHING,
            walks: HashMap::new(),
            sync: None,
            sync_times: HashMap::new(),
            no_times: false,
            pending: 0,
            progress: None,
            store_seen: Store::generation(),
            search_query: String::new(),
            search_mask: String::new(),
            search_root: String::new(),
            search_content: true,
            search_case: false,
            search_word: false,
            search_regex: false,
            search_excludes: store
                .excludes()
                .map(str::to_owned)
                .unwrap_or_else(|| DEFAULT_EXCLUDES.to_owned()),
            search_job: None,
            hits: Vec::new(),
            folded: Default::default(),
            root: String::new(),
            search_status: String::new(),
            open_at: HashMap::new(),
            new_files: HashSet::new(),
            store,
            selected: 0,
            conn: None,
            connected: false,
            queue: Vec::new(),
            transfers: Default::default(),
            running: None,
            lanes: Vec::new(),
            lanes_refused: false,
            wake: None,
            failed: Vec::new(),
            paused: false,
            saver: None,
            cwd: String::new(),
            path_input: String::new(),
            filter: String::new(),
            path_edit: false,
            quick: String::new(),
            footer_open: false,
            footer_h: 0.0,
            open_files: HashSet::new(),
            rate: (None, 0.0),
            entries: Vec::new(),
            children: HashMap::new(),
            expanded: BTreeSet::new(),
            loading: HashSet::new(),
            marked: BTreeSet::new(),
            anchor: None,
            busy: None,
            prompt: None,
            clip: None,
            undo: undo::Undo::default(),
            hidden: true,
            notes: Vec::new(),
            attrs: None,
            host_key: None,
            compare: HashSet::new(),
            save_to: HashMap::new(),
            batch: None,
            out_drag: None,
            out_items: Vec::new(),
            promise: None,
            drag_done: Default::default(),
            notice: None,
            drop_zone: None,
            drop_dirs: Vec::new(),
            external_hover: None,
        }
    }

    pub fn quick_files(&self) -> Option<(String, Vec<String>)> {
        if !self.connected {
            return None;
        }
        let name = self.store.get::<Profile>(self.selected)?.name.clone();
        let mut files: Vec<String> = self
            .entries
            .iter()
            .filter(|e| !e.is_dir)
            .map(|e| remote::join(&self.cwd, &e.name))
            .collect();
        for (dir, list) in &self.children {
            files.extend(list.iter().filter(|e| !e.is_dir).map(|e| remote::join(dir, &e.name)));
        }
        files.sort();
        files.dedup();
        Some((name, files))
    }

    pub fn source_session(&self) -> Option<std::sync::Weak<std::sync::atomic::AtomicBool>> {
        self.conn.as_ref().filter(|_| self.connected).map(|conn| std::sync::Arc::downgrade(&conn.hangup))
    }

    pub fn journal_host(&self) -> Option<&remote::JournalHost> {
        self.conn.as_ref().filter(|_| self.connected).map(|conn| &conn.journal_host)
    }

    pub fn backup_host(&self, name: &str) -> Option<remote::JournalHost> {
        self.store.find::<Profile>(name).map(remote::JournalHost::from)
    }

    pub fn connected_profile(&self) -> Option<&str> {
        self.connected
            .then(|| self.conn.as_ref().map(|c| c.profile.as_str()))
            .flatten()
    }

    pub fn compare_remote(&mut self, path: String) {
        let name = remote::file_name(&path).to_owned();
        self.compare.insert(path.clone());
        self.send(Cmd::Download(path), tf!("Скачивание {name}…", "Downloading {name}…"));
    }

    pub fn open_remote(&mut self, path: String) {
        let name = remote::file_name(&path).to_owned();
        self.send(Cmd::Download(path), tf!("Скачивание {name}…", "Downloading {name}…"));
    }

    pub fn selected_profile(&self) -> Option<(&Profile, Option<String>)> {
        let profile = self.store.get::<Profile>(self.selected)?;
        Some((profile, self.known(profile)))
    }

    fn known(&self, profile: &Profile) -> Option<String> {
        let key = format!("{}:{}", profile.host.trim(), profile.port);
        self.store.known_host(&key)
    }

    pub fn trust(&mut self, host: String, fingerprint: String) -> Result<(), String> {
        self.store.trust_host(host, fingerprint)
    }

    pub fn modal_open(&self) -> bool {
        self.prompt.is_some()
            || self.host_key.is_some()
            || self.attrs.is_some()
    }

    pub fn connected(&self) -> bool {
        self.connected
    }

    pub fn arrange(&mut self, (shown, tree, hidden): (bool, bool, bool), labels: &[Option<String>], index: usize) {
        self.visible = shown;
        self.tree = tree;
        self.hidden = hidden;
        self.peers = labels
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .filter_map(|(i, label)| Some((i as u8, label.clone()?)))
            .collect();
    }

    pub fn hover_drop(&mut self, hovered: Option<&(usize, String)>, index: usize) {
        self.external_hover = hovered.filter(|(i, _)| *i == index).map(|(_, dir)| dir.clone());
    }

    pub fn feed_promise(&mut self) {
        if self.promise.is_none() {
            return;
        }
        if self.promise.as_ref().is_some_and(|p| p.asked()) {
            self.fetch_drag_out();
        }
        if let Some(paths) = self.drag_out_ready()
            && let Some(promise) = self.promise.take()
        {
            if self.batch.as_ref().is_some_and(|b| b.drag && (b.folder_errors > 0 || !b.failed.is_empty() || b.lost || b.cancelled)) {
                promise.fail();
            } else {
                promise.fulfil(paths);
            }
            self.out_drag = None;
        }
    }

    pub fn in_use(&self) -> bool {
        self.conn.is_some() || self.saver.is_some() || self.pending > 0
    }

    pub fn can_upload(&self) -> bool {
        self.visible && self.connected
    }

    pub fn drop_zone(&self) -> Option<Rect> {
        self.drop_zone.filter(|_| self.can_upload())
    }

    fn entry(&self, path: &str) -> Option<&Entry> {
        let dir = remote::parent(path);
        let name = remote::file_name(path);
        self.children
            .get(&dir)
            .into_iter()
            .chain((dir == self.cwd).then_some(&self.entries))
            .flatten()
            .find(|e| e.name == name)
    }

    fn entry_size(&self, path: &str) -> u64 {
        self.entry(path).map_or(0, |e| e.size)
    }

    fn batch(&mut self) -> &mut Batch {
        if self.batch.as_ref().is_none_or(|b| b.finished.is_some()) {
            self.batch = Some(Batch::new());
        }
        let batch = self.batch.as_mut().expect("batch");
        batch.open = true;
        batch
    }

    pub fn download_into(&mut self, items: Vec<(String, bool)>, folder: &Path) {
        let what = match items.as_slice() {
            [(path, _)] => remote::file_name(path).to_owned(),
            _ => tf!("объектов: {}", "items: {}", items.len()),
        };
        self.push_log(
            tf!("Скачивание начато: {what} → {}", "Download started: {what} → {}", folder.display()),
            false,
        );
        let batch = self.batch();
        batch.downloads = true;
        if batch.folder.is_none() && !batch.uploads {
            batch.folder = Some(folder.to_path_buf());
            batch.target = folder.display().to_string();
        } else if batch.folder.as_deref() != Some(folder) {
            batch.folder = None;
        }
        for (path, dir) in &items {
            let size = if *dir { 0 } else { self.entry_size(path) };
            if let Some(batch) = &mut self.batch {
                if *dir {
                    batch.walking += 1;
                } else {
                    batch.add(path.clone(), size);
                }
            }
        }
        for (path, dir) in items {
            if dir {
                self.walks.insert(path.clone(), Walk::Download(folder.to_path_buf()));
                let name = remote::file_name(&path).to_owned();
                self.send(Cmd::Walk(path), tf!("Чтение папки {name}…", "Reading folder {name}…"));
            } else {
                let name = remote::file_name(&path).to_owned();
                self.save_to.insert(path.clone(), folder.join(&name));
                self.send(Cmd::Download(path), tf!("Скачивание {name}…", "Downloading {name}…"));
            }
        }
    }

    pub fn dragging(&self, ctx: &egui::Context) -> Option<Vec<(String, bool)>> {
        egui::DragAndDrop::payload::<Dragged>(ctx)
            .filter(|d| d.panel == self.id)
            .map(|d| d.paths.clone())
    }

    pub fn prepare_drag_out(
        &mut self,
        items: Vec<(String, bool)>,
    ) -> Option<std::sync::Arc<crate::system::promise::Promise>> {
        if self.out_drag.is_some() {
            return None;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let root = std::env::temp_dir().join("trorpad-drag");
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let old = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age.as_secs() > 3600);
                if old {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
        let temp = root.join(stamp.to_string());
        if std::fs::create_dir_all(&temp).is_err() {
            return None;
        }
        let tops = items
            .iter()
            .map(|(path, _)| temp.join(remote::file_name(path)))
            .collect();
        self.out_items = items;
        *self.drag_done.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.out_drag = Some((temp, tops));
        let promise = crate::system::promise::Promise::new();
        self.promise = Some(promise.clone());
        Some(promise)
    }

    pub fn fetch_drag_out(&mut self) {
        let Some((temp, _)) = self.out_drag.clone() else {
            return;
        };
        let items = std::mem::take(&mut self.out_items);
        if items.is_empty() {
            return;
        }
        self.download_into(items, &temp);
        if let Some(batch) = &mut self.batch {
            batch.drag = true;
            batch.folder = None;
            batch.target = tr!("для перетаскивания").to_owned();
        }
    }

    pub fn abandon_drag_out(&mut self) {
        self.out_items.clear();
        if let Some(promise) = self.promise.take() {
            promise.fail();
        }
        if self.out_drag.take().is_none() {
            return;
        }
        if self.batch.as_ref().is_some_and(|b| b.drag) {
            self.cancel_batch();
            self.batch = None;
        }
    }

    pub fn drag_out_ready(&self) -> Option<Vec<PathBuf>> {
        let (temp, tops) = self.out_drag.as_ref()?;
        let busy = !self.out_items.is_empty()
            || self.save_to.values().any(|p| p.starts_with(temp))
            || self
                .walks
                .values()
                .any(|w| matches!(w, Walk::Download(f) if f.starts_with(temp)));
        (!busy).then(|| tops.clone())
    }

    pub fn drop_target(&self, pos: egui::Pos2) -> Option<String> {
        if !self.can_upload() {
            return None;
        }
        self.drop_zone.filter(|z| z.contains(pos))?;
        Some(
            self.drop_dirs
                .iter()
                .find(|(rect, _)| rect.contains(pos))
                .map(|(_, dir)| dir.clone())
                .unwrap_or_else(|| self.cwd.clone()),
        )
    }

    fn push_log(&mut self, text: String, error: bool) {
        crate::system::trace::line(text, error);
    }

    pub fn site_url(&self, profile: &str, path: &str) -> Option<String> {
        let profile = self.store.find::<Profile>(profile)?;
        crate::text::preview::remote_url(&profile.url, &profile.directory, path)
    }

    fn sftp(&self) -> bool {
        self.conn.as_ref().is_some_and(|c| {
            self.store
                .find::<Profile>(&c.profile)
                .is_some_and(|p| p.protocol == Protocol::Sftp)
        })
    }

    fn send(&mut self, cmd: Cmd, busy: impl Into<String>) {
        let bulk = match &cmd {
            Cmd::Download(path) => self.save_to.contains_key(path) || self.relay.contains_key(path),
            Cmd::Upload { doc, .. } => doc.is_none(),
            Cmd::Touch { .. } => true,
            _ => false,
        };
        if bulk {
            self.transfers.push_back(Transfer {
                cmd,
                label: busy.into(),
                error: String::new(),
            });
            self.pump();
            return;
        }
        self.dispatch(cmd, busy);
    }

    fn pump(&mut self) {
        if self.paused || !self.connected {
            return;
        }
        if self.running.is_none()
            && let Some(transfer) = self.transfers.pop_front()
        {
            self.dispatch(transfer.cmd.clone(), transfer.label.clone());
            self.running = Some(transfer);
        }
        self.fill_lanes();
    }

    fn settle(&mut self, path: &str, error: Option<String>) {
        if self.settle_lane(path, error.clone()) {
            self.pump();
            return;
        }
        if self
            .running
            .as_ref()
            .is_some_and(|t| t.path() == path)
            && let Some(mut transfer) = self.running.take()
            && let Some(error) = error
        {
            transfer.error = error;
            self.failed.push(transfer);
        }
        self.pump();
    }

    fn retry_failed(&mut self) {
        for mut transfer in std::mem::take(&mut self.failed) {
            transfer.error.clear();
            self.transfers.push_back(transfer);
        }
        self.pump();
    }

    fn forget(&mut self, transfers: Vec<Transfer>) {
        for transfer in transfers {
            self.save_to.remove(transfer.path());
            self.relay.remove(transfer.path());
        }
    }

    fn dispatch(&mut self, cmd: Cmd, busy: impl Into<String>) {
        if let Some(conn) = &self.conn
            && conn.tx.send(cmd).is_ok()
        {
            self.busy = Some(busy.into());
            self.pending += 1;
        }
    }

    fn finished(&mut self) {
        self.pending = self.pending.saturating_sub(1);
        self.progress = None;
        if self.pending == 0 {
            self.busy = None;
        }
    }

    fn list(&mut self, path: String) {
        if path != self.cwd {
            self.filter.clear();
        }
        self.loading.remove(&path);
        self.send(Cmd::List(path), tr!("Чтение каталога…"));
    }

    fn load(&mut self, path: String) {
        if self.loading.insert(path.clone()) {
            self.send(Cmd::List(path), tr!("Чтение каталога…"));
        }
    }

    fn refresh_dir(&mut self, dir: &str) {
        if dir == self.cwd {
            self.list(self.cwd.clone());
        } else if self.tree && self.children.contains_key(dir) {
            self.load(dir.to_owned());
        }
    }

    fn stop_sync(&mut self) {
        self.sync = None;
        if let Some(batch) = &mut self.batch
            && (batch.cleanup.is_some() || batch.cleaning.is_some())
        {
            batch.stop_cleanup();
            batch.cleaning = None;
            batch.lost = true;
        }
    }

    fn disconnect(&mut self) {
        self.stop_sync();
        self.conn = None;
        self.lanes.clear();
        self.lanes_refused = false;
        self.connected = false;
        self.queue.clear();
        self.new_files.clear();
        self.open_at.clear();
        self.transfers.clear();
        self.running = None;
        self.failed.clear();
        self.paused = false;
        self.entries.clear();
        self.children.clear();
        self.loading.clear();
        self.marked.clear();
        self.busy = None;
        self.pending = 0;
        self.progress = None;
        self.relay.clear();
        self.walks.clear();
        self.sync_times.clear();
        self.save_to.clear();
        self.host_key = None;
        self.attrs = None;
    }

    fn connect(&mut self, ctx: &egui::Context) {
        self.stop_sync();
        self.open_at.clear();
        let Some((profile, known)) = self.selected_profile() else {
            return;
        };
        let ctx = ctx.clone();
        let wake = ctx.clone();
        self.conn = Some(remote::connect(profile, known, move || {
            ctx.request_repaint()
        }));
        self.wake = Some(wake);
        self.lanes.clear();
        self.lanes_refused = false;
        self.connected = false;
        self.entries.clear();
        self.children.clear();
        self.expanded.clear();
        self.busy = Some(tr!("Подключение…").into());
    }

    pub fn upload(
        &mut self,
        ctx: &egui::Context,
        profile: &str,
        path: &str,
        data: Vec<u8>,
        doc: (u64, u64),
        expect: Option<u64>,
    ) -> Result<&'static str, String> {
        let cmd = match expect {
            Some(hash) => Cmd::Upload {
                path: path.to_owned(),
                data,
                doc: Some(doc),
                expect: Some(hash),
            },
            None => Cmd::Review { path: path.to_owned(), doc },
        };
        let repeat = || tr!("После подключения повторите сохранение.").to_owned();
        if let Some(conn) = &self.conn
            && conn.profile == profile
        {
            if !self.connected {
                return Err(repeat());
            }
            conn.tx.send(cmd).map_err(|_| repeat())?;
            self.busy = Some(tf!("Загрузка {}…", "Uploading {}…", remote::file_name(path)));
            self.pending += 1;
            return Ok(tr!("Загрузка на сервер…"));
        }
        let Some(index) = self.store.position::<Profile>(profile) else {
            return Err(tf!("профиль «{profile}» не найден", "profile \"{profile}\" not found"));
        };
        if self.conn.is_none() {
            self.selected = index;
            self.connect(ctx);
            return Err(repeat());
        }
        match &mut self.saver {
            Some(saver) if saver.conn.profile == profile => {
                if !saver.connected {
                    return Err(repeat());
                }
                saver.conn.tx.send(cmd).map_err(|_| repeat())?;
                saver.waiting += 1;
                saver.idle = None;
            }
            Some(saver) if saver.waiting > 0 => {
                return Err(tr!("Дождитесь завершения сохранения на другом хосте.").into());
            }
            _ => {
                let Some(target) = self.store.get::<Profile>(index) else {
                    return Err(tf!("профиль «{profile}» не найден", "profile \"{profile}\" not found"));
                };
                let known = self.known(target);
                let ctx = ctx.clone();
                self.saver = Some(Saver {
                    conn: remote::connect(target, known, move || ctx.request_repaint()),
                    connected: false,
                    waiting: 0,
                    idle: None,
                });
                return Err(repeat());
            }
        }
        Ok(tr!("Сохраняю через отдельное подключение…"))
    }

    pub fn upload_local(&mut self, paths: Vec<PathBuf>) {
        let dir = self.cwd.clone();
        self.upload_local_to(paths, &dir);
    }

    pub fn upload_local_to(&mut self, paths: Vec<PathBuf>, dir: &str) {
        if self.production() {
            self.prompt = Some(Prompt::Upload(paths, dir.to_owned()));
        } else {
            self.put_local(paths, dir);
        }
    }

    fn production(&self) -> bool {
        self.conn
            .as_ref()
            .and_then(|c| self.store.find::<Profile>(&c.profile))
            .is_some_and(|p| p.production)
    }

    fn put_local(&mut self, paths: Vec<PathBuf>, dir: &str) {
        let mut files: Vec<(PathBuf, String)> = Vec::new();
        let mut stack: Vec<(PathBuf, String)> = paths
            .into_iter()
            .filter_map(|p| {
                let name = p.file_name()?.to_string_lossy().into_owned();
                Some((p, name))
            })
            .collect();
        while let Some((local, relative)) = stack.pop() {
            if !local.is_dir() {
                files.push((local, relative));
                continue;
            }
            match std::fs::read_dir(&local) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        stack.push((entry.path(), format!("{relative}/{name}")));
                    }
                }
                Err(e) => {
                    self.push_log(tf!("Не удалось прочитать папку {relative}: {e}", "Could not read folder {relative}: {e}"), true)
                }
            }
        }
        files.sort_by(|a, b| a.1.cmp(&b.1));
        if files.is_empty() {
            return;
        }
        let what = match files.as_slice() {
            [(_, relative)] => relative.clone(),
            _ => tf!("файлов: {}", "files: {}", files.len()),
        };
        self.push_log(tf!("Загрузка начата: {what} → {dir}", "Upload started: {what} → {dir}"), false);
        let batch = self.batch();
        batch.uploads = true;
        if batch.target.is_empty() || batch.downloads {
            batch.target = dir.to_owned();
        }
        if batch.downloads {
            batch.folder = None;
        }
        for (local, relative) in files {
            match std::fs::read(&local) {
                Ok(data) => {
                    let path = remote::join(dir, &relative);
                    if let Some(batch) = &mut self.batch {
                        batch.add(path.clone(), data.len() as u64);
                    }
                    self.send(
                        Cmd::Upload {
                            path,
                            data,
                            doc: None,
                            expect: None,
                        },
                        tf!("Загрузка {relative}…", "Uploading {relative}…"),
                    );
                }
                Err(e) => self.push_log(tf!("Не удалось прочитать {relative}: {e}", "Could not read {relative}: {e}"), true),
            }
        }
    }

    fn drain(conn: &Connection) -> (Vec<Event>, bool) {
        let mut events = Vec::new();
        loop {
            match conn.rx.try_recv() {
                Ok(event) => events.push(event),
                Err(std::sync::mpsc::TryRecvError::Empty) => return (events, false),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return (events, true),
            }
        }
    }

    fn poll_saver(&mut self, out: &mut Vec<PanelEvent>) {
        let Some(saver) = &mut self.saver else {
            return;
        };
        let (events, dead) = Self::drain(&saver.conn);
        let mut logs = Vec::new();
        for event in &events {
            if matches!(
                event,
                Event::Uploaded { .. } | Event::Conflict { .. } | Event::Error(_) | Event::Failed { .. }
            ) {
                saver.waiting = saver.waiting.saturating_sub(1);
            }
        }
        if saver.connected && saver.waiting == 0 && saver.idle.is_none() {
            saver.idle = Some(std::time::Instant::now());
        }
        let close = dead || saver.idle.is_some_and(|t| t.elapsed() > SAVER_IDLE);
        for event in events {
            match event {
                Event::Connected { .. } => {
                    saver.connected = true;
                    out.push(PanelEvent::Toast(tf!(
                        "Подключено к {}. Повторите сохранение.",
                        "Connected to {}. Save again.",
                        saver.conn.profile
                    )));
                }
                Event::Uploaded {
                    change,
                    path,
                    doc: Some(doc),
                } => out.push(PanelEvent::Uploaded { doc, path, change }),
                Event::Conflict { path, doc, server } => out.push(PanelEvent::Conflict {
                    profile: saver.conn.profile.clone(),
                    doc,
                    path,
                    server,
                }),
                Event::Log(text, error) => logs.push((text, error)),
                Event::HostKey { .. } => {
                    let _ = saver.conn.tx.send(Cmd::TrustHost(false));
                    out.push(PanelEvent::Toast(
                        tr!("Не сохранено: ключ сервера нужно подтвердить — подключитесь к нему в панели").into(),
                    ));
                }
                Event::Error(e) | Event::Closed(e) | Event::Failed { error: e, .. } => {
                    out.push(PanelEvent::Toast(tf!("Не сохранено: {e}", "Not saved: {e}")));
                }
                _ => {}
            }
        }
        if close {
            self.saver = None;
        }
        for (text, error) in logs {
            self.push_log(text, error);
        }
    }

    pub fn peer_label(&self) -> Option<String> {
        let conn = self.conn.as_ref().filter(|_| self.connected)?;
        Some(format!("{}: {}", conn.profile, self.cwd))
    }

    pub fn area(&self) -> Rect {
        self.area
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn reopen(&mut self, ctx: &egui::Context, profile: &str, path: &str) -> Result<(), String> {
        let cmd = Cmd::Download(path.to_owned());
        let busy = tf!("Скачивание {}…", "Downloading {}…", remote::file_name(path));
        if self.serves(profile) {
            if self.connected {
                self.send(cmd, busy);
            } else {
                self.queue.push(cmd);
            }
            return Ok(());
        }
        if self.conn.is_some() {
            return Err(tf!("панель подключена к другому серверу, а файл лежит на «{profile}»", "the panel is connected to another server, and the file is on \"{profile}\""));
        }
        let index = self
            .store
            .position::<Profile>(profile)
            .ok_or_else(|| tf!("профиль «{profile}» не найден", "profile \"{profile}\" not found"))?;
        self.selected = index;
        self.connect(ctx);
        self.queue.push(cmd);
        Ok(())
    }

    pub fn rename_file(&mut self, profile: &str, from: &str, to: &str) -> Result<(), String> {
        if !self.serves(profile) || !self.connected {
            return Err(tf!("сначала подключитесь к «{profile}»", "connect to \"{profile}\" first"));
        }
        self.send(Cmd::Rename(from.to_owned(), to.to_owned()), tr!("Переименование…"));
        Ok(())
    }

    pub fn serves(&self, profile: &str) -> bool {
        self.conn.as_ref().is_some_and(|c| c.profile == profile)
    }

    pub fn relay(&mut self, items: Vec<(String, bool)>, target: u8, target_dir: &str) {
        for (path, dir) in items {
            let name = remote::file_name(&path).to_owned();
            if dir {
                self.walks
                    .insert(path.clone(), Walk::Relay(target, target_dir.to_owned()));
                self.send(Cmd::Walk(path), tf!("Чтение папки {name}…", "Reading folder {name}…"));
                continue;
            }
            self.relay
                .insert(path.clone(), (target, remote::join(target_dir, &name)));
            self.send(Cmd::Download(path), tf!("Передача {name}…", "Transferring {name}…"));
        }
    }

    pub fn receive(&mut self, path: String, data: Vec<u8>) {
        let name = remote::file_name(&path).to_owned();
        self.send(
            Cmd::Upload {
                path,
                data,
                doc: None,
                expect: None,
            },
            tf!("Приём {name}…", "Receiving {name}…"),
        );
    }

    fn reload_store(&mut self) {
        if self.store_seen != Store::generation() {
            self.store_seen = Store::generation();
            self.store = Store::load(self.store.path().map(|p| p.to_path_buf()));
            self.selected = self
                .selected
                .min(self.store.count::<Profile>().saturating_sub(1));
        }
    }

    pub fn poll(&mut self) -> Vec<PanelEvent> {
        self.reload_store();
        let mut out = std::mem::take(&mut self.notes);
        self.poll_saver(&mut out);
        if let Some(job) = &self.search_job {
            let mut finished = false;
            while let Ok(event) = job.rx.try_recv() {
                match event {
                    remote::SearchEvent::Hit { path, line, text } => {
                        self.hits.push((path, line, text))
                    }
                    remote::SearchEvent::Status(text) => self.search_status = text,
                    remote::SearchEvent::Done(text) => {
                        self.search_status = text;
                        finished = true;
                    }
                    remote::SearchEvent::Failed(e) => {
                        self.search_status = tf!("ошибка: {e}", "error: {e}");
                        finished = true;
                    }
                }
            }
            if finished {
                let status = self.search_status.clone();
                self.push_log(tf!("Поиск на сервере: {status}", "Server search: {status}"), false);
                self.search_job = None;
            }
        }
        let (mut events, dead) = match &self.conn {
            Some(conn) => Self::drain(conn),
            None => (Vec::new(), false),
        };
        events.extend(self.lane_events());
        let profile = self
            .conn
            .as_ref()
            .map(|c| c.profile.clone())
            .unwrap_or_default();
        for event in events {
            match event {
                Event::Log(text, error) => self.push_log(text, error),
                Event::HostKey {
                    fingerprint,
                    changed,
                } => {
                    self.finished();
                    self.host_key = Some((fingerprint, changed));
                }
                Event::Connected { home, fingerprint } => {
                    self.connected = true;
                    self.root = home.clone();
                    self.no_times = false;
                    self.pending = 0;
                    if let (Some(print), Some(p)) =
                        (fingerprint, self.store.get::<Profile>(self.selected))
                    {
                        let key = format!("{}:{}", p.host.trim(), p.port);
                        if let Err(e) = self.trust(key, print) {
                            out.push(PanelEvent::Toast(tf!("Не удалось сохранить ключ: {e}", "Could not save the key: {e}")));
                        }
                    }
                    for cmd in std::mem::take(&mut self.queue) {
                        self.send(cmd, tr!("Загрузка…"));
                    }
                    self.list(home);
                    self.pump();
                }
                Event::ListingFailed { path, error } => {
                    self.finished();
                    out.push(self.listing_failed(&path, &error));
                }
                Event::Listing { path, entries } => {
                    self.finished();
                    out.push(PanelEvent::Listed {
                        profile: profile.clone(),
                        dir: path.clone(),
                        names: entries.iter().map(|e| e.name.clone()).collect(),
                    });
                    let inside = |p: &str, dir: &str| {
                        remote::parent(p) == dir
                    };
                    if self.loading.remove(&path) {
                        self.marked.retain(|m| {
                            !inside(m, &path)
                                || entries.iter().any(|e| remote::join(&path, &e.name) == *m)
                        });
                        if path == self.cwd {
                            self.entries = entries.clone();
                        }
                        self.children.insert(path, entries);
                        continue;
                    }
                    if path != self.cwd {
                        self.marked.clear();
                        self.anchor = None;
                        self.expanded.clear();
                        self.children.clear();
                    }
                    self.path_input = path.clone();
                    self.cwd = path.clone();
                    self.marked.retain(|m| {
                        !inside(m, &path)
                            || entries.iter().any(|e| remote::join(&path, &e.name) == *m)
                    });
                    self.children.insert(path, entries.clone());
                    self.entries = entries;
                    let stale: Vec<String> = self
                        .expanded
                        .iter()
                        .filter(|dir| *dir != &self.cwd)
                        .cloned()
                        .collect();
                    for dir in stale {
                        self.load(dir);
                    }
                }
                Event::Downloaded { path, data } => {
                    self.finished();
                    self.settle(&path, None);
                    if let Some((target, to)) = self.relay.remove(&path) {
                        out.push(PanelEvent::Relay {
                            target,
                            path: to,
                            data,
                        });
                        continue;
                    }
                    if self.compare.remove(&path) {
                        out.push(PanelEvent::Compare {
                            profile: profile.clone(),
                            path,
                            server: data,
                        });
                        continue;
                    }
                    let in_batch = self.batch.as_ref().is_some_and(|b| b.sizes.contains_key(&path));
                    match self.save_to.remove(&path) {
                        Some(local) if in_batch => {
                            let result = crate::text::document::write_safely(&local, &data);
                            if result.is_ok() {
                                out.push(PanelEvent::LocalChanged);
                            }
                            if result.is_ok()
                                && let Some(mtime) = self.sync_times.remove(&local)
                            {
                                crate::remote::sync::set_mtime(&local, mtime);
                            }
                            if let Some(batch) = &mut self.batch {
                                match &result {
                                    Ok(()) => {
                                        batch.done += 1;
                                        batch.bytes += batch.sizes.remove(&path).unwrap_or(0);
                                    }
                                    Err(_) => {
                                        batch.failed.insert(path.clone());
                                    }
                                }
                            }
                            if let Err(e) = result {
                                self.push_log(tf!("Не удалось записать {}: {e}", "Could not write {}: {e}", local.display()), true);
                            }
                        }
                        Some(local) => {
                            let (text, error) = match crate::text::document::write_safely(&local, &data) {
                                Ok(()) => {
                                    out.push(PanelEvent::LocalChanged);
                                    if let Some(mtime) = self.sync_times.remove(&local) {
                                        crate::remote::sync::set_mtime(&local, mtime);
                                    }
                                    (tf!("Скачано: {}", "Downloaded: {}", local.display()), false)
                                }
                                Err(e) => (
                                    tf!("Не удалось записать {}: {e}", "Could not write {}: {e}", local.display()),
                                    true,
                                ),
                            };
                            self.push_log(text.clone(), error);
                            out.push(PanelEvent::Toast(text));
                        }
                        None => out.push(PanelEvent::Open {
                            profile: profile.clone(),
                            line: self.open_at.remove(&path),
                            path,
                            data,
                        }),
                    }
                }
                Event::Conflict { path, doc, server } => {
                    self.finished();
                    self.settle(&path, None);
                    out.push(PanelEvent::Conflict {
                        profile: profile.clone(),
                        doc,
                        path,
                        server,
                    });
                }
                Event::Uploaded { path, doc, change } => {
                    self.finished();
                    self.settle(&path, None);
                    let dir = remote::parent(&path);
                    if self.new_files.remove(&path) {
                        out.push(PanelEvent::Open { profile: profile.clone(), path: path.clone(), data: Vec::new(), line: None });
                    }
                    if doc.is_none()
                        && let Some(batch) = &mut self.batch
                        && let Some(size) = batch.sizes.remove(&path)
                    {
                        batch.done += 1;
                        batch.bytes += size;
                        let refresh = !batch.sizes.keys().any(|p| remote::parent(p) == dir);
                        if !batch.cancelled && !self.no_times
                            && let Some(mtime) = batch.upload_times.remove(&path)
                        {
                            self.send(Cmd::Touch { path, mtime }, String::new());
                        }
                        if refresh {
                            self.refresh_dir(&dir);
                        }
                        continue;
                    }
                    match doc {
                        Some(doc) => out.push(PanelEvent::Uploaded { doc, path, change }),
                        None => out.push(PanelEvent::Toast(tf!("Загружено: {}", "Uploaded: {}",
                            remote::file_name(&path)
                        ))),
                    }
                    self.refresh_dir(&dir);
                }
                Event::Progress { done, total } => self.progress = Some((done, total)),
                Event::Touched(path) => {
                    self.finished();
                    self.settle(&path, None);
                    self.refresh_dir(&remote::parent(&path));
                }
                Event::SyncCleaned { root, removed, error } => {
                    self.finished();
                    if let Some(batch) = &mut self.batch {
                        batch.cleaning = None;
                        batch.cleanup_failed = error.is_some();
                    }
                    if removed > 0 {
                        out.push(PanelEvent::LocalChanged);
                        self.refresh_dir(&root);
                    }
                    let failed = error.is_some();
                    let text = if let Some(e) = error {
                        tf!("Синхронизация прервана. Удалено файлов: {removed}. {e}", "Sync stopped. Files deleted: {removed}. {e}")
                    } else {
                        tf!("Синхронизация завершена. Удалено файлов: {removed}", "Sync finished. Files deleted: {removed}")
                    };
                    self.push_log(text.clone(), failed);
                    out.push(PanelEvent::Toast(text));
                }
                Event::NoTimes(path) => {
                    self.finished();
                    self.settle(&path, None);
                    if !self.no_times {
                        self.no_times = true;
                        self.push_log(
                            tr!("Сервер не поддерживает установку времени файлов (MFMT): при синхронизации сравнение по времени выключено").to_owned(),
                            true,
                        );
                    }
                }
                Event::Scanned { dialog, verified } => {
                    self.finished();
                    if self.connected && !dead {
                        if verified {
                            self.apply_sync(*dialog);
                        } else {
                            self.sync = Some(*dialog);
                        }
                    }
                }
                Event::Walked { root, files } => {
                    self.finished();
                    let name = remote::file_name(&root).to_owned();
                    let base = remote::parent(&root);
                    let relative = |path: &str| {
                        path.strip_prefix(base.as_str())
                            .unwrap_or(path)
                            .trim_start_matches('/')
                            .to_owned()
                    };
                    match self.walks.remove(&root) {
                        None => {}
                        Some(Walk::Size) => {
                            let bytes: u64 = files.iter().map(|(_, size)| size).sum();
                            let text = tf!("Папка {name}: файлов {}, {}", "Folder {name}: files {}, {}",
                                files.len(),
                                size_label(bytes as usize)
                            );
                            self.push_log(text.clone(), false);
                            out.push(PanelEvent::Toast(text));
                        }
                        Some(Walk::Download(folder)) => {
                            if let Some(batch) = &mut self.batch {
                                batch.walking = batch.walking.saturating_sub(1);
                                for (path, size) in &files {
                                    batch.add(path.clone(), *size);
                                }
                            }
                            for (path, _) in files {
                                let Some(local) = crate::remote::sync::local_path(&folder, &relative(&path))
                                else {
                                    self.push_log(tf!("Пропущено небезопасное имя: {path}", "Skipped an unsafe name: {path}"), true);
                                    if let Some(batch) = &mut self.batch {
                                        batch.failed.insert(path.clone());
                                    }
                                    continue;
                                };
                                if let Some(dir) = local.parent() {
                                    let _ = std::fs::create_dir_all(dir);
                                }
                                self.save_to.insert(path.clone(), local);
                                self.send(Cmd::Download(path), tf!("Скачивание папки {name}…", "Downloading folder {name}…"));
                            }
                        }
                        Some(Walk::Relay(target, dir)) => {
                            for (path, _) in files {
                                self.relay.insert(
                                    path.clone(),
                                    (target, remote::join(&dir, &relative(&path))),
                                );
                                self.send(Cmd::Download(path), tf!("Передача папки {name}…", "Transferring folder {name}…"));
                            }
                        }
                    }
                }
                Event::Stat { path, attrs } => {
                    self.finished();
                    if let Some(dialog) = &mut self.attrs
                        && dialog.items.first().is_some_and(|(p, _)| *p == path)
                    {
                        dialog.loaded = true;
                        if let Some(mode) = attrs.perm {
                            dialog.mode = mode & 0o7777;
                            dialog.octal = format!("{:03o}", dialog.mode);
                        }
                        dialog.mtime = attrs.mtime.map(date_label).unwrap_or_default();
                        dialog.mtime_was = dialog.mtime.clone();
                        dialog.info = Some(attrs);
                    }
                }
                Event::Moved { from, to } | Event::Copied { from, to } => {
                    self.finished();
                    let dir = remote::parent(&to);
                    let old = remote::parent(&from);
                    self.tracked(from, to);
                    self.settle(&dir, None);
                    self.refresh_dir(&dir);
                    if old != dir {
                        self.refresh_dir(&old);
                    }
                    if dir != self.cwd && !self.children.contains_key(&dir) {
                        self.list(self.cwd.clone());
                    }
                }
                Event::FolderCreated(path) => {
                    self.finished();
                    let dir = remote::parent(&path);
                    if self.tree {
                        self.expanded.insert(path.clone());
                        self.refresh_dir(&dir);
                        self.load(path);
                    } else {
                        self.list(path);
                    }
                }
                Event::Changed(dir) => {
                    self.finished();
                    if dir != self.cwd && self.batch.as_ref().is_none_or(|b| b.finished.is_some()) {
                        self.push_log(tf!("Изменён каталог {dir}", "Folder changed {dir}"), false);
                    }
                    self.refresh_dir(&dir);
                    if dir != self.cwd && !self.children.contains_key(&dir) {
                        self.list(self.cwd.clone());
                    }
                }
                Event::WalkFailed { root, error } => {
                    self.finished();
                    let Some(walk) = self.walks.remove(&root) else {
                        continue;
                    };
                    let message = tf!("Не удалось прочитать папку {root}: {error}", "Could not read folder {root}: {error}");
                    self.push_log(message.clone(), true);
                    if matches!(walk, Walk::Download(_)) && let Some(batch) = &mut self.batch {
                        batch.walking = batch.walking.saturating_sub(1);
                        batch.folder_errors += 1;
                    } else {
                        out.push(PanelEvent::Toast(message));
                    }
                }
                Event::Error(e) => {
                    self.finished();
                    self.loading.clear();
                    out.push(PanelEvent::Toast(tf!("Ошибка сервера: {e}", "Server error: {e}")));
                }
                Event::Failed { path, error } => {
                    if let Some(batch) = &mut self.batch
                        && batch.cleanup.take().is_some()
                    {
                        batch.cleanup_failed = true;
                        self.push_log(tr!("Удаление пропущено. Повторите сравнение папок.").to_owned(), true);
                    }
                    self.new_files.remove(&path);
                    self.open_at.remove(&path);
                    self.finished();
                    self.push_log(tf!("Не удалось: {path}: {error}", "Failed: {path}: {error}"), true);
                    if let Some(batch) = &mut self.batch
                        && batch.sizes.contains_key(&path)
                    {
                        batch.failed.insert(path.clone());
                        self.settle(&path, Some(error));
                        continue;
                    }
                    out.push(PanelEvent::Toast(tf!("Не удалось передать {}: {error}", "Could not transfer {}: {error}",
                        remote::file_name(&path)
                    )));
                    self.settle(&path, Some(error));
                }
                Event::Closed(e) => {
                    self.disconnect();
                    out.push(PanelEvent::Toast(tf!("Соединение закрыто: {e}", "Connection closed: {e}")));
                }
            }
        }
        if dead && self.conn.is_some() {
            self.disconnect();
        }
        out
    }

    fn open_editor(&mut self) {
        let name = self.store.get::<Profile>(self.selected).map(|p| p.name.clone());
        remote::ask_editor(remote::Section::Hosts, name, false);
    }

    fn open_attrs(&mut self, items: Vec<(String, bool)>) {
        let Some((first, _)) = items.first().cloned() else {
            return;
        };
        let known = self
            .entries
            .iter()
            .chain(self.children.values().flatten())
            .find(|e| remote::join(&remote::parent(&first), &e.name) == first)
            .and_then(|e| e.perm)
            .unwrap_or(0o644);
        let has_dirs = items.iter().any(|(_, dir)| *dir);
        self.attrs = Some(AttrsDialog {
            items,
            loaded: false,
            info: None,
            mode: known,
            octal: format!("{known:03o}"),
            recursive: false,
            dirs: has_dirs,
            files: true,
            mtime: String::new(),
            mtime_was: String::new(),
        });
        self.send(Cmd::Stat(first), tr!("Чтение свойств…"));
    }

    fn paste(&mut self, dir: &str) {
        let Some((paths, copy)) = self.clip.clone() else {
            return;
        };
        self.undo_group();
        for from in paths {
            let name = remote::file_name(&from).to_owned();
            if from == dir || dir.starts_with(&format!("{from}/")) {
                self.notes.push(PanelEvent::Toast(tf!("Нельзя вставить «{name}» внутрь самой себя", "Cannot paste \"{name}\" into itself"
                )));
                continue;
            }
            if copy {
                let target = if remote::parent(&from) == dir {
                    let (stem, ext) = match name.rfind('.').filter(|&i| i > 0) {
                        Some(i) => (&name[..i], &name[i..]),
                        None => (name.as_str(), ""),
                    };
                    remote::join(dir, &tf!("{stem} (копия){ext}", "{stem} (copy){ext}"))
                } else {
                    remote::join(dir, &name)
                };
                self.track(&from, &target, true);
                self.send(Cmd::Copy(from, target), tr!("Копирование…"));
            } else if remote::parent(&from) != dir && !dir.starts_with(&format!("{from}/")) && from != dir {
                let to = remote::join(dir, &name);
                self.track(&from, &to, false);
                self.send(Cmd::Rename(from, to), tr!("Перемещение…"));
            }
        }
        if !copy {
            self.clip = None;
        }
    }

    fn clip_items(&mut self, ui: &mut Ui, chosen: &[String], dir: Option<&str>) {
        if !chosen.is_empty() {
            if ui.button(tr!("Вырезать")).clicked() {
                self.clip = Some((chosen.to_vec(), false));
            }
            if ui.button(tr!("Копировать")).clicked() {
                self.clip = Some((chosen.to_vec(), true));
            }
        }
        if let Some(dir) = dir
            && self.clip.is_some()
            && ui.button(tr!("Вставить")).clicked()
        {
            self.paste(dir);
        }
    }

    fn console_here(&mut self, dir: &str) {
        let Some(name) = self.conn.as_ref().map(|c| c.profile.clone()) else {
            return;
        };
        let Some(profile) = self.store.find::<Profile>(&name) else {
            return;
        };
        if profile.protocol != remote::Protocol::Sftp {
            self.notes.push(PanelEvent::Toast(
                tr!("Консоль доступна для SFTP-профилей (по SSH)").into(),
            ));
            return;
        }
        let mut term = remote::TermProfile::from_host(profile);
        if !dir.starts_with('/')||dir.chars().any(char::is_control){
            self.notes.push(PanelEvent::Toast(tr!("Проверьте папку на сервере").into()));
            return
        }
        term.startup = format!("cd {}", remote::quote(dir));
        self.notes.push(PanelEvent::Console(Box::new(term)));
    }

    fn menu_items(&mut self, ui: &mut Ui, dir: &str) {
        if ui.button(tr!("Новый файл…")).clicked() {
            self.prompt = Some(Prompt::NewFile(dir.to_owned(), String::new()));
            ui.close();
        }
        if ui.button(tr!("Новая папка…")).clicked() {
            self.prompt = Some(Prompt::NewFolder(dir.to_owned(), String::new()));
            ui.close();
        }
        if ui.button(tr!("Загрузить файлы с компьютера…")).clicked() {
            ui.close();
            if let Some(files) = crate::system::picker::files().pick_files() {
                self.upload_local_to(files, dir);
            }
        }
        if ui.button(tr!("Загрузить папку с компьютера…")).clicked() {
            ui.close();
            if let Some(folder) = crate::system::picker::files().pick_folder() {
                self.upload_local_to(vec![folder], dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connecting_does_not_queue_editor_writes() {
        let mut panel = RemotePanel::new(7);
        let (tx, commands) = std::sync::mpsc::channel();
        let (_, rx) = std::sync::mpsc::channel();
        let profile = Profile::new("fixture".into());
        panel.conn = Some(Connection {
            journal_host: remote::JournalHost::from(&profile),
            profile: profile.name,
            tx, rx, hangup: Default::default(),
        });
        let ctx = egui::Context::default();
        let save = |panel: &mut RemotePanel, expect| {
            panel.upload(&ctx, "fixture", "/index.php", vec![1], (1, 2), expect)
        };
        assert!(save(&mut panel, Some(9)).is_err());
        assert!(panel.queue.is_empty() && commands.try_recv().is_err());
        panel.connected = true;
        save(&mut panel, None).unwrap();
        assert!(matches!(commands.try_recv(), Ok(Cmd::Review { .. })));
        save(&mut panel, Some(9)).unwrap();
        assert!(matches!(commands.try_recv(), Ok(Cmd::Upload { expect: Some(9), .. })));
    }

    #[test]
    fn upload_dialog_stays_inside_the_editor_after_refocus() {
        use egui_kittest::{Harness, kittest::Queryable};
        for (width, dark) in [(320.0, true), (920.0, false)] {
            let pal = crate::theme::palette(dark, 0, &Default::default());
            let mut panel = RemotePanel::new(9);
            let batch = panel.batch();
            batch.uploads = true;
            batch.target = "/images/".repeat(12);
            batch.add("image.png".into(), 300);
            let mut h = Harness::builder().with_size(egui::vec2(width, 420.0))
                .build_ui(move |ui| panel.batch_window(ui.ctx(), &pal));
            h.run_steps(3);
            for focused in [false, true] {
                h.event(egui::Event::WindowFocused(focused));
                h.run_steps(3);
                let rect = h.get_by_label(tr!("Скрыть")).rect();
                assert!(rect.left() >= 0.0 && rect.right() <= width && rect.bottom() <= 420.0);
            }
        }
    }

    #[test]
    fn cancelled_mirror_keeps_local_extras_until_downloads_finish() {
        let root = std::env::temp_dir().join(format!("tror-cancel-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let extra = root.join("old.txt");
        std::fs::write(&extra, b"preserve").unwrap();
        let mut dialog = remote::sync::Dialog::new("/site".into(), root.clone(), String::new(), false);
        dialog.mode = remote::sync::Mode::Down;
        dialog.remove = true;
        dialog.local.insert("old.txt".into(), (8, None));
        dialog.remote.insert("new.txt".into(), (4, None));
        let mut panel = RemotePanel::new(9);
        panel.connected = true;
        panel.paused = true;
        panel.apply_sync(dialog);
        let before_cancel = extra.exists();
        panel.cancel_batch();
        panel.batch_tick();
        let after_cancel = std::fs::read(&extra);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(before_cancel);
        assert_eq!(after_cancel.unwrap(), b"preserve");
        assert!(panel.transfers.is_empty());
    }

    #[test]
    fn missing_upload_source_cancels_pending_server_deletions() {
        let mut panel = RemotePanel::new(9);
        let mut dialog = remote::sync::Dialog::new("/site".into(), std::env::temp_dir(), String::new(), false);
        dialog.mode = remote::sync::Mode::Up;
        dialog.remove = true;
        dialog.local.insert(format!("tror-not-here-{}", std::process::id()), (3, None));
        dialog.remote.insert("old.txt".into(), (4, None));
        panel.connected = true;
        panel.apply_sync(dialog);
        panel.batch_tick();
        let batch = panel.batch.as_ref().unwrap();
        assert_eq!(batch.failed.len(), 1);
        assert!(batch.finished.is_some() && batch.cleanup.is_none() && batch.cleaning.is_none());
        assert_eq!(panel.pending, 0);
    }

    #[test]
    fn mirror_without_transfers_is_still_cancelled_on_disconnect() {
        let mut panel = RemotePanel::new(9);
        let mut dialog = remote::sync::Dialog::new("/site".into(), PathBuf::new(), String::new(), false);
        dialog.mode = remote::sync::Mode::Up;
        dialog.remove = true;
        dialog.remote.insert("old.txt".into(), (4, None));
        panel.connected = true;
        panel.apply_sync(dialog);
        assert!(panel.batch.as_ref().unwrap().cleanup.is_some());
        panel.disconnect();
        panel.batch_tick();
        let batch = panel.batch.as_ref().unwrap();
        assert!(batch.lost && batch.finished.is_some() && batch.cleanup.is_none());
    }

    #[test]
    fn disconnect_discards_pending_sync() {
        let mut panel = RemotePanel::new(9);
        panel.sync = Some(remote::sync::Dialog::new("/site".into(), PathBuf::new(), String::new(), false));
        panel.disconnect();
        assert!(panel.sync.is_none());
    }

    fn wait(panel: &mut RemotePanel, mut done: impl FnMut(&RemotePanel) -> bool) {
        let start = std::time::Instant::now();
        while !done(panel) {
            assert!(start.elapsed().as_secs() < 20, "timeout");
            panel.poll();
            if panel.host_key.take().is_some()
                && let Some(conn) = &panel.conn
            {
                let _ = conn.tx.send(Cmd::TrustHost(true));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    #[ignore]
    fn live_transfer_queue_pauses_and_retries() {
        let ctx = egui::Context::default();
        let mut panel = RemotePanel::new(9);
        panel.store = Store::default();
        panel.store.profiles.push(Profile {
            name: "t".into(),
            protocol: remote::Protocol::Sftp,
            host: "127.0.0.1".into(),
            port: 2222,
            user: "sftpu".into(),
            password: "pw".into(),
            ..Profile::new("t".into())
        });
        panel.selected = 0;
        panel.connect(&ctx);
        wait(&mut panel, |p| p.connected && p.pending == 0);
        let out = std::env::temp_dir().join(format!("tror-queue-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        panel.paused = true;
        for name in ["a.txt", "b.txt", "locked.txt"] {
            let path = format!("/home/sftpu/www/q/{name}");
            panel.save_to.insert(path.clone(), out.join(name));
            panel.send(Cmd::Download(path), name.to_owned());
        }
        assert_eq!(panel.transfers.len(), 3);
        assert!(panel.running.is_none());
        std::thread::sleep(std::time::Duration::from_millis(300));
        panel.poll();
        assert!(!out.join("a.txt").exists());
        panel.paused = false;
        panel.pump();
        wait(&mut panel, |p| p.transfers.is_empty() && p.running.is_none());
        assert_eq!(std::fs::read_to_string(out.join("a.txt")).unwrap(), "aaa\n");
        assert_eq!(std::fs::read_to_string(out.join("b.txt")).unwrap(), "bbb\n");
        assert_eq!(panel.failed.len(), 1);
        assert!(panel.failed[0].path().ends_with("locked.txt"));
        assert!(!out.join("locked.txt").exists());
        std::process::Command::new("chmod")
            .args(["644", "/home/sftpu/www/q/locked.txt"])
            .status()
            .unwrap();
        panel.retry_failed();
        wait(&mut panel, |p| p.transfers.is_empty() && p.running.is_none());
        assert!(panel.failed.is_empty());
        assert_eq!(std::fs::read_to_string(out.join("locked.txt")).unwrap(), "lll\n");
        std::fs::remove_dir_all(out).ok();
    }

    #[test]
    #[ignore]
    fn live_parallel_transfers_use_extra_connections() {
        let ctx = egui::Context::default();
        let mut panel = RemotePanel::new(7);
        panel.store = Store::default();
        let mut profile = Profile {
            name: "t".into(),
            protocol: remote::Protocol::Sftp,
            host: "127.0.0.1".into(),
            port: 2222,
            user: "sftpu".into(),
            password: "pw".into(),
            ..Profile::new("t".into())
        };
        profile.tune.max_conn = 3;
        panel.store.profiles.push(profile);
        panel.selected = 0;
        panel.connect(&ctx);
        wait(&mut panel, |p| p.connected && p.pending == 0);
        let out = std::env::temp_dir().join(format!("tror-lanes-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        for i in 1..=6 {
            let path = format!("/home/sftpu/www/q/p{i}.txt");
            panel.save_to.insert(path.clone(), out.join(format!("p{i}.txt")));
            panel.send(Cmd::Download(path), format!("p{i}"));
        }
        assert_eq!(panel.lanes.len(), 2);
        let mut busy_lanes = 0;
        wait(&mut panel, |p| {
            busy_lanes = busy_lanes.max(p.lanes.iter().filter(|l| l.busy()).count());
            p.transfers.is_empty() && p.running.is_none() && p.lanes.iter().all(|l| !l.busy())
        });
        assert!(busy_lanes > 0);
        for i in 1..=6 {
            let text = std::fs::read_to_string(out.join(format!("p{i}.txt"))).unwrap();
            assert!(text.starts_with(&format!("p{i}\n")) && text.len() > 1_000_000);
        }
        assert!(panel.failed.is_empty());
        std::fs::remove_dir_all(out).ok();
    }

    #[test]
    #[ignore]
    fn live_drag_out_downloads_only_when_asked() {
        let ctx = egui::Context::default();
        let mut panel = RemotePanel::new(8);
        panel.store = Store::default();
        panel.store.profiles.push(Profile {
            name: "t".into(),
            protocol: remote::Protocol::Sftp,
            host: "127.0.0.1".into(),
            port: 2222,
            user: "sftpu".into(),
            password: "pw".into(),
            ..Profile::new("t".into())
        });
        panel.selected = 0;
        panel.connect(&ctx);
        wait(&mut panel, |p| p.connected && p.pending == 0);
        let item = vec![("/home/sftpu/www/q/a.txt".to_owned(), false)];
        panel.prepare_drag_out(item.clone()).unwrap();
        for _ in 0..10 {
            panel.feed_promise();
            panel.poll();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert!(panel.transfers.is_empty() && panel.running.is_none());
        assert!(panel.batch.is_none());
        panel.abandon_drag_out();
        assert!(panel.out_drag.is_none());
        let promise = panel.prepare_drag_out(item).unwrap();
        promise.ask();
        let tops = panel.out_drag.clone().unwrap().1;
        let start = std::time::Instant::now();
        while panel.promise.is_some() {
            assert!(start.elapsed().as_secs() < 20, "timeout");
            panel.feed_promise();
            panel.poll();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_to_string(&tops[0]).unwrap(), "aaa\n");
    }
}
