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

pub fn backups_dir() -> Option<PathBuf> {
    eframe::storage_dir("Tror").map(|dir| dir.join("backups"))
}

pub fn backup(profile: &str, path: &str, data: &[u8]) -> Result<PathBuf, String> {
    let root = backups_dir().ok_or(tr!("нет папки данных программы"))?;
    let host: String = profile
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '.' { c } else { '_' })
        .collect();
    if matches!(host.as_str(), "." | ".." | "") {
        return Err(tr!("небезопасное имя файла").to_owned());
    }
    let file = crate::remote::sync::local_path(&root.join(host), path.trim_start_matches('/'))
        .ok_or(tr!("небезопасное имя файла"))?;
    let dir = file.parent().ok_or(tr!("нет каталога"))?.to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S%.9f");
    let target = dir.join(format!("{name}~{stamp}"));
    let mut file = std::fs::File::create_new(&target).map_err(|e| e.to_string())?;
    if let Err(e) = file.write_all(data).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&target);
        return Err(e.to_string());
    }
    drop(file);
    let mut old: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().rsplit_once('~').is_some_and(|(base, _)| base == name))
        .map(|e| e.path())
        .collect();
    old.sort();
    let extra = old.len().saturating_sub(BACKUPS.load(Ordering::Relaxed).max(1));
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

#[derive(Clone)]
pub enum Cmd {
    TrustHost(bool),
    List(String),
    Download(String),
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
    HostKey {
        fingerprint: String,
        changed: bool,
    },
    Connected {
        home: String,
        fingerprint: Option<String>,
    },
    Listing {
        path: String,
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
        Cmd::List(path) => format!("[SFTP] opendir/readdir {path}"),
        Cmd::Download(path) => format!("[SFTP] open (read) {path}"),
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

fn execute(
    backend: &mut Backend,
    profile: &Profile,
    cmd: &Cmd,
    progress: &dyn Fn(u64, u64),
) -> Result<(Event, String), String> {
    Ok(match cmd {
        Cmd::TrustHost(_) => (Event::Log(String::new(), false), String::new()),
        Cmd::List(path) => {
            let entries = backend.list(path)?;
            let summary = format!("{} entries", entries.len());
            (
                Event::Listing {
                    path: path.clone(),
                    entries,
                },
                summary,
            )
        }
        Cmd::Download(path) => {
            let data = backend.download(path, progress)?;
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
            if doc.is_some() && (expect.is_some() || backend.stat(path).is_ok()) {
                trace::client(format!("[SFTP] read {path} (server copy before saving)"));
                let server = backend.download(path, &|_, _| {})?;
                if let (Some(expect), Some(doc)) = (expect, doc)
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
                if server != *data && BACKUPS.load(Ordering::Relaxed) != 0 {
                    backup(&profile.name, path, &server).map_err(|e| {
                        tf!("Не удалось сохранить копию {path}: {e}", "Could not back up {path}: {e}")
                    })?;
                }
            }
            if doc.is_some() {
                trace::client(format!("[SFTP] write {path}"));
            }
            let fresh = doc.is_none() && new_mode(false).is_some() && backend.stat(path).is_err();
            backend.upload(path, data, progress)?;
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
                "written".into(),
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
            let snapshot = dialog.scan(*verify, profile.tune.hide_dotfiles, |dir| backend.list_entries(dir, true))?;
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
            backend.walk(root, &mut files)?;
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
            Err(e) if matches!(backend, Backend::Ftp(_)) => (Event::NoTimes(path.clone()), format!("MFMT: {e}")),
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

fn serve(
    profile: Profile,
    known: Option<String>,
    cmds: Receiver<Cmd>,
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    hangup: Arc<AtomicBool>,
) {
    let idle = match profile.tune.keepalive {
        0 => KEEPALIVE,
        secs => Duration::from_secs(secs.clamp(5, 3600) as u64),
    };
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
        _ => connect_ftp(&profile).map(|(b, home)| (b, home, None)),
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
    let mut alive = true;
    loop {
        if watch.gone() {
            return;
        }
        let cmd = match cmds.recv_timeout(idle) {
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
        let quiet = matches!(cmd, Cmd::Download(_) | Cmd::Upload { doc: None, .. } | Cmd::Touch { .. });
        if sftp && !quiet {
            trace::client(describe(&cmd));
        }
        let started = std::time::Instant::now();
        let mut result = if alive {
            watch.guard(|| execute(&mut backend, &profile, &cmd, &progress))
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
                    log(format!("{tag} reconnected, retrying"), false);
                    if sftp && !quiet {
                        trace::client(describe(&cmd));
                    }
                    result = watch.guard(|| execute(&mut backend, &profile, &cmd, &progress));
                }
                Err(e) => {
                    log(format!("{tag} reconnect failed: {e}"), true);
                    send(Event::Closed(e));
                    return;
                }
            }
        }
        match result {
            Ok((event, summary)) => {
                if sftp && !quiet {
                    trace::server(format!("[SFTP] {summary}"));
                }
                match (&cmd, &event) {
                    (Cmd::Download(path), Event::Downloaded { data, .. }) => trace::transfer(format!(
                        "↓ {path} · {} · {:.1} s",
                        crate::widgets::size_label(data.len()),
                        started.elapsed().as_secs_f32()
                    )),
                    (Cmd::Upload { path, data, .. }, Event::Uploaded { .. }) => trace::transfer(format!("↑ {path} · {} · {:.1} s", crate::widgets::size_label(data.len()), started.elapsed().as_secs_f32())),
                    _ => {}
                }
                send(event);
            }
            Err(e) => {
                log(format!("{tag} {e}"), true);
                if let Cmd::Download(path) | Cmd::Upload { path, .. } = &cmd {
                    trace::transfer(format!("✕ {path}: {e}"));
                }
                match &cmd {
                    Cmd::Download(path) | Cmd::Upload { path, .. } | Cmd::Touch { path, .. } => {
                        send(Event::Failed {
                            path: path.clone(),
                            error: e,
                        })
                    }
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
            if let Backend::Ftp(ftp) = &mut backend {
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
    std::thread::spawn(move || serve(profile, known, cmds, events, wake, flag));
    Connection {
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
