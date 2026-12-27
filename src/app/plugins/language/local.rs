use super::model;
use crate::remote::panel::snapshot::{Endpoint, safe_part};
use std::collections::BTreeSet;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
};
use std::time::Duration;

pub(super) const NAMES: [&str; 6] = [
    "PHP",
    "JavaScript / TypeScript",
    "Python",
    "HTML",
    "CSS",
    "JSON",
];
pub(super) fn language(path: &str) -> Option<(usize, &'static str)> {
    Some(
        match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "php" | "php3" | "php4" | "php5" | "php7" | "php8" | "phtml" => (0, "php"),
            "js" | "cjs" | "mjs" => (1, "javascript"),
            "jsx" => (1, "javascriptreact"),
            "ts" => (1, "typescript"),
            "tsx" => (1, "typescriptreact"),
            "py" | "pyi" => (2, "python"),
            "htm" | "html" => (3, "html"),
            "css" => (4, "css"),
            "scss" => (4, "scss"),
            "less" => (4, "less"),
            "json" => (5, "json"),
            "jsonc" => (5, "jsonc"),
            _ => return None,
        },
    )
}
fn runtime_error() -> String {
    tr!("Установите Node.js 22 или новее с npm на компьютере и проверьте доступ к registry.npmjs.org.").into()
}
fn failed(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn command(name: &str) -> Result<Command, String> {
    let exe = std::env::split_paths(&std::env::var_os("PATH").ok_or_else(runtime_error)?)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .ok_or_else(runtime_error)?;
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .stderr(Stdio::null());
    Ok(cmd)
}
fn install(stop: &AtomicBool) -> Result<PathBuf, String> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().map_err(failed)?;
    let dir = eframe::storage_dir("Tror")
        .ok_or_else(runtime_error)?
        .join("code-tools")
        .join(env!("CARGO_PKG_VERSION"));
    let marker = dir.join("ready");
    if marker.is_file() {
        return Ok(dir);
    }
    if stop.load(Ordering::Acquire) {
        return Err(runtime_error());
    }
    std::fs::create_dir_all(&dir).map_err(failed)?;
    for (name, data) in [
        (
            "package.json",
            include_bytes!("tools/package.json").as_slice(),
        ),
        (
            "package-lock.json",
            include_bytes!("tools/package-lock.json").as_slice(),
        ),
        ("web.mjs", include_bytes!("tools/web.mjs").as_slice()),
    ] {
        crate::text::document::write_safely(&dir.join(name), data).map_err(failed)?;
    }
    let mut child = command(if cfg!(windows) { "npm.cmd" } else { "npm" })?
        .current_dir(&dir)
        .args([
            "ci",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--no-progress",
            "--fetch-retries=1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|_| runtime_error())?;
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            if !status.success() {
                return Err(runtime_error());
            }
            break;
        }
        if start.elapsed().as_secs() > 240 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(runtime_error());
        }
        std::thread::sleep(Duration::from_millis(100))
    }
    crate::text::document::write_safely(&marker, b"1").map_err(failed)?;
    Ok(dir)
}
fn path_error() -> String {
    tr!("Укажите папки исходников внутри проекта через запятую.").into()
}
fn accept(part: &str, dir: bool) -> bool {
    safe_part(part)
        && if dir {
            !matches!(
                part.to_ascii_lowercase().as_str(),
                "upload"
                    | "node_modules"
                    | "cache"
                    | "managed_cache"
                    | "__pycache__"
                    | "venv"
                    | "dist"
                    | "build"
                    | "target"
                    | "backups"
            )
        } else {
            language(part).is_some()
                && !matches!(
                    part.to_ascii_lowercase().as_str(),
                    "package.json"
                        | "package-lock.json"
                        | "composer.json"
                        | "pyrightconfig.json"
                        | "jsconfig.json"
                        | "tsconfig.json"
                        | "settings.php"
                        | "wp-config.php"
                        | "dbconn.php"
                        | "credentials.json"
                        | "secrets.json"
                )
        }
}
pub(super) fn folders(input: &str) -> Result<Vec<String>, String> {
    let mut out = BTreeSet::new();
    for part in input.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !part.split('/').all(|c| accept(c, true)) || out.len() >= 12 {
            return Err(path_error());
        }
        out.insert(part.to_owned());
    }
    Ok(out.into_iter().collect())
}
pub(super) fn native(s: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(s.trim_start_matches('/').replace('/', "\\"))
    } else {
        PathBuf::from(s)
    }
}
pub(super) fn portable(p: &Path) -> String {
    let v = p.to_string_lossy().replace('\\', "/");
    if v.starts_with('/') {
        v
    } else {
        format!("/{v}")
    }
}
fn index_local(
    root: &str,
    folder: &str,
    mut visit: impl FnMut(&str, &[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut start = native(root);
    for part in folder.split('/') {
        start.push(part);
        if start.is_symlink() {
            return Err(path_error());
        }
    }
    let mut todo = vec![start];
    let mut left = 1200usize;
    while let Some(p) = todo.pop() {
        for item in std::fs::read_dir(p).map_err(failed)? {
            let item = item.map_err(failed)?;
            let ft = item.file_type().map_err(failed)?;
            if ft.is_symlink() || !accept(&item.file_name().to_string_lossy(), ft.is_dir()) {
                continue;
            }
            left = left.checked_sub(1).ok_or_else(path_error)?;
            if ft.is_dir() {
                todo.push(item.path())
            } else if ft.is_file() && item.metadata().map_err(failed)?.len() <= 2097152 {
                let mut bytes = Vec::new();
                std::fs::File::open(item.path())
                    .map_err(failed)?
                    .take(2097153)
                    .read_to_end(&mut bytes)
                    .map_err(failed)?;
                visit(&portable(&item.path()), &bytes)?;
            }
        }
    }
    Ok(())
}
pub(super) struct Settings {
    pub endpoint: Option<Endpoint>,
    pub dirs: String,
    pub kind: usize,
    pub jquery: bool,
}
pub(super) struct Workspace {
    dir: tempfile::TempDir,
    root: String,
    files: BTreeSet<String>,
}
impl Workspace {
    pub fn create(root: &str, settings: &Settings, stop: &AtomicBool) -> Result<Self, String> {
        let dir = tempfile::Builder::new()
            .prefix("trorpad-code-")
            .tempdir()
            .map_err(failed)?;
        let mut files = BTreeSet::new();
        let mut budget = 24usize * 1024 * 1024;
        let mut visit = |path: &str, data: &[u8]| {
            if stop.load(Ordering::Acquire) || data.len() > 2097152 || files.len() >= 1200 {
                return Err(path_error());
            }
            budget = budget.checked_sub(data.len()).ok_or_else(path_error)?;
            let relative = path
                .strip_prefix(&crate::remote::join(root, ""))
                .ok_or_else(path_error)?;
            if !relative.split('/').all(safe_part) {
                return Err(path_error());
            }
            if !files.insert(relative.to_owned()) {
                return Ok(());
            }
            let file = dir.path().join(relative);
            std::fs::create_dir_all(file.parent().ok_or_else(path_error)?).map_err(failed)?;
            std::fs::File::create_new(file)
                .and_then(|mut f| f.write_all(data))
                .map_err(failed)
        };
        let folders = folders(&settings.dirs)?;
        if !folders.is_empty() {
            if let Some(ep) = &settings.endpoint {
                let mut conn = ep.open()?;
                for part in folders {
                    conn.sources(&crate::remote::join(root, &part), accept, &mut visit)?
                }
            } else {
                for part in folders {
                    index_local(root, &part, &mut visit)?
                }
            }
        }
        Ok(Self {
            dir,
            root: root.to_owned(),
            files,
        })
    }
    pub fn base(&self) -> String {
        portable(self.dir.path())
    }
    pub fn mapped(&self, path: &str) -> Result<String, String> {
        let relative = path
            .strip_prefix(&crate::remote::join(&self.root, ""))
            .ok_or_else(path_error)?;
        if !relative.split('/').all(safe_part) {
            return Err(path_error());
        }
        Ok(crate::remote::join(&self.base(), relative))
    }
    pub fn original(&self, url: &str, active: &str) -> Option<String> {
        let base = self.base();
        let path = model::from_uri(url, &base)?;
        let rel = path.strip_prefix(&crate::remote::join(&base, ""))?;
        if path != active && !self.files.contains(rel) {
            return None;
        }
        Some(model::uri(&crate::remote::join(&self.root, rel)))
    }
    pub fn start(&self, settings: &Settings, stop: &AtomicBool) -> Result<Pipe, String> {
        let tools = install(stop)?;
        if stop.load(Ordering::Acquire) {
            return Err(runtime_error());
        }
        let mut cmd = command(if cfg!(windows) { "node.exe" } else { "node" })?;
        cmd.current_dir(self.dir.path())
            .arg("--max-old-space-size=512");
        match settings.kind {
            0 => cmd
                .arg(tools.join("node_modules/intelephense/lib/intelephense.js"))
                .arg("--stdio"),
            2 => cmd
                .arg(tools.join("node_modules/pyright/langserver.index.js"))
                .arg("--stdio"),
            _ => {
                cmd.arg(tools.join("web.mjs"))
                    .arg(if settings.jquery { "jquery" } else { "plain" })
            }
        };
        let mut child = cmd
            .stdout(Stdio::piped())
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| runtime_error())?;
        let input = child.stdin.take().ok_or_else(runtime_error)?;
        let mut output = child.stdout.take().ok_or_else(runtime_error)?;
        let (tx, rx) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            let mut data = [0; 32768];
            while let Ok(n) = output.read(&mut data) {
                if n == 0 || tx.send(data[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        Ok(Pipe { child, input, rx })
    }
}
pub(super) struct Pipe {
    child: Child,
    input: ChildStdin,
    rx: Receiver<Vec<u8>>,
}
impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Read for Pipe {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        match self.rx.try_recv() {
            Ok(data) => {
                let n = data.len();
                b.get_mut(..n)
                    .ok_or(io::ErrorKind::InvalidData)?
                    .copy_from_slice(&data);
                Ok(n)
            }
            Err(mpsc::TryRecvError::Empty) => Err(io::ErrorKind::WouldBlock.into()),
            Err(_) => Ok(0),
        }
    }
}
impl Write for Pipe {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.input.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.input.flush()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_unapproved_mirror() {
        for f in [
            "../other",
            "a//b",
            "a/..",
            "/etc",
            "cache",
            "node_modules",
            ".env",
            "upload",
            "C:/tmp",
        ] {
            assert!(folders(f).is_err(), "{f}")
        }
        assert_eq!(folders("src, local/lib").unwrap(), ["local/lib", "src"]);
        assert!(!accept("wp-config.php", false));
    }
    #[test]
    fn only_mapped_files_are_navigable() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("src")).unwrap();
        std::fs::write(tmp.path().join("src/test.php"), "test").unwrap();
        let root = portable(tmp.path());
        let w = Workspace::create(
            &root,
            &Settings {
                dirs: "src".into(),
                kind: 0,
                jquery: true,
                endpoint: None,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        let dest = w
            .mapped(&crate::remote::join(&root, "src/test.php"))
            .unwrap();
        assert!(w.original(&model::uri(&dest), "").is_some());
        assert!(
            w.original(&model::uri(&dest.replace("test.php", "unknown.php")), "")
                .is_none()
        );
    }
}
