use super::*;
use remote::backend::{Backend, connect_ftp};
use sha2::{Digest, Sha256};
use std::sync::{
    Weak,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone)]
pub(crate) struct Endpoint {
    profile: Profile,
    known: Option<String>,
    guard: Weak<AtomicBool>,
}
impl RemotePanel {
    pub(crate) fn matches_endpoint(&self, target: &Endpoint) -> bool {
        self.source_session().is_some_and(|s| s.ptr_eq(&target.guard)) &&
            self.endpoint().is_some_and(|e| target.identity() == e.identity())
    }
    pub(crate) fn endpoint(&self) -> Option<Endpoint> {
        let profile = self.store.find::<Profile>(self.connected_profile()?)?;
        if self.journal_host()? != &remote::JournalHost::from(profile) {
            return None;
        }
        Some(Endpoint {
            profile: profile.clone(),
            known: self.known(profile),
            guard: self.source_session()?,
        })
    }
}
pub(super) fn digest(data: &[u8]) -> String {
    let mut out = String::new();
    use std::fmt::Write;
    for b in Sha256::digest(data) {
        let _ = write!(out, "{b:02x}");
    }
    out
}
pub(crate) fn safe_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with('.')
        && !s.ends_with(['.', ' '])
        && !s.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !s.chars().any(char::is_control)
        && !matches!(
            s.split('.')
                .next()
                .unwrap_or("")
                .to_ascii_uppercase()
                .as_str(),
            "NUL"
                | "PRN"
                | "CON"
                | "AUX"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}
pub(crate) fn safe_path(path: &str) -> bool {
    path.len() <= 2048
        && path
            .strip_prefix('/')
            .is_some_and(|s| s.split('/').count() <= 40 && s.split('/').all(safe_part))
}
fn unsafe_path() -> String {
    tr!("Проверьте путь, права и символьные ссылки.").to_owned()
}
pub(crate) struct Connection {
    backend: Backend,
    guard: Weak<AtomicBool>,
}
impl Endpoint {
    pub(crate) fn production(&self) -> bool {
        self.profile.production
    }
    pub(crate) fn search(&self, params: remote::SearchParams, ctx: egui::Context) -> remote::SearchJob {
        remote::search(&self.profile, self.known.clone(), params, move || ctx.request_repaint())
    }
    pub(super) fn identity(&self) -> String {
        let p = &self.profile;
        digest(format!("{:?}", (&p.protocol, &p.host, p.port, &p.user, &self.known)).as_bytes())
    }
    pub(super) fn description(&self) -> String {
        let p = &self.profile;
        format!(
            "{} · {} · {}:{}",
            p.name,
            p.protocol.label(),
            p.host,
            p.port
        )
    }
    pub(crate) fn open(&self) -> Result<Connection, String> {
        let p = &self.profile;
        let backend = match p.protocol {
            Protocol::Sftp => {
                let (session, _) = remote::open_session(p, self.known.as_deref(), &|_, _| false)?;
                Backend::sftp(session, None)?
            }
            _ => connect_ftp(p)?.0,
        };
        Ok(Connection {
            backend,
            guard: self.guard.clone(),
        })
    }
}
impl Connection {
    fn live(&self) -> Result<(), String> {
        if self
            .guard
            .upgrade()
            .is_some_and(|s| !s.load(Ordering::Acquire))
        {
            Ok(())
        } else {
            Err(tr!("Соединение закрыто").into())
        }
    }
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, String> {
        self.live()?;
        self.backend.list_entries(path, true, &|| {})
    }
    fn lookup(&mut self, path: &str) -> Result<Option<Entry>, String> {
        if !safe_path(path) {
            return Err(unsafe_path());
        }
        let mut base = "/".to_owned();
        let mut parts = path[1..].split('/').peekable();
        while let Some(part) = parts.next() {
            let mut matches = self
                .list(&base)?
                .into_iter()
                .filter(|e| e.name.eq_ignore_ascii_case(part));
            let Some(entry) = matches.next() else {
                return if parts.peek().is_none() {
                    Ok(None)
                } else {
                    Err(unsafe_path())
                };
            };
            if matches.next().is_some() || entry.name != part || entry.link || entry.unresolved {
                return Err(unsafe_path());
            }
            if parts.peek().is_none() {
                return Ok(Some(entry));
            }
            if !entry.is_dir {
                return Err(unsafe_path());
            }
            base = remote::join(&base, part);
        }
        Err(unsafe_path())
    }
    pub(super) fn file(&mut self, path: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
        let Some(meta) = self.lookup(path)? else {
            return Ok(None);
        };
        if meta.is_dir || meta.size > limit as u64 {
            return Err(tf!(
                "Нельзя обработать файл {path}",
                "Cannot process file {path}"
            ));
        }
        self.live()?;
        self.backend
            .download_limited(path, &|_, _| {}, limit)
            .map(Some)
    }
    pub(super) fn replace(&mut self, path: &str, data: Option<&[u8]>) -> Result<(), String> {
        self.live()?;
        match data {
            Some(bytes) => self.backend.upload(path, bytes, &|_, _| {}),
            None => self.backend.delete(path, false),
        }
    }
    pub(crate) fn related_files(&mut self, paths: Vec<String>) -> Result<Vec<String>, String> {
        let mut files = Vec::new();
        let mut directories = std::collections::BTreeMap::new();
        for path in paths {
            if !safe_path(&path) { continue }
            let dir = remote::parent(&path);
            if !directories.contains_key(&dir) {
                let names = if dir == "/" || self.lookup(&dir).ok().flatten().is_some_and(|e| e.is_dir) {
                    self.list(&dir).unwrap_or_default()
                } else {
                    Vec::new()
                };
                directories.insert(dir.clone(), names);
            }
            if directories[&dir].iter().any(|e| !e.is_dir && !e.link && !e.unresolved && e.name == remote::file_name(&path)) {
                files.push(path);
            }
        }
        self.live()?;
        Ok(files)
    }
    pub(crate) fn sources(
        &mut self,
        root: &str,
        accept: impl Fn(&str, bool) -> bool,
        mut visit: impl FnMut(&str, &[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        if root != "/" && !self.lookup(root)?.is_some_and(|e| e.is_dir) {
            return Err(unsafe_path());
        }
        let mut dirs = vec![root.to_owned()];
        let mut count = 0;
        let mut left = 24 * 1024 * 1024;
        while let Some(dir) = dirs.pop() {
            for e in self.list(&dir)? {
                if e.link || e.unresolved || !safe_part(&e.name) || !accept(&e.name, e.is_dir) {
                    continue;
                }
                let path = remote::join(&dir, &e.name);
                count += 1;
                if !safe_path(&path) || count > 1200 || left == 0 {
                    return Err(tr!("Индекс слишком большой. Выберите папку поменьше.").into());
                }
                if e.is_dir {
                    dirs.push(path);
                    continue;
                }
                if e.size > 2 * 1024 * 1024 {
                    continue;
                }
                self.live()?;
                let data =
                    self.backend
                        .download_limited(&path, &|_, _| {}, left.min(2 * 1024 * 1024))?;
                left -= data.len();
                visit(&path, &data)?;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
impl Endpoint {
    pub(super) fn fixture(port: u16, guard: &std::sync::Arc<AtomicBool>) -> Self {
        Self {
            profile: Profile {
                host: "127.0.0.1".into(),
                port,
                user: "jozef".into(),
                password: "secret".into(),
                protocol: Protocol::Ftp,
                ..Default::default()
            },
            known: None,
            guard: std::sync::Arc::downgrade(guard),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deny_ambiguous_names() {
        for path in [
            "/../x",
            "/a/./b",
            "/a//b",
            "/www/link\\target",
            "/a/.env",
            "/a/NUL.txt",
            "/x:y",
            "/a\r\nX",
        ] {
            assert!(!safe_path(path))
        }
        assert!(safe_path("/сайт.рф/src/тест.php"))
    }
}
