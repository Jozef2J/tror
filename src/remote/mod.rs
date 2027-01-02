pub mod panel;
pub mod sync;
pub mod archive;
pub mod import;
pub mod ppk;
pub mod vault;

mod backend;
mod database;
pub mod findfiles;
pub mod masked;
mod search;
mod ssh;
mod store;

use backend::*;
pub use search::*;
pub use ssh::*;
pub use database::{DbKind, DbProfile};
pub use store::*;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::system::trace;

static TIMEOUT: AtomicU64 = AtomicU64::new(12);
static RECONNECT: AtomicBool = AtomicBool::new(true);
static BACKUPS: AtomicUsize = AtomicUsize::new(10);
static MODES: std::sync::Mutex<(Option<u32>, Option<u32>)> = std::sync::Mutex::new((None, None));

pub fn set_options(timeout: u32, reconnect: bool, backups: u32, file_mode: &str, dir_mode: &str) {
    TIMEOUT.store(timeout.clamp(3, 120) as u64, Ordering::Relaxed);
    RECONNECT.store(reconnect, Ordering::Relaxed);
    BACKUPS.store(backups as usize, Ordering::Relaxed);
    let parse = |text: &str| u32::from_str_radix(text.trim(), 8).ok().filter(|m| *m <= 0o7777);
    if let Ok(mut modes) = MODES.lock() {
        *modes = (parse(file_mode), parse(dir_mode));
    }
}

pub(crate) fn connect_timeout() -> Duration {
    Duration::from_secs(TIMEOUT.load(Ordering::Relaxed))
}

fn new_mode(dir: bool) -> Option<u32> {
    MODES.lock().ok().and_then(|m| if dir { m.1 } else { m.0 })
}
const IO_TIMEOUT_MS: u32 = 20_000;
const KEEPALIVE: Duration = Duration::from_secs(25);

pub fn backups_enabled() -> bool {
    BACKUPS.load(Ordering::Relaxed) != 0
}

pub fn backups_dir() -> Option<PathBuf> {
    eframe::storage_dir("Tror").map(|dir| dir.join("backups"))
}

const STAMP: &str = "%Y%m%d-%H%M%S%.9f";
pub const HISTORY_LIMIT: usize = 1024 * 1024;

#[derive(Clone)]
pub struct Backup {
    path: PathBuf,
    time: chrono::NaiveDateTime,
    pub size: usize,
    pub legacy: bool,
}

fn backup_directory(root: &Path, dir: &Path, create: bool) -> Result<bool, String> {
    let relative = dir.strip_prefix(root).map_err(|_| tr!("небезопасное имя файла"))?;
    let mut at = root.to_path_buf();
    if create {
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    }
    for part in std::iter::once(std::ffi::OsStr::new("")).chain(relative.iter()) {
        if !part.is_empty() {
            at.push(part);
        }
        match at.symlink_metadata() {
            Ok(m) if m.is_dir() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(false);
                }
                if let Err(e) = std::fs::create_dir(&at)
                    && (e.kind() != std::io::ErrorKind::AlreadyExists || !at.symlink_metadata().is_ok_and(|m| m.is_dir()))
                {
                    return Err(e.to_string());
                }
            }
            _ => return Err(tr!("небезопасное имя файла").into()),
        }
    }
    Ok(true)
}

impl JournalHost {
    fn folder(&self, local: bool, legacy: bool) -> Result<String, String> {
        use sha2::{Digest, Sha256};
        let name: String = self.name.chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '.' { c } else { '_' })
            .collect();
        if matches!(name.as_str(), "." | ".." | "") {
            return Err(tr!("небезопасное имя файла").into());
        }
        if legacy {
            return Ok(name);
        }
        let mut digest = Sha256::new();
        for field in [&self.name, &self.host, &self.user] {
            digest.update((field.len() as u64).to_le_bytes());
            digest.update(field.as_bytes());
        }
        digest.update(self.port.to_le_bytes());
        digest.update([self.protocol as u8, local as u8]);
        let key: String = digest.finalize().iter().take(12).map(|b| format!("{b:02x}")).collect();
        Ok(format!("{}~{key}", name.chars().take(36).collect::<String>()))
    }

    pub fn backups(&self, path: &str) -> Result<Vec<Backup>, String> {
        let root = backups_dir().ok_or(tr!("нет папки данных программы"))?;
        let mut copies = Vec::new();
        for legacy in [false, true] {
            let folder = self.folder(false, legacy)?;
            let relative = path.trim_start_matches('/');
            if legacy && (folder.contains('_') || relative.starts_with("sync-local/")) {
                continue;
            }
            let file = sync::local_path(&root.join(folder), relative).ok_or(tr!("небезопасное имя файла"))?;
            let dir = file.parent().ok_or(tr!("нет каталога"))?;
            if !backup_directory(&root, dir, false)? {
                continue;
            }
            let name = file_name(path);
            for item in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
                let item = item.map_err(|e| e.to_string())?;
                let filename = item.file_name();
                let Some((base, stamp)) = filename.to_str().and_then(|n| n.rsplit_once('~')) else { continue };
                if base != name {
                    continue;
                }
                let Ok(time) = chrono::NaiveDateTime::parse_from_str(stamp, STAMP)
                    .or_else(|_| chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S"))
                else { continue };
                let Ok(meta) = item.metadata() else { continue };
                if meta.is_file() {
                    copies.push(Backup { path: item.path(), size: meta.len() as usize, time, legacy });
                    if copies.len() > 200 {
                        copies.sort_by_key(|c| std::cmp::Reverse(c.time));
                        copies.truncate(100);
                    }
                }
            }
        }
        copies.sort_by_key(|c| std::cmp::Reverse(c.time));
        copies.truncate(100);
        Ok(copies)
    }
}

impl Backup {
    pub fn label(&self) -> String {
        self.time.format("%d.%m.%Y · %H:%M:%S%.3f").to_string()
    }

    pub fn text(&self) -> Result<String, String> {
        let root = backups_dir().ok_or(tr!("нет папки данных программы"))?;
        let dir = self.path.parent().ok_or(tr!("нет каталога"))?;
        if !backup_directory(&root, dir, false)? || !self.path.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() == self.size as u64) {
            return Err(tr!("Копия недоступна. Обновите список.").into());
        }
        let mut data = Vec::new();
        let limit = HISTORY_LIMIT as u64 + 1;
        std::fs::File::open(&self.path).map_err(|e| e.to_string())?.take(limit)
            .read_to_end(&mut data).map_err(|e| e.to_string())?;
        if data.len() > HISTORY_LIMIT {
            return Err(tr!("Для восстановления в редакторе откройте файл и копию до 1 МБ.").into());
        }
        if data.len() != self.size {
            return Err(tr!("Копия недоступна. Обновите список.").into());
        }
        if data.starts_with(&[0x1f, 0x8b]) {
            let mut plain = Vec::new();
            flate2::read::MultiGzDecoder::new(data.as_slice()).take(limit)
                .read_to_end(&mut plain).map_err(|e| e.to_string())?;
            if plain.len() > HISTORY_LIMIT {
                return Err(tr!("Для восстановления в редакторе откройте файл и копию до 1 МБ.").into());
            }
            data = plain;
        }
        let decoded = crate::text::document::decode(data, None)?;
        Ok(decoded.text)
    }
}

pub fn backup(profile: &Profile, path: &str, data: &[u8], local: bool) -> Result<PathBuf, String> {
    let root = backups_dir().ok_or(tr!("нет папки данных программы"))?;
    let host = JournalHost::from(profile).folder(local, false)?;
    let file = sync::local_path(&root.join(host), path.trim_start_matches('/'))
        .ok_or(tr!("небезопасное имя файла"))?;
    let dir = file.parent().ok_or(tr!("нет каталога"))?.to_path_buf();
    backup_directory(&root, &dir, true)?;
    let name = file_name(path);
    let stamp = chrono::Local::now().format(STAMP);
    let target = dir.join(format!("{name}~{stamp}"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&target).map_err(|e| e.to_string())?;
    if let Err(e) = file.write_all(data).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&target);
        return Err(e.to_string());
    }
    drop(file);
    let mut old: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().rsplit_once('~').is_some_and(|(base, stamp)| {
            base == name && chrono::NaiveDateTime::parse_from_str(stamp, STAMP).is_ok()
        }))
        .map(|e| e.path())
        .collect();
    old.retain(|p| *p != target);
    old.sort();
    let extra = old.len().saturating_sub(BACKUPS.load(Ordering::Relaxed).saturating_sub(1));
    for path in &old[..extra] {
        let _ = std::fs::remove_file(path);
    }
    Ok(target)
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub link: bool,
    pub unresolved: bool,
    pub link_target: Option<String>,
    pub size: u64,
    pub mtime: Option<u64>,
    pub perm: Option<u32>,
    pub owner: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Attrs {
    pub perm: Option<u32>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub size: Option<u64>,
    pub mtime: Option<u64>,
    pub atime: Option<u64>,
    pub is_dir: bool,
}

pub struct EditorTransfer {
    path: String,
    doc: Option<u64>,
    started: std::time::Instant,
    cancelled: AtomicBool,
    done: AtomicU64,
    total: AtomicU64,
}

impl EditorTransfer {
    fn new(path: String, doc: Option<u64>) -> Self {
        Self {
            path, doc, started: std::time::Instant::now(),
            cancelled: AtomicBool::new(false),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
        }
    }

    fn opening(&self) -> bool {
        self.doc.is_none() && !self.cancelled.load(Ordering::Relaxed)
    }

    fn run(
        self: &Arc<Self>,
        backend: &mut Backend,
        profile: &Profile,
        inner: &Cmd,
        progress: &dyn Fn(u64, u64),
        alive: &dyn Fn(),
    ) -> Result<(Event, String), String> {
        let update = |done, total| {
            self.total.store(total, Ordering::Relaxed);
            self.done.store(done, Ordering::Relaxed);
            progress(done, total);
        };
        if let Cmd::Download(path) = inner {
            let data = backend.read_editor(path, &update, usize::MAX, &self.cancelled)?;
            let summary = format!("{} bytes read", data.len());
            Ok((Event::EditorRead { transfer: self.clone(), data }, summary))
        } else {
            execute(backend, profile, inner, &update, alive)
        }
    }

    pub fn status(&self) -> (&str, u64, u64, f32) {
        let done = self.done.load(Ordering::Relaxed);
        let seconds = self.started.elapsed().as_secs_f32();
        (file_name(&self.path), done, self.total.load(Ordering::Relaxed), seconds)
    }

    pub fn saving(&self, id: u64) -> bool {
        self.doc == Some(id)
    }

    pub fn cancel_open(&self) {
        if self.doc.is_none() {
            self.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl Cmd {
    fn operation(&self) -> &Self {
        match self {
            Self::Editor(_, cmd) => cmd,
            _ => self,
        }
    }

    fn retry_after_disconnect(&self) -> bool {
        matches!(self.operation(), Self::List(_) | Self::ListLink { .. } | Self::Download(_) | Self::Draft(..) | Self::Stat(_) | Self::Walk(_) | Self::Sync { .. } | Self::Review { .. })
    }
}

#[derive(Clone)]
pub enum Cmd {
    Editor(Arc<EditorTransfer>, Box<Cmd>),
    TrustHost(bool),
    List(String),
    ListLink { path: String, target: Option<String>, direct: bool, expand: bool },
    Download(String),
    Draft(String, Sender<Result<Vec<u8>, String>>),
    Review { path: String, doc: (u64, u64) },
    Upload {
        path: String,
        data: Vec<u8>,
        doc: Option<(u64, u64)>,
        expect: Option<u64>,
    },
    Mkdir(String),
    Rename(String, String),
    Copy(String, String),
    Archive {
        dir: String,
        names: Vec<String>,
        zip: bool,
    },
    Delete {
        path: String,
        dir: bool,
    },
    Walk(String),
    Sync { dialog: Box<sync::Dialog>, verify: bool },
    CleanSync { dialog: Box<sync::Dialog>, cancelled: Arc<AtomicBool> },
    Stat(String),
    Chmod {
        path: String,
        mode: u32,
        recursive: bool,
        dirs: bool,
        files: bool,
    },
    Touch {
        path: String,
        mtime: u64,
    },
    Extract {
        path: String,
        dest: Option<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct JournalHost {
    pub name: String,
    pub host: String,
    port: u16,
    user: String,
    protocol: Protocol,
}

impl From<&Profile> for JournalHost {
    fn from(p: &Profile) -> Self {
        Self {
            name: p.name.clone(),
            host: p.host.trim().to_ascii_lowercase(),
            port: p.port,
            user: p.user.clone(),
            protocol: p.protocol,
        }
    }
}

pub struct SavedChange {
    pub host: JournalHost,
    pub before: Option<u64>,
    pub after: u64,
}

pub enum Event {
    EditorRead { transfer: Arc<EditorTransfer>, data: Vec<u8> },
    HostKey {
        fingerprint: String,
        changed: bool,
    },
    Connected {
        home: String,
        fingerprint: Option<String>,
    },
    ListingFailed { path: String, error: String },
    Listing {
        path: String,
        via: Option<String>,
        entries: Vec<Entry>,
    },
    Downloaded {
        path: String,
        data: Vec<u8>,
    },
    Uploaded {
        path: String,
        doc: Option<(u64, u64)>,
        change: Option<Box<SavedChange>>,
    },
    Conflict {
        path: String,
        doc: (u64, u64),
        server: Vec<u8>,
    },
    Changed(String),
    FolderCreated(String),
    Moved {
        from: String,
        to: String,
    },
    Copied {
        from: String,
        to: String,
    },
    NoTimes(String),
    Touched(String),
    SyncCleaned { root: String, removed: usize, error: Option<String> },
    Progress {
        done: u64,
        total: u64,
    },
    Scanned { dialog: Box<sync::Dialog>, verified: bool },
    WalkFailed { root: String, error: String },
    Walked {
        root: String,
        files: Vec<(String, u64)>,
    },
    Stat {
        path: String,
        attrs: Attrs,
    },
    Log(String, bool),
    Error(String),
    Failed {
        path: String,
        error: String,
    },
    Closed(String),
}

pub struct Connection {
    paths: FtpPaths,
    journal_host: JournalHost,
    pub profile: String,
    pub tx: Sender<Cmd>,
    pub rx: Receiver<Event>,
    hangup: Arc<AtomicBool>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.hangup.store(true, Ordering::Relaxed);
    }
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

pub fn parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => trimmed[..i].into(),
    }
}

pub fn file_name(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        (!a.is_dir, a.name.to_lowercase()).cmp(&(!b.is_dir, b.name.to_lowercase()))
    });
}

fn describe(cmd: &Cmd) -> String {
    match cmd {
        Cmd::TrustHost(_) => String::new(),
        Cmd::List(path) | Cmd::ListLink { path, .. } => format!("[SFTP] opendir/readdir {path}"),
        Cmd::Review { path, .. } => format!("[SFTP] read {path} before saving recovered edits"),
        Cmd::Editor(_, inner) => describe(inner),
        Cmd::Download(path) | Cmd::Draft(path, _) => format!("[SFTP] open (read) {path}"),
        Cmd::Upload { path, data, .. } => {
            format!(
                "[SFTP] open (write, create, trunc) {path}, {} bytes",
                data.len()
            )
        }
        Cmd::Mkdir(path) => format!("[SFTP] mkdir {path}"),
        Cmd::Rename(from, to) => format!("[SFTP] rename {from} -> {to}"),
        Cmd::CleanSync { dialog, .. } => format!("[SFTP] verify sync {}", dialog.remote_root),
        Cmd::Sync { dialog, .. } => format!("[SFTP] compare {}", dialog.remote_root),
        Cmd::Walk(path) => format!("[SFTP] readdir (recursive) {path}"),
        Cmd::Delete { path, dir: true } => format!("[SFTP] rmdir (recursive) {path}"),
        Cmd::Delete { path, .. } => format!("[SFTP] unlink {path}"),
        Cmd::Stat(path) => format!("[SFTP] stat {path}"),
        Cmd::Chmod {
            path,
            mode,
            recursive,
            ..
        } => format!(
            "[SFTP] setstat {path} mode {mode:o}{}",
            if *recursive { " (recursive)" } else { "" }
        ),
        Cmd::Touch { path, mtime } => format!("[SFTP] setstat {path} mtime {mtime}"),
        Cmd::Copy(from, to) => format!("[SSH] exec: cp -a {} {}", quote(from), quote(to)),
        Cmd::Archive { dir, names, zip } => format!(
            "[SSH] exec: {}",
            crate::remote::archive::remote_command(dir, names, *zip)
        ),
        Cmd::Extract { path, dest } => format!(
            "[SSH] exec: {}",
            extract_command(path, dest.as_deref()).unwrap_or_default()
        ),
    }
}

const ALREADY_SAVED: &str = "already on server";

fn execute(
    backend: &mut Backend,
    profile: &Profile,
    cmd: &Cmd,
    progress: &dyn Fn(u64, u64),
    alive: &dyn Fn(),
) -> Result<(Event, String), String> {
    Ok(match cmd {
        Cmd::Editor(transfer, inner) => {
            return transfer.run(backend, profile, inner, progress, alive);
        }
        Cmd::TrustHost(_) => (Event::Log(String::new(), false), String::new()),
        Cmd::List(path) | Cmd::ListLink { path, .. } => {
            let (dir, entries) = if let Cmd::ListLink { target, direct, expand, .. } = cmd {
                backend.list_link(path, target.as_deref(), *direct, *expand, alive)?
            } else {
                (path.clone(), backend.browse(path, alive)?)
            };
            let summary = format!("{} entries", entries.len());
            let via = (dir != *path).then(|| path.clone());
            (Event::Listing { path: dir, via, entries }, summary)
        }
        Cmd::Review { path, doc } => (
            Event::Conflict {
                path: path.clone(),
                doc: *doc,
                server: backend.download(path, progress)?,
            },
            "recovered document, awaiting comparison".into(),
        ),
        Cmd::Download(path) | Cmd::Draft(path, _) => {
            let data = if matches!(cmd, Cmd::Draft(..)) {
                backend.download_limited(path, &|_, _| alive(), 32 * 1024 * 1024)?
            } else {
                backend.download(path, progress)?
            };
            let summary = format!("{} bytes read", data.len());
            (
                Event::Downloaded {
                    path: path.clone(),
                    data,
                },
                summary,
            )
        }
        Cmd::Upload {
            path,
            data,
            doc,
            expect,
        } => {
            let mut original = *expect;
            let mut unchanged = false;
            if doc.is_some() && (expect.is_some() || backend.stat(path).is_ok()) {
                trace::client(format!("[SFTP] read {path} (server copy before saving)"));
                let server = backend.download(path, &|_, _| alive())?;
                unchanged = server == *data;
                if !unchanged && let (Some(expect), Some(doc)) = (expect, doc)
                    && crate::text::document::content_hash(&server) != *expect
                {
                    return Ok((
                        Event::Conflict {
                            path: path.clone(),
                            doc: *doc,
                            server,
                        },
                        "changed on server, not written".into(),
                    ));
                }
                if original.is_none() {
                    original = Some(crate::text::document::content_hash(&server));
                }
                if !unchanged && backups_enabled() {
                    backup(profile, path, &server, false).map_err(|e| {
                        tf!("Не удалось сохранить копию {path}: {e}", "Could not back up {path}: {e}")
                    })?;
                }
            }
            if doc.is_some() && !unchanged {
                trace::client(format!("[SFTP] write {path}"));
            }
            let fresh = doc.is_none() && new_mode(false).is_some() && backend.stat(path).is_err();
            if !unchanged && doc.is_some() {
                backend.write(path, data, progress)?;
            } else if !unchanged {
                backend.upload(path, data, progress)?;
            }
            if let Some(mode) = new_mode(false).filter(|_| fresh) {
                let _ = backend.chmod_one(path, mode);
            }
            (
                Event::Uploaded {
                    path: path.clone(),
                    doc: *doc,
                    change: doc.map(|_| Box::new(SavedChange {
                        host: JournalHost::from(profile),
                        before: original,
                        after: crate::text::document::content_hash(data),
                    })),
                },
                if unchanged { ALREADY_SAVED } else { "written" }.into(),
            )
        }
        Cmd::Mkdir(path) => {
            backend.mkdir(path)?;
            if let Some(mode) = new_mode(true) {
                let _ = backend.chmod_one(path, mode);
            }
            (Event::FolderCreated(path.clone()), "ok".into())
        }
        Cmd::Rename(from, to) => {
            backend.rename(from, to)?;
            (
                Event::Moved {
                    from: from.clone(),
                    to: to.clone(),
                },
                "ok".into(),
            )
        }
        Cmd::Sync { dialog, verify } => {
            let snapshot = dialog.scan(*verify, profile.tune.hide_dotfiles, |dir| backend.list_entries(dir, true, alive))?;
            let summary = format!("{} local, {} remote", snapshot.local.len(), snapshot.remote.len());
            (Event::Scanned { dialog: Box::new(snapshot), verified: *verify }, summary)
        }
        Cmd::CleanSync { dialog, cancelled } => {
            let mut removed = 0;
            let error = dialog.clean(backend, profile, cancelled, progress, &mut removed).err();
            let summary = format!("{removed} removed, complete: {}", error.is_none());
            (Event::SyncCleaned { root: dialog.remote_root.clone(), removed, error }, summary)
        }
        Cmd::Walk(root) => {
            let mut files = Vec::new();
            backend.walk(root, &mut files, alive)?;
            let summary = format!("{} files", files.len());
            (
                Event::Walked {
                    root: root.clone(),
                    files,
                },
                summary,
            )
        }
        Cmd::Delete { path, dir } => {
            let mut removed = 0;
            backend.delete_tree(path, *dir, &mut removed)?;
            (Event::Changed(parent(path)), format!("{removed} removed"))
        }
        Cmd::Stat(path) => {
            let attrs = backend.stat(path)?;
            (
                Event::Stat {
                    path: path.clone(),
                    attrs,
                },
                "ok".into(),
            )
        }
        Cmd::Chmod {
            path,
            mode,
            recursive,
            dirs,
            files,
        } => {
            let mut changed = 0;
            backend.chmod(path, *mode, *recursive, *dirs, *files, &mut changed)?;
            (Event::Changed(parent(path)), format!("{changed} changed"))
        }
        Cmd::Touch { path, mtime } => match backend.touch(path, *mtime) {
            Ok(()) => (Event::Touched(path.clone()), "ok".into()),
            Err(e) if matches!(backend, Backend::Ftp(..)) => (Event::NoTimes(path.clone()), format!("MFMT: {e}")),
            Err(e) => return Err(e),
        },
        Cmd::Archive { dir, names, zip } => {
            backend.exec(&crate::remote::archive::remote_command(dir, names, *zip), tr!("архивирование"))?;
            (Event::Changed(dir.clone()), "archived".into())
        }
        Cmd::Copy(from, to) => {
            backend.exec(&format!("cp -a -- {} {}", quote(from), quote(to)), tr!("копирование на сервере"))?;
            (
                Event::Copied {
                    from: from.clone(),
                    to: to.clone(),
                },
                "copied".into(),
            )
        }
        Cmd::Extract { path, dest } => {
            backend.extract(path, dest.as_deref())?;
            (Event::Changed(parent(path)), "extracted".into())
        }
    })
}

const ARCHIVES: [(&str, &str); 13] = [
    (".tar.gz", "tar -xzf {f}"),
    (".tgz", "tar -xzf {f}"),
    (".tar.bz2", "tar -xjf {f}"),
    (".tbz2", "tar -xjf {f}"),
    (".tar.xz", "tar -xJf {f}"),
    (".txz", "tar -xJf {f}"),
    (".tar", "tar -xf {f}"),
    (
        ".zip",
        "if command -v unzip >/dev/null 2>&1; then unzip -oq {f}; elif command -v python3 >/dev/null 2>&1; then python3 -m zipfile -e {f} .; else bsdtar -xf {f}; fi",
    ),
    (".gz", "gzip -dc {f} > {o}"),
    (".bz2", "bzip2 -dc {f} > {o}"),
    (".xz", "xz -dc {f} > {o}"),
    (".7z", "7z x -y {f}"),
    (".rar", "unrar x -o+ {f}"),
];

pub fn is_archive(path: &str) -> bool {
    let lower = path.to_lowercase();
    ARCHIVES.iter().any(|(ext, _)| lower.ends_with(ext))
}

pub fn archive_stem(path: &str) -> Option<&str> {
    let lower = path.to_lowercase();
    let (ext, _) = ARCHIVES.iter().find(|(ext, _)| lower.ends_with(ext))?;
    let name = file_name(path);
    name.get(..name.len().checked_sub(ext.len())?)
}

pub fn extract_command(path: &str, dest: Option<&str>) -> Option<String> {
    let lower = path.to_lowercase();
    let (_, template) = ARCHIVES.iter().find(|(ext, _)| lower.ends_with(ext))?;
    let out = archive_stem(path)?;
    let Some(dest) = dest else {
        let run = template
            .replace("{f}", &quote(file_name(path)))
            .replace("{o}", &quote(out));
        return Some(format!("cd {} && {run}", quote(&parent(path))));
    };
    let run = template
        .replace("{f}", &quote(path))
        .replace("{o}", &quote(out));
    let dest = quote(dest);
    Some(format!("mkdir -p {dest} && cd {dest} && {run}"))
}

const STALL: Duration = Duration::from_secs(40);
const GRACE: Duration = Duration::from_secs(10);

type Escape = Box<dyn Fn() + Send>;

struct Watchdog {
    limit: Duration,
    grace: Duration,
    socket: Arc<std::sync::Mutex<Option<TcpStream>>>,
    since: Arc<std::sync::Mutex<Option<std::time::Instant>>>,
    fired: Arc<AtomicBool>,
    gone: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    hangup: Arc<AtomicBool>,
    escape: std::sync::Mutex<Option<Escape>>,
}

impl Watchdog {
    fn new(limit: Duration, grace: Duration, hangup: Arc<AtomicBool>, escape: Escape) -> Self {
        Watchdog {
            limit,
            grace,
            hangup,
            escape: std::sync::Mutex::new(Some(escape)),
            socket: Default::default(),
            since: Default::default(),
            fired: Default::default(),
            gone: Default::default(),
            stop: Default::default(),
        }
    }

    fn watch(&self, socket: Option<TcpStream>, tag: &'static str) {
        if let Ok(mut slot) = self.socket.lock() {
            *slot = socket;
        }
        let Some(escape) = self.escape.lock().ok().and_then(|mut escape| escape.take()) else {
            return;
        };
        let (limit, grace) = (self.limit, self.grace);
        let (socket, since, fired, gone, stop, hangup) = (
            self.socket.clone(),
            self.since.clone(),
            self.fired.clone(),
            self.gone.clone(),
            self.stop.clone(),
            self.hangup.clone(),
        );
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) && !gone.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
                let Some(waited) = since.lock().ok().and_then(|busy| busy.map(|t| t.elapsed())) else {
                    continue;
                };
                if hangup.load(Ordering::Relaxed) {
                    if let Some(socket) = socket.lock().ok().as_deref().and_then(Option::as_ref) {
                        let _ = socket.shutdown(std::net::Shutdown::Both);
                    }
                    return;
                }
                if waited > limit && !fired.swap(true, Ordering::Relaxed) {
                    if let Some(socket) = socket.lock().ok().as_deref().and_then(Option::as_ref) {
                        let _ = socket.shutdown(std::net::Shutdown::Both);
                    }
                    trace::line(
                        tf!(
                            "{tag} сервер не отвечает {} с — соединение закрыто",
                            "{tag} the server has not answered for {} s, connection closed",
                            limit.as_secs()
                        ),
                        true,
                    );
                } else if waited > limit + grace {
                    gone.store(true, Ordering::Relaxed);
                    escape();
                }
            }
        });
    }

    fn alive(&self) {
        if let Ok(mut busy) = self.since.lock()
            && busy.is_some()
            && !self.fired.load(Ordering::Relaxed)
        {
            *busy = Some(std::time::Instant::now());
        }
    }

    fn guard<T>(&self, work: impl FnOnce() -> T) -> T {
        self.fired.store(false, Ordering::Relaxed);
        if let Ok(mut busy) = self.since.lock() {
            *busy = Some(std::time::Instant::now());
        }
        let out = work();
        if let Ok(mut busy) = self.since.lock() {
            *busy = None;
        }
        out
    }

    fn fired(&self) -> bool {
        self.fired.load(Ordering::Relaxed)
    }

    fn gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn timed_out(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    ["timed out", "session(-9)", "timeout", "os error 11)", "os error 35)", "os error 10060)"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn after_reconnect(
    pending: &mut std::collections::VecDeque<Cmd>,
    cmds: &Receiver<Cmd>,
    send: &impl Fn(Event),
) {
    pending.extend(cmds.try_iter());
    pending.retain(|cmd| {
        if let Cmd::Upload { path, doc: Some(_), .. } = cmd.operation() {
            send(Event::Failed {
                path: path.clone(),
                error: tr!("После подключения повторите сохранение.").into(),
            });
            false
        } else {
            true
        }
    });
}

fn idle_interval(profile: &Profile) -> Duration {
    match profile.tune.keepalive {
        0 if profile.protocol == Protocol::Sftp => KEEPALIVE,
        0 => Duration::from_secs(60),
        secs => Duration::from_secs(secs.clamp(5, 3600) as u64),
    }
}

fn serve(
    profile: Profile,
    known: Option<String>,
    cmds: Receiver<Cmd>,
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    hangup: Arc<AtomicBool>,
    paths: FtpPaths,
) {
    let idle = idle_interval(&profile);
    let send = |event: Event| {
        let _ = events.send(event);
        wake();
    };
    let log = |text: String, error: bool| {
        trace::line(text, error);
        wake();
    };
    let watch = Watchdog::new(STALL, GRACE, hangup.clone(), {
        let (events, wake) = (events.clone(), wake.clone());
        Box::new(move || {
            let _ = events.send(Event::Closed(tr!("сервер не отвечает").into()));
            wake();
        })
    });
    let last = std::cell::Cell::new(std::time::Instant::now());
    let progress = |done: u64, total: u64| {
        watch.alive();
        if done >= total || last.get().elapsed() > Duration::from_millis(60) {
            last.set(std::time::Instant::now());
            send(Event::Progress { done, total });
        }
    };
    let sftp = profile.protocol == Protocol::Sftp;
    let tag = match profile.protocol {
        Protocol::Sftp => "[SFTP]",
        Protocol::Ftp => "[FTP]",
        Protocol::Ftps | Protocol::FtpsImplicit => "[FTPS]",
    };
    let mut known = known;
    let open = |known: Option<&str>| match profile.protocol {
        Protocol::Sftp => connect_sftp(&profile, known, &events, &cmds, &*wake),
        _ => connect_ftp(&profile).map(|(mut b, home)| {
            if let Backend::Ftp(_, links) = &mut b {
                *links = paths.clone();
            }
            (b, home, None)
        }),
    };
    log(
        format!(
            "{tag} connecting to {} as {}",
            profile.address(),
            profile.user.trim()
        ),
        false,
    );
    let (mut backend, home, fingerprint) = match open(known.as_deref()) {
        Ok(ok) => ok,
        Err(e) => {
            log(format!("{tag} connection failed: {e}"), true);
            send(Event::Closed(e));
            return;
        }
    };
    if fingerprint.is_some() {
        known = fingerprint.clone();
    }
    if hangup.load(Ordering::Relaxed) {
        backend.close();
        log(format!("{tag} disconnected"), false);
        return;
    }
    watch.watch(backend.socket(), tag);
    log(format!("{tag} connected, home directory {home}"), false);
    let start = profile.directory.trim();
    send(Event::Connected {
        home: if start.is_empty() {
            home
        } else {
            start.to_owned()
        },
        fingerprint,
    });
    let mut pending = std::collections::VecDeque::new();
    let mut alive = true;
    loop {
        if watch.gone() {
            return;
        }
        let cmd = match pending.pop_front().map_or_else(|| cmds.recv_timeout(idle), Ok) {
            Ok(cmd) => cmd,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if alive && watch.guard(|| backend.ping()).is_err() {
                    alive = false;
                    backend.abandon();
                    log(format!("{tag} idle connection closed by server"), false);
                }
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if matches!(cmd, Cmd::TrustHost(_)) {
            continue;
        }
        let quiet = matches!(cmd.operation(), Cmd::Download(_) | Cmd::Upload { doc: None, .. } | Cmd::Touch { .. });
        if sftp && !quiet {
            trace::client(describe(&cmd));
        }
        let started = std::time::Instant::now();
        let mut result = if alive {
            watch.guard(|| execute(&mut backend, &profile, &cmd, &progress, &|| watch.alive()))
        } else {
            Err("connection closed".into())
        };
        if watch.gone() {
            return;
        }
        if hangup.load(Ordering::Relaxed) {
            break;
        }
        let stalled = watch.fired() || result.as_ref().is_err_and(|e| timed_out(e));
        if result.is_err() && (!alive || stalled || watch.guard(|| backend.ping()).is_err()) {
            if let Err(e) = &result {
                log(format!("{tag} {e}"), true);
            }
            let retry = cmd.retry_after_disconnect();
            backend.abandon();
            if !RECONNECT.load(Ordering::Relaxed) {
                send(Event::Closed(tr!("соединение потеряно").into()));
                return;
            }
            log(format!("{tag} connection lost, reconnecting"), false);
            match open(known.as_deref()) {
                Ok((fresh, _, fingerprint)) => {
                    backend = fresh;
                    watch.watch(backend.socket(), tag);
                    alive = true;
                    if fingerprint.is_some() {
                        known = fingerprint;
                    }
                    if hangup.load(Ordering::Relaxed) {
                        break;
                    }
                    after_reconnect(&mut pending, &cmds, &send);
                    if retry {
                        log(format!("{tag} reconnected, retrying"), false);
                        if sftp && !quiet {
                            trace::client(describe(&cmd));
                        }
                        result = watch.guard(|| execute(&mut backend, &profile, &cmd, &progress, &|| watch.alive()));
                        if watch.fired() || result.as_ref().is_err_and(|e| timed_out(e)) {
                            backend.abandon();
                            alive = false;
                        }
                    } else {
                        log(format!("{tag} reconnected, write not repeated"), true);
                        result = Err(tr!("Связь прервалась. Проверьте результат на сервере перед повтором операции.").to_owned());
                    }
                }
                Err(e) => {
                    log(format!("{tag} reconnect failed: {e}"), true);
                    send(Event::Closed(e));
                    return;
                }
            }
        }
        if let Cmd::Draft(_, reply) = &cmd {
            let bytes = result.and_then(|(event, _)| match event {
                Event::Downloaded { data, .. } => Ok(data),
                _ => Err(tr!("Не удалось прочитать оригинал").into()),
            });
            let _ = reply.send(bytes);
            continue;
        }
        match result {
            Ok((event, summary)) => {
                if sftp && !quiet {
                    trace::server(format!("[SFTP] {summary}"));
                }
                match (cmd.operation(), &event) {
                    (Cmd::Download(_), Event::EditorRead { transfer, .. }) if !transfer.opening() => {}
                    (Cmd::Download(path), Event::Downloaded { data, .. } | Event::EditorRead { data, .. }) => trace::transfer(format!(
                        "↓ {path} · {} · {:.1} s",
                        crate::widgets::size_label(data.len()),
                        started.elapsed().as_secs_f32()
                    )),
                    (Cmd::Upload { path, data, .. }, Event::Uploaded { .. }) if summary != ALREADY_SAVED => trace::transfer(format!("↑ {path} · {} · {:.1} s", crate::widgets::size_label(data.len()), started.elapsed().as_secs_f32())),
                    _ => {}
                }
                send(event);
            }
            Err(e) => {
                log(format!("{tag} {e}"), true);
                if let Cmd::Download(path) | Cmd::Upload { path, .. } = cmd.operation() {
                    trace::transfer(format!("✕ {path}: {e}"));
                }
                match cmd.operation() {
                    Cmd::Download(path) | Cmd::Review { path, .. } | Cmd::Upload { path, .. } | Cmd::Touch { path, .. } => {
                        send(Event::Failed {
                            path: path.clone(),
                            error: e,
                        })
                    }
                    Cmd::List(path) | Cmd::ListLink { path, .. } => send(Event::ListingFailed { path: path.clone(), error: e }),
                    Cmd::Walk(root) => send(Event::WalkFailed { root: root.clone(), error: e }),
                    _ => send(Event::Error(e)),
                }
            }
        }
    }
    if alive {
        watch.guard(|| backend.close());
    }
    log(format!("{tag} disconnected"), false);
}

pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

pub(crate) fn timed(started: std::time::Instant, result: Result<String, String>) -> Result<String, String> {
    let result = result.map(|text| tf!("{text} ({} мс)", "{text} ({} ms)", started.elapsed().as_millis()));
    match &result {
        Ok(text) => trace::server(format!("[TEST] ok: {text}")),
        Err(e) => trace::line(format!("[TEST] failed: {e}"), true),
    }
    result
}

pub fn test(profile: &Profile, known: Option<String>) -> Result<String, String> {
    let started = std::time::Instant::now();
    trace::client(format!(
        "[TEST] {} {} as {}",
        profile.protocol.label(),
        profile.address(),
        profile.user.trim()
    ));
    let result = match profile.protocol {
        Protocol::Sftp => ssh_probe(profile, known.as_deref()).and_then(|(session, note)| {
            let sftp = session.sftp().map_err(|e| tf!("SFTP недоступен: {e}", "SFTP is not available: {e}"))?;
            let home = sftp
                .realpath(Path::new("."))
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "/".into());
            let start = profile.directory.trim();
            if !start.is_empty() && sftp.stat(Path::new(start)).is_err() {
                return Err(tf!("вход выполнен, но начальной папки {start} нет на сервере", "logged in, but the start folder {start} does not exist on the server"
                ));
            }
            Ok(tf!("вход выполнен, домашняя папка {home}{note}", "logged in, home folder {home}{note}"))
        }),
        _ => connect_ftp(profile).and_then(|(mut backend, home)| {
            let start = profile.directory.trim();
            let folder = if start.is_empty() { home.as_str() } else { start };
            if let Err(e) = backend.list(folder) {
                return Err(tf!(
                    "вход выполнен, но папку {folder} прочитать не удалось: {e}",
                    "logged in, but the folder {folder} could not be read: {e}"
                ));
            }
            if let Backend::Ftp(ftp, _) = &mut backend {
                let _ = ftp.quit();
            }
            Ok(tf!("вход выполнен, папка {home}", "logged in, folder {home}"))
        }),
    };
    timed(started, result)
}

pub fn probe<F>(job: F) -> Receiver<Result<String, String>>
where
    F: FnOnce() -> Result<String, String> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(job());
    });
    rx
}

pub enum OneShot {
    List(String),
    Read(String),
    Write(String, Vec<u8>),
    Exec(String),
}

pub fn one_shot(profile: &Profile, known: Option<&str>, op: OneShot) -> Result<serde_json::Value, String> {
    let mut backend = match profile.protocol {
        Protocol::Sftp => {
            let (session, _) = open_session(profile, known, &|_, _| false)?;
            Backend::sftp(session, None)?
        }
        _ => connect_ftp(profile)?.0,
    };
    match op {
        OneShot::List(path) => {
            let entries = backend.list(&path)?;
            Ok(serde_json::Value::Array(
                entries
                    .into_iter()
                    .map(|e| {
                        serde_json::json!({
                            "name": e.name,
                            "dir": e.is_dir,
                            "size": e.size,
                            "mtime": e.mtime,
                        })
                    })
                    .collect(),
            ))
        }
        OneShot::Read(path) => {
            let bytes = backend.download(&path, &|_, _| {})?;
            Ok(serde_json::Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        }
        OneShot::Write(path, data) => {
            backend.upload(&path, &data, &|_, _| {})?;
            Ok(serde_json::Value::Null)
        }
        OneShot::Exec(command) => {
            let (code, stdout, stderr) = backend.run(&command, tr!("команда"))?;
            Ok(serde_json::json!({"code": code, "stdout": stdout, "stderr": stderr}))
        }
    }
}

pub fn connect(
    profile: &Profile,
    known: Option<String>,
    wake: impl Fn() + Send + 'static,
) -> Connection {
    connect_with_paths(profile, known, wake, FtpPaths::default())
}

fn connect_with_paths(
    profile: &Profile,
    known: Option<String>,
    wake: impl Fn() + Send + 'static,
    paths: FtpPaths,
) -> Connection {
    let (tx, cmds) = channel();
    let (events, rx) = channel();
    let name = profile.name.clone();
    let journal_host = JournalHost::from(profile);
    let profile = profile.clone();
    let wake = std::sync::Mutex::new(wake);
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        if let Ok(wake) = wake.lock() {
            wake();
        }
    });
    let hangup = Arc::new(AtomicBool::new(false));
    let flag = hangup.clone();
    let session_paths = paths.clone();
    std::thread::spawn(move || serve(profile, known, cmds, events, wake, flag, session_paths));
    Connection {
        paths,
        journal_host,
        profile: name,
        tx,
        rx,
        hangup,
    }
}

#[cfg(test)]
#[cfg(test)]
mod tests;

#[cfg(test)]
mod live_keys {
    use super::*;

    fn shell_with(key: &str, passphrase: &str) -> Result<String, String> {
        let profile = TermProfile {
            name: "keys".into(),
            host: "127.0.0.1".into(),
            port: 2222,
            user: "jozef".into(),
            key_file: format!("/tmp/keys/{key}"),
            passphrase: passphrase.into(),
            startup: "echo key-$((40+2))".into(),
            ..Default::default()
        };
        let shell = open_shell(&profile.ssh(), None, (80, 24), profile.startup.clone(), || {});
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let mut output = Vec::new();
        while std::time::Instant::now() < deadline {
            match shell.rx.recv_timeout(Duration::from_millis(200)) {
                Ok(ShellEvent::HostKey { .. }) => shell.tx.send(ShellCmd::TrustHost(true)).unwrap(),
                Ok(ShellEvent::Output(bytes)) => output.extend(bytes),
                Ok(ShellEvent::Closed(e)) => return Err(e),
                _ => {}
            }
            let text = String::from_utf8_lossy(&output).into_owned();
            if text.contains("key-42") {
                return Ok(key_kind(&profile.key_file).unwrap_or_default());
            }
        }
        Err("timeout".into())
    }

    #[test]
    #[ignore]
    fn live_ssh_key_types() {
        assert_eq!(shell_with("k_ed25519", "").unwrap(), "Ed25519");
        assert_eq!(shell_with("k_ecdsa", "").unwrap(), "ECDSA nistp256");
        assert_eq!(shell_with("k_rsa", "").unwrap(), "RSA");
        assert_eq!(shell_with("k_rsa_pem", "").unwrap(), "RSA");
        assert_eq!(
            shell_with("k_ed25519_pass", "фраза-pass").unwrap(),
            "Ed25519, защищён парольной фразой"
        );
        assert_eq!(
            shell_with("k_ecdsa_pass", "pp").unwrap(),
            "ECDSA nistp384, защищён парольной фразой"
        );
        let wrong = shell_with("k_ed25519_pass", "wrong").unwrap_err();
        assert!(wrong.contains("вход не выполнен"), "{wrong}");
        let dsa = shell_with("k_dsa_pem", "").unwrap_err();
        assert!(dsa.contains("DSA"), "{dsa}");
    }

    #[test]
    #[ignore]
    fn live_ppk_keys() {
        assert_eq!(shell_with("p_ed25519.ppk", "").unwrap(), "PuTTY .ppk, Ed25519");
        assert_eq!(
            shell_with("p_rsa_v3.ppk", "pp3").unwrap(),
            "PuTTY .ppk, RSA, защищён парольной фразой"
        );
        assert_eq!(
            shell_with("p_ecdsa_v2.ppk", "pp3").unwrap(),
            "PuTTY .ppk, ECDSA nistp384, защищён парольной фразой"
        );
        let wrong = shell_with("p_rsa_v3.ppk", "nope").unwrap_err();
        assert!(wrong.contains("неверная парольная фраза"), "{wrong}");
    }
}

#[test]
fn lost_ftp_confirmation_does_not_repeat_the_write() {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let mut writes = 0;
        for attempt in 0..2 {
            let (mut control, _) = listener.accept().unwrap();
            control.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
            let reader = BufReader::new(control.try_clone().unwrap());
            let data = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = data.local_addr().unwrap().port();
            let passive = format!("227 Passive (127,0,0,1,{},{})", port / 256, port % 256);
            control.write_all(b"220 Ready\r\n").unwrap();
            for line in reader.lines() {
                let line = line.unwrap();
                let response = match line.split_whitespace().next().unwrap() {
                    "USER" => "230 Ready",
                    "PWD" => "257 \"/\"",
                    "PASV" => &passive,
                    "STOR" => {
                        control.write_all(b"150 Opening\r\n").unwrap();
                        let mut bytes = vec![];
                        data.accept().unwrap().0.read_to_end(&mut bytes).unwrap();
                        assert_eq!(bytes, b"example");
                        writes += 1;
                        if attempt == 0 {
                            break;
                        }
                        "226 OK"
                    }
                    "QUIT" => break,
                    _ => "200 OK",
                };
                writeln!(control, "{response}\r").unwrap();
            }
        }
        writes
    });
    let profile = Profile {
        protocol: Protocol::Ftp,
        host: "127.0.0.1".into(),
        port,
        ..Default::default()
    };
    let conn = connect(&profile, None, || {});
    conn.tx.send(Cmd::Upload {
        path: "/index.php".into(),
        data: b"example".to_vec(),
        doc: None,
        expect: None,
    }).unwrap();
    let result = loop {
        match conn.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::Connected { .. } | Event::Log(..) | Event::Progress { .. } => {}
            other => break other,
        }
    };
    drop(conn);
    assert_eq!(server.join().unwrap(), 1);
    assert!(matches!(result, Event::Failed { path, .. } if path == "/index.php"));
}
