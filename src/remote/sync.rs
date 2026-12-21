use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Both,
    Up,
    Down,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Step {
    pub relative: String,
    pub size: u64,
    pub mtime: Option<u64>,
    pub fresh: bool,
}

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Plan {
    pub up: Vec<Step>,
    pub down: Vec<Step>,
    pub same: usize,
    pub remove_remote: Vec<String>,
    pub remove_local: Vec<String>,
}

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Filter {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

impl Filter {
    pub fn parse(include: &str, exclude: &str) -> Filter {
        let split = |text: &str| -> Vec<String> {
            text.split([',', ';'])
                .map(|m| m.trim().trim_matches('/').to_owned())
                .filter(|m| !m.is_empty())
                .collect()
        };
        Filter {
            include: split(include),
            exclude: split(exclude),
        }
    }

    pub fn wanted(&self, relative: &str) -> bool {
        let name = relative.rsplit('/').next().unwrap_or(relative);
        let hit = |mask: &str| {
            if mask.contains('/') {
                relative == mask
                    || relative.starts_with(&format!("{mask}/"))
                    || glob(mask, relative)
            } else {
                glob(mask, name) || relative.split('/').any(|part| glob(mask, part))
            }
        };
        if self.exclude.iter().any(|m| hit(m)) {
            return false;
        }
        self.include.is_empty()
            || self
                .include
                .iter()
                .any(|m| glob(m, name) || glob(m, relative))
    }
}

pub type Files = BTreeMap<String, (u64, Option<u64>)>;

fn local_entries(dir: &Path) -> Result<Vec<super::Entry>, String> {
    let error = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut entries = Vec::new();
    for item in std::fs::read_dir(dir).map_err(error)? {
        let item = item.map_err(error)?;
        let name = item.file_name().into_string().map_err(|_| {
            tf!("Не удалось прочитать имя в {}", "Could not read a name in {}", dir.display())
        })?;
        let meta = item.metadata().map_err(error)?;
        entries.push(super::Entry {
            name,
            is_dir: meta.is_dir(),
            link: !meta.is_dir() && !meta.is_file(),
            size: meta.len(),
            mtime: meta.modified().ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|t| t.as_secs()),
            ..Default::default()
        });
    }
    Ok(entries)
}

fn index(entries: Vec<super::Entry>) -> Result<BTreeMap<String, super::Entry>, String> {
    let mut by_name = BTreeMap::new();
    for entry in entries {
        let name = &entry.name;
        if name.contains(['/', '\u{fffd}', '\r', '\n']) || local_path(Path::new(""), name).is_none() {
            return Err(tf!("Небезопасное имя: {name}", "Unsafe name: {name}"));
        }
        let key = if cfg!(any(windows, target_os = "macos")) {
            name.to_lowercase()
        } else {
            name.clone()
        };
        if let Some(other) = by_name.insert(key, entry) {
            return Err(tf!("Повтор имени: {}", "Duplicate name: {}", other.name));
        }
    }
    Ok(by_name)
}

pub fn plan(
    local: &Files,
    remote: &Files,
    mode: Mode,
    by_time: bool,
    filter: &Filter,
    remove: bool,
) -> Plan {
    let mut plan = Plan::default();
    let step = |relative: &str, (size, mtime): (u64, Option<u64>), fresh| Step {
        relative: relative.to_owned(),
        size,
        mtime,
        fresh,
    };
    for (name, here) in local {
        if !filter.wanted(name) {
            continue;
        }
        match remote.get(name) {
            None if mode == Mode::Down && remove => plan.remove_local.push(name.clone()),
            None if mode != Mode::Down => plan.up.push(step(name, *here, true)),
            None => {}
            Some(there) => {
                let newer_here = match (here.1, there.1) {
                    (Some(a), Some(b)) if a > b.saturating_add(2) => Some(true),
                    (Some(a), Some(b)) if b > a.saturating_add(2) => Some(false),
                    _ => None,
                };
                let differs = here.0 != there.0 || (by_time && newer_here.is_some());
                if !differs {
                    plan.same += 1;
                    continue;
                }
                let upload = match mode {
                    Mode::Up => true,
                    Mode::Down => false,
                    Mode::Both => newer_here.unwrap_or(true),
                };
                if upload {
                    plan.up.push(step(name, *here, false));
                } else {
                    plan.down.push(step(name, *there, false));
                }
            }
        }
    }
    for (name, there) in remote {
        if local.contains_key(name) || !filter.wanted(name) {
            continue;
        }
        if mode != Mode::Up {
            plan.down.push(step(name, *there, true));
        } else if remove {
            plan.remove_remote.push(name.clone());
        }
    }
    plan
}

#[derive(Clone)]
pub struct Dialog {
    pub remote_root: String,
    pub local_root: PathBuf,
    pub local: Files,
    pub remote: Files,
    pub mode: Mode,
    pub by_time: bool,
    pub remove: bool,
    pub include: String,
    pub exclude: String,
    pub no_times: bool,
}

impl Dialog {
    pub fn new(remote_root: String, local_root: PathBuf, exclude: String, no_times: bool) -> Self {
        Self {
            local: Files::new(),
            remote: Files::new(),
            remote_root,
            local_root,
            mode: Mode::Both,
            by_time: !no_times,
            remove: false,
            include: String::new(),
            exclude,
            no_times,
        }
    }

    pub fn scan(
        &self,
        verify: bool,
        hide_dotfiles: bool,
        mut list: impl FnMut(&str) -> Result<Vec<super::Entry>, String>,
    ) -> Result<Self, String> {
        let mut local = Files::new();
        let mut remote = Files::new();
        let mut stack = vec![(String::new(), true, true)];
        while let Some((prefix, here, there)) = stack.pop() {
            let left = if here {
                index(local_entries(&self.local_root.join(&prefix))?)?
            } else {
                BTreeMap::new()
            };
            let right = if there {
                let path = if prefix.is_empty() {
                    self.remote_root.clone()
                } else {
                    super::join(&self.remote_root, &prefix)
                };
                index(list(&path)?)?
            } else {
                BTreeMap::new()
            };
            let names: std::collections::BTreeSet<_> = left.keys().chain(right.keys()).collect();
            for key in names {
                let a = left.get(key);
                let b = right.get(key);
                if (hide_dotfiles && key.starts_with('.')) || a.is_some_and(|e| e.link) || b.is_some_and(|e| e.link) {
                    continue;
                }
                if let (Some(a), Some(b)) = (a, b)
                    && (a.is_dir != b.is_dir || a.name != b.name)
                {
                    return Err(tf!("Конфликт имён: {key}", "Name conflict: {key}"));
                }
                let Some(entry) = a.or(b) else { continue };
                let relative = if prefix.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{prefix}/{}", entry.name)
                };
                if entry.is_dir {
                    stack.push((relative, a.is_some(), b.is_some()));
                } else {
                    if let Some(e) = a {
                        local.insert(relative.clone(), (e.size, e.mtime));
                    }
                    if let Some(e) = b {
                        remote.insert(relative, (e.size, e.mtime));
                    }
                }
            }
        }
        if verify && (self.local != local || self.remote != remote) {
            return Err(tf!(
                "Содержимое папок изменилось. Повторите сравнение перед синхронизацией.",
                "Folder contents changed. Compare the folders again before syncing."
            ));
        }
        Ok(Self {
            local, remote,
            mode: self.mode,
            by_time: self.by_time,
            remove: self.remove,
            include: self.include.clone(),
            ..Self::new(self.remote_root.clone(), self.local_root.clone(), self.exclude.clone(), self.no_times)
        })
    }

    fn matches_transfers(&self, fresh: &Self, plan: &Plan) -> bool {
        let (source, target, current_source, current_target, copies) = match self.mode {
            Mode::Up => (&self.local, &self.remote, &fresh.local, &fresh.remote, &plan.up),
            Mode::Down => (&self.remote, &self.local, &fresh.remote, &fresh.local, &plan.down),
            Mode::Both => return false,
        };
        if !self.remove || source != current_source {
            return false;
        }
        let mut expected = target.clone();
        for step in copies {
            let Some(&(size, time)) = current_target.get(&step.relative) else {
                return false;
            };
            if size != step.size {
                return false;
            }
            expected.insert(step.relative.clone(), (size, time));
        }
        expected == *current_target
    }

    pub(super) fn clean(
        &self,
        backend: &mut super::Backend,
        profile: &super::Profile,
        cancelled: &std::sync::atomic::AtomicBool,
        progress: &dyn Fn(u64, u64),
        removed: &mut usize,
    ) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        let active = || {
            if cancelled.load(Ordering::Relaxed) {
                Err(tr!("Отменено").to_owned())
            } else {
                Ok(())
            }
        };
        let rescan = |dialog: &Self, backend: &mut super::Backend, verify| {
            dialog.scan(verify, profile.tune.hide_dotfiles, |dir| {
                active()?;
                progress(0, 1);
                backend.list_entries(dir, true, &|| progress(0, 1))
            })
        };
        active()?;
        let plan = self.plan();
        let fresh = rescan(self, backend, false)?;
        if !self.matches_transfers(&fresh, &plan) {
            return Err(tr!("Папки изменились. Повторите сравнение перед удалением.").to_owned());
        }
        let local = |name: &str| {
            local_path(&self.local_root, name).ok_or_else(|| tr!("небезопасное имя файла").to_owned())
        };
        for step in plan.up.iter().chain(&plan.down) {
            active()?;
            let path = super::join(&self.remote_root, &step.relative);
            let server = backend.download(&path, progress)?;
            let data = std::fs::read(local(&step.relative)?).map_err(|e| format!("{path}: {e}"))?;
            if data != server || data.len() as u64 != step.size {
                return Err(tf!("Переданный файл не совпадает с исходным: {path}", "Transferred file differs from source: {path}"));
            }
        }
        let on_server = self.mode == Mode::Up;
        let names = if on_server { &plan.remove_remote } else { &plan.remove_local };
        if super::BACKUPS.load(Ordering::Relaxed) > 0 {
            for name in names {
                active()?;
                let path = super::join(&self.remote_root, name);
                let (data, original, key) = if on_server {
                    (backend.download(&path, progress)?, self.remote.get(name), path)
                } else {
                    let bytes = std::fs::read(local(name)?).map_err(|e| format!("{name}: {e}"))?;
                    (bytes, self.local.get(name), format!("sync-local/{}", path.trim_start_matches('/')))
                };
                if original.is_none_or(|(size, _)| *size != data.len() as u64) {
                    return Err(tf!("Файл изменился: {name}", "File changed: {name}"));
                }
                super::backup(profile, &key, &data, !on_server)
                    .map_err(|e| tf!("Не удалось сохранить копию {name}: {e}", "Could not back up {name}: {e}"))?;
            }
        }
        rescan(&fresh, backend, true)?;
        for name in names {
            active()?;
            if on_server {
                backend.delete(&super::join(&self.remote_root, name), false).map_err(|e| format!("{name}: {e}"))?;
            } else {
                std::fs::remove_file(local(name)?).map_err(|e| format!("{name}: {e}"))?;
            }
            *removed += 1;
            progress(*removed as u64, names.len() as u64);
        }
        Ok(())
    }

    pub fn plan(&self) -> Plan {
        let remove = self.remove && self.mode != Mode::Both;
        let filter = Filter::parse(&self.include, &self.exclude);
        plan(
            &self.local,
            &self.remote,
            self.mode,
            self.by_time,
            &filter,
            remove,
        )
    }
}

pub fn local_path(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':', '\0']) {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

pub fn set_mtime(path: &Path, mtime: u64) {
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(mtime));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, u64, u64)]) -> Files {
        list.iter()
            .map(|(name, size, time)| ((*name).to_owned(), (*size, Some(*time))))
            .collect()
    }

    #[test]
    fn mirror_cleanup_requires_exactly_the_planned_transfers() {
        for mode in [Mode::Up, Mode::Down] {
            let mut preview = Dialog::new("/site".into(), PathBuf::new(), String::new(), false);
            preview.mode = mode;
            preview.remove = true;
            let snapshot = |source, target| {
                let mut dialog = preview.clone();
                (dialog.local, dialog.remote) = if mode == Mode::Up {
                    (source, target)
                } else {
                    (target, source)
                };
                dialog
            };
            let source = files(&[("new", 5, 10)]);
            let before = snapshot(source.clone(), files(&[("old", 4, 10)]));
            let plan = before.plan();
            let matches = |fresh| before.matches_transfers(&fresh, &plan);
            assert!(!matches(before.clone()));
            let after = files(&[("new", 5, 20), ("old", 4, 10)]);
            assert!(matches(snapshot(source.clone(), after.clone())));
            assert!(!matches(snapshot(files(&[("new", 5, 11)]), after)));
            for target in [
                files(&[("new", 3, 20), ("old", 4, 10)]),
                files(&[("new", 5, 20), ("old", 4, 11)]),
                files(&[("new", 5, 20), ("old", 4, 10), ("extra", 1, 1)]),
                files(&[("new", 5, 20)]),
            ] {
                assert!(!matches(snapshot(source.clone(), target)));
            }
        }
    }

    #[test]
    fn sync_never_treats_failed_or_incomplete_scans_as_empty() {
        let root = std::env::temp_dir().join(format!("tror-sync-scan-{}", std::process::id()));
        let mut dialog = Dialog::new("/site".into(), root.clone(), String::new(), false);
        dialog.mode = Mode::Up;
        dialog.remove = true;
        assert!(dialog.scan(false, false, |_| Ok(vec![])).is_err());
        std::fs::create_dir(&root).unwrap();
        let file = super::super::Entry { name: "main.php".into(), ..Default::default() };
        let mut preview = dialog.scan(false, false, |_| Ok(vec![file.clone()])).unwrap();
        assert_eq!(preview.plan().remove_remote, ["main.php"]);
        assert!(preview.scan(true, false, |_| Ok(vec![file.clone()])).is_ok());
        assert!(preview.scan(true, false, |_| Err("LIST".into())).is_err());
        assert!(preview.scan(true, false, |_| Ok(vec![])).is_err());
        assert!(dialog.scan(false, false, |_| Ok(vec![file.clone(), file.clone()])).is_err());
        let mut unsafe_file = file.clone();
        unsafe_file.name = "../other".into();
        assert!(dialog.scan(false, false, |_| Ok(vec![unsafe_file.clone()])).is_err());
        std::fs::write(root.join("main.php"), b"local").unwrap();
        assert!(preview.scan(true, false, |_| Ok(vec![file.clone()])).is_err());
        preview.mode = Mode::Down;
        preview = preview.scan(false, false, |_| Ok(vec![])).unwrap();
        assert_eq!(preview.plan().remove_local, ["main.php"]);
        std::fs::write(root.join("main.php"), b"new local").unwrap();
        assert!(preview.scan(true, false, |_| Ok(vec![])).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn hidden_files_and_link_targets_are_skipped_on_both_sides() {
        let root = std::env::temp_dir().join(format!("tror-sync-links-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join(".env"), b"private").unwrap();
        std::fs::write(root.join("current"), b"keep").unwrap();
        let mut dialog = Dialog::new("/site".into(), root.clone(), String::new(), false);
        dialog.mode = Mode::Down;
        dialog.remove = true;
        let snapshot = dialog.scan(false, true, |_| Ok(vec![super::super::Entry {
            name: "current".into(), is_dir: true, link: true, ..Default::default()
        }])).unwrap();
        assert_eq!(snapshot.plan(), Plan::default());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn newer_side_wins_and_nothing_is_deleted() {
        let local = files(&[
            ("a.php", 10, 100),
            ("b.php", 20, 500),
            ("only-here.js", 5, 100),
            ("same.css", 7, 100),
        ]);
        let remote = files(&[
            ("a.php", 12, 900),
            ("b.php", 21, 100),
            ("sub/only-there.js", 9, 100),
            ("same.css", 7, 101),
        ]);
        let both = plan(&local, &remote, Mode::Both, true, &Filter::default(), false);
        let names = |steps: &[Step]| steps.iter().map(|s| s.relative.clone()).collect::<Vec<_>>();
        assert_eq!(names(&both.up), ["b.php", "only-here.js"]);
        assert_eq!(names(&both.down), ["a.php", "sub/only-there.js"]);
        assert_eq!(both.same, 1);
        let up = plan(&local, &remote, Mode::Up, true, &Filter::default(), false);
        assert_eq!(names(&up.up), ["a.php", "b.php", "only-here.js"]);
        assert!(up.down.is_empty());
        let down = plan(&local, &remote, Mode::Down, true, &Filter::default(), false);
        assert!(down.up.is_empty());
        assert_eq!(names(&down.down), ["a.php", "b.php", "sub/only-there.js"]);
    }

    #[test]
    fn server_names_cannot_escape_the_chosen_folder() {
        let root = Path::new("/work/site");
        assert_eq!(
            local_path(root, "css/app.css"),
            Some(root.join("css").join("app.css"))
        );
        for bad in [
            "../x",
            "a/../../x",
            "a//b",
            "..\\..\\x",
            "C:\\x",
            "a/./b",
            "",
        ] {
            assert_eq!(local_path(root, bad), None, "{bad}");
        }
    }

    #[test]
    fn equal_size_with_other_time_counts_only_when_asked() {
        let local = files(&[("x", 10, 100)]);
        let remote = files(&[("x", 10, 900)]);
        assert_eq!(
            plan(
                &local,
                &remote,
                Mode::Both,
                false,
                &Filter::default(),
                false
            )
            .same,
            1
        );
        assert_eq!(
            plan(&local, &remote, Mode::Both, true, &Filter::default(), false)
                .down
                .len(),
            1
        );
    }

    #[test]
    fn filter_and_removal() {
        let files = |names: &[&str]| -> Files {
            names
                .iter()
                .map(|n| (n.to_string(), (1, Some(10))))
                .collect()
        };
        let local = files(&[
            "a.php",
            "b.css",
            "cache/x.php",
            "img/logo.png",
            "only-here.php",
        ]);
        let remote = files(&["a.php", "old.php", "cache/y.php", "img/z.png"]);
        let filter = Filter::parse("*.php, *.css", "cache");
        let up = plan(&local, &remote, Mode::Up, true, &filter, true);
        let names: Vec<_> = up.up.iter().map(|s| s.relative.as_str()).collect();
        assert_eq!(names, ["b.css", "only-here.php"]);
        assert_eq!(up.remove_remote, ["old.php"]);
        let down = plan(&local, &remote, Mode::Down, true, &filter, true);
        assert_eq!(
            down.down
                .iter()
                .map(|s| s.relative.as_str())
                .collect::<Vec<_>>(),
            ["old.php"]
        );
        assert_eq!(down.remove_local, ["b.css", "only-here.php"]);
        let keep = plan(&local, &remote, Mode::Up, true, &filter, false);
        assert!(keep.remove_remote.is_empty());
        assert!(
            glob("*.min.js", "app.min.js") && !glob("*.min.js", "app.js") && glob("?.txt", "a.txt")
        );
        assert!(Filter::parse("", "bitrix/cache").wanted("bitrix/x.php"));
        assert!(!Filter::parse("", "bitrix/cache").wanted("bitrix/cache/a.php"));
    }
}
