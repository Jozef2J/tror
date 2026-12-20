use super::{Effect, Host};
use serde_json::{Value, json};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_FILE: u64 = 512 * 1024;
const MAX_ENTRIES: usize = 512;
const MAX_VISITS: usize = 4096;
const MAX_BYTES: usize = 8 << 20;
const MAX_CALLS: usize = 256;

#[derive(Clone)]
pub(super) struct Context {
    active: Arc<AtomicU64>,
    id: u64,
    bytes: usize,
    calls: usize,
}

impl Default for Context {
    fn default() -> Self {
        let mut context = Self {
            active: Arc::new(AtomicU64::new(0)),
            id: 0,
            bytes: 0,
            calls: 0,
        };
        context.renew();
        context
    }
}

impl Context {
    pub(super) fn renew(&mut self) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.active.store(self.id, Ordering::Release);
    }

    pub(super) fn valid(&self) -> bool {
        self.active.load(Ordering::Acquire) == self.id
    }

    pub(super) fn check(&self) -> Result<(), String> {
        if self.valid() {
            Ok(())
        } else {
            Err(tr!("Обработка исходников отменена.").into())
        }
    }

    fn begin(&mut self, id: Option<u64>) -> Result<(), String> {
        if id != Some(self.id) {
            return Err(tr!("Проект изменился. Обновите список исходников.").into());
        }
        self.calls += 1;
        self.charge(0)
    }

    fn charge(&mut self, bytes: usize) -> Result<(), String> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > MAX_BYTES || self.calls > MAX_CALLS {
            Err(tr!("Превышен лимит чтения исходников.").into())
        } else {
            Ok(())
        }
    }
}

fn allowed(name: &str, directory: bool) -> bool {
    let name = name.to_ascii_lowercase();
    if name.is_empty()
        || name.starts_with('.')
        || name.ends_with([' ', '.'])
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
        || name.len() > 255
    {
        return false;
    }
    if name.split(['_', '-', '.']).any(|s| {
        matches!(
            s,
            "config"
                | "configuration"
                | "secret"
                | "secrets"
                | "credentials"
                | "password"
                | "passwords"
                | "token"
                | "tokens"
                | "env"
                | "private"
        )
    }) {
        return false;
    }
    if directory {
        return !matches!(
            name.as_str(),
            "vendor" | "node_modules" | "cache" | "uploads" | "logs" | "backups"
        );
    }
    matches!(
        name.rsplit_once('.'),
        Some((_, "php" | "css" | "html" | "twig" | "js"))
    )
}

fn denied() -> String {
    tr!("Этот путь недоступен для чтения исходников.").to_owned()
}

fn resolve(root: &Path, path: &str, directory: bool) -> Result<PathBuf, String> {
    if directory && path.is_empty() {
        return Ok(root.to_owned());
    }
    if path.len() > 4096 || path.split('/').count() > 32 {
        return Err(denied());
    }
    let mut target = root.to_owned();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let folder = parts.peek().is_some() || directory;
        if !allowed(part, folder) {
            return Err(denied());
        }
        target.push(part);
        let meta = target.symlink_metadata().map_err(|_| denied())?;
        if meta.is_symlink() || (folder && !meta.is_dir()) || (!folder && !meta.is_file()) {
            return Err(denied());
        }
        if !folder && meta.len() > MAX_FILE {
            return Err(tr!("Файл исходного кода больше 512 КиБ.").into());
        }
    }
    super::inside(root, path).map_err(|_| denied())
}

pub(crate) fn source_path(root: &Path, path: &str) -> Result<PathBuf, String> {
    resolve(root, path, false)
}

fn list(dir: &Path, context: &Context) -> Result<Value, String> {
    let mut entries = Vec::new();
    let mut truncated = false;
    for (index, item) in fs::read_dir(dir).map_err(|_| denied())?.enumerate() {
        context.check()?;
        if index >= MAX_VISITS {
            truncated = true;
            break;
        }
        let item = item.map_err(|_| denied())?;
        let kind = item.file_type().map_err(|_| denied())?;
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        if (!kind.is_dir() && !kind.is_file()) || !allowed(&name, kind.is_dir()) {
            continue;
        }
        if entries.len() == MAX_ENTRIES {
            truncated = true;
            break;
        }
        entries.push((name, kind.is_dir()));
    }
    entries.sort_unstable();
    let entries: Vec<Value> = entries
        .into_iter()
        .map(|(name, directory)| json!({ "name": name, "directory": directory }))
        .collect();
    Ok(json!({"entries": entries, "truncated": truncated}))
}

pub(super) fn request(host: &mut Host, method: &str, params: &Value) -> Result<Value, String> {
    let root = host
        .snap
        .as_ref()
        .and_then(|snap| snap.root.as_deref())
        .ok_or(tr!("нет открытой папки проекта"))?;
    let context = &mut host.context;
    context.check()?;
    if method == "source_context" {
        return Ok(json!(context.id));
    }
    context.begin(params["context"].as_u64())?;
    let path = params["path"].as_str().ok_or_else(denied)?;
    let target = resolve(root, path, method == "source_list")?;
    let value = match method {
        "source_list" => list(&target, context)?,
        "source_read" => {
            let mut text = String::new();
            fs::File::open(&target)
                .map_err(|_| denied())?
                .take(MAX_FILE + 1)
                .read_to_string(&mut text)
                .map_err(|_| tr!("Не удалось прочитать исходник в UTF-8."))?;
            if text.len() as u64 > MAX_FILE || text.contains('\0') {
                return Err(denied());
            }
            Value::String(text)
        }
        "source_open" => {
            let line = params["line"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .filter(|v| *v > 0)
                .ok_or(tr!("Номер строки должен быть больше нуля."))?;
            context.check()?;
            context.charge(4)?;
            host.effects.push(Effect::OpenSource(path.to_owned(), line));
            return Ok(Value::Null);
        }
        _ => return Err(denied()),
    };
    context.check()?;
    context.charge(serde_json::to_vec(&value).map_err(|_| denied())?.len())?;
    Ok(value)
}
