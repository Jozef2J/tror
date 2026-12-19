use super::{Plugins, wasm};
use std::fs;
use std::path::{Component, Path, PathBuf};

const STATE: [&str; 4] = [
    "storage.json",
    "settings.json",
    "grants.json",
    "secrets.json",
];

#[derive(Debug)]
pub struct Package {
    pub manifest: wasm::Manifest,
    pub verified: bool,
    pub rollback: bool,
    files: Vec<(PathBuf, Vec<u8>)>,
}

fn relative(name: &str) -> Result<&Path, String> {
    let path = Path::new(name);
    if name.is_empty()
        || name.contains("//")
        || name.contains([':', '\\'])
        || !path.components().all(|c| matches!(c, Component::Normal(_)))
        || name.split('/').any(|part| part.ends_with([' ', '.']))
    {
        return Err(tf!(
            "недопустимый путь в архиве: {name}",
            "invalid path in the archive: {name}"
        ));
    }
    Ok(path)
}

fn validate_disabled(path: &Path) -> Result<(), String> {
    use wasmi::{
        Engine, ExternType, Module,
        ValType::{I32, I64},
    };
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let module = Module::new(&Engine::default(), &bytes[..]).map_err(|e| e.to_string())?;
    if !matches!(module.get_export("memory"), Some(ExternType::Memory(_))) {
        return Err(tr!("нет экспорта memory").into());
    }
    for (name, args, results) in [
        ("trorpad_alloc", &[I32][..], &[I32][..]),
        ("trorpad_free", &[I32, I32], &[]),
        ("trorpad_handle", &[I32, I32], &[I64]),
    ] {
        if !matches!(module.get_export(name), Some(ExternType::Func(f)) if f.params() == args && f.results() == results)
        {
            return Err(tf!("неверный экспорт {name}", "invalid export {name}"));
        }
    }
    Ok(())
}

pub(super) fn backup_path(dir: &Path, id: &str) -> Result<PathBuf, String> {
    let root = dir.join(".previous");
    let path = root.join(id);
    if root.is_symlink()
        || path.is_symlink()
        || id.is_empty()
        || id.starts_with('.')
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(tr!("недопустимый id плагина").into());
    }
    Ok(path)
}

fn snapshot(root: &Path, copy: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        fs::create_dir_all(copy.join(&relative)).map_err(io)?;
        for item in fs::read_dir(root.join(&relative)).map_err(io)? {
            let item = item.map_err(io)?;
            let path = relative.join(item.file_name());
            if path == Path::new("grants.json") || path == Path::new("secrets.json") {
                continue;
            }
            let kind = item.file_type().map_err(io)?;
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                fs::copy(item.path(), copy.join(path)).map_err(io)?;
            } else {
                return Err(tr!("недопустимый файл в копии плагина").into());
            }
        }
    }
    Ok(())
}

impl Package {
    pub fn previous(dir: &Path, id: &str) -> Result<Self, String> {
        let path = backup_path(dir, id)?;
        let manifest = path.join("plugin.json");
        if manifest.is_symlink() {
            return Err(tr!("недопустимый файл в копии плагина").into());
        }
        let data = fs::read(manifest).map_err(|e| e.to_string())?;
        let mut package = Self::read(vec![("plugin.json".into(), data)])?;
        if package.manifest.id != id {
            return Err(tr!("недопустимый id плагина").into());
        }
        package.rollback = true;
        Ok(package)
    }

    pub fn read(files: Vec<(String, Vec<u8>)>) -> Result<Self, String> {
        let (path, json) = files
            .iter()
            .filter(|(name, _)| name == "plugin.json" || name.ends_with("/plugin.json"))
            .min_by_key(|(name, _)| name.len())
            .ok_or(tr!("в архиве нет plugin.json"))?;
        let prefix = path.strip_suffix("plugin.json").unwrap().to_owned();
        let manifest: wasm::Manifest =
            serde_json::from_slice(json).map_err(|e| format!("plugin.json: {e}"))?;
        let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        if manifest.id.is_empty()
            || !manifest.id.chars().all(safe)
            || manifest.id.starts_with('.')
            || manifest.id.ends_with('.')
        {
            return Err(tr!("недопустимый id плагина").into());
        }
        if !super::compatible(&manifest.min_trorpad) {
            return Err(tf!(
                "Нужен TrorPad {}",
                "Requires TrorPad {}",
                manifest.min_trorpad
            ));
        }
        relative(&manifest.wasm)?;
        let mut contents = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (name, data) in files {
            let Some(rest) = name.strip_prefix(&prefix) else {
                continue;
            };
            let path = relative(rest)?;
            if !seen.insert(path.to_string_lossy().to_lowercase())
                || STATE.iter().any(|file| rest.eq_ignore_ascii_case(file))
            {
                return Err(tf!(
                    "недопустимый путь в архиве: {name}",
                    "invalid path in the archive: {name}"
                ));
            }
            contents.push((path.to_owned(), data));
        }
        Ok(Self {
            manifest,
            files: contents,
            verified: false,
            rollback: false,
        })
    }
}

impl Plugins {
    pub fn install(&mut self, package: Package) -> Result<wasm::Manifest, String> {
        let dir = self
            .dir
            .as_deref()
            .ok_or(tr!("нет папки данных программы"))?;
        let Package {
            manifest,
            files,
            rollback,
            ..
        } = package;
        let backup = backup_path(dir, &manifest.id)?;
        let io = |e: std::io::Error| e.to_string();
        fs::create_dir_all(dir).map_err(io)?;
        let target = dir.join(&manifest.id);
        let installed = target.try_exists().map_err(io)?;
        if self.busy().is_some() {
            return Err(tr!("дождитесь завершения работы плагина").into());
        }
        let mut matching = wasm::manifests(dir)
            .into_iter()
            .filter(|(_, m)| m.as_ref().is_ok_and(|m| m.id == manifest.id))
            .map(|(folder, _)| folder);
        if target.is_symlink()
            || matching.next().as_ref() != installed.then_some(&target)
            || matching.next().is_some()
        {
            return Err(tf!(
                "конфликт папки или идентификатора плагина «{}»",
                "folder or plugin ID conflict for \"{}\"",
                manifest.id
            ));
        }
        let temp = tempfile::tempdir_in(dir).map_err(io)?;
        let staging = temp.path().join("next");
        if rollback {
            if !installed {
                return Err(tr!("недопустимый id плагина").into());
            }
            snapshot(&backup, &staging)?;
            if fs::read(staging.join("plugin.json")).map_err(io)? != files[0].1 {
                return Err(tr!("копия плагина изменилась").into());
            }
            for name in ["settings.json", "storage.json"] {
                let path = staging.join(name);
                if path.try_exists().map_err(io)? {
                    let bytes = fs::read(path).map_err(io)?;
                    serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&bytes)
                        .map_err(|_| tf!("неверный формат {name}", "invalid format in {name}"))?;
                }
            }
        } else {
            for (relative, data) in files {
                let path = staging.join(relative);
                fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
                fs::File::create_new(path)
                    .and_then(|mut f| std::io::Write::write_all(&mut f, &data))
                    .map_err(io)?;
            }
        }
        let module = staging.join(&manifest.wasm);
        if !module.is_file() {
            return Err(tf!(
                "в архиве нет {}",
                "the archive has no {}",
                manifest.wasm
            ));
        }
        for name in STATE {
            if rollback && matches!(name, "storage.json" | "settings.json") {
                continue;
            }
            let old = target.join(name);
            if old.try_exists().map_err(io)? {
                if old.is_symlink() || !old.is_file() {
                    return Err(tf!(
                        "не удалось перенести {name}",
                        "could not migrate {name}"
                    ));
                }
                fs::copy(old, staging.join(name)).map_err(io)?;
            }
        }
        let ready = if self.enabled(&manifest.id) {
            Some(wasm::Loaded::load(&staging)?)
        } else {
            validate_disabled(&module)?;
            None
        };
        let previous = temp.path().join("previous");
        let saved = temp.path().join("saved");
        let superseded = temp.path().join("superseded");
        if installed && !rollback {
            fs::create_dir_all(backup.parent().unwrap()).map_err(io)?;
            snapshot(&target, &saved)?;
        }
        if backup.try_exists().map_err(io)? {
            fs::rename(&backup, &superseded).map_err(io)?;
        }
        let promote = || -> std::io::Result<()> {
            if installed && !rollback {
                fs::rename(&saved, &backup)?;
            }
            if installed {
                fs::rename(&target, &previous)?;
            }
            fs::rename(staging, &target)
        };
        if let Err(e) = promote() {
            let restore = || -> std::io::Result<()> {
                if previous.try_exists()? {
                    fs::rename(&previous, &target)?;
                }
                if backup.try_exists()? {
                    fs::rename(&backup, &saved)?;
                }
                if superseded.try_exists()? {
                    fs::rename(&superseded, &backup)?;
                }
                Ok(())
            };
            if let Err(restore) = restore() {
                return Err(format!("{e}; {}: {restore}", temp.keep().display()));
            }
            return Err(e.to_string());
        }
        self.reload_prepared(ready.map(|plugin| (target, plugin)));
        Ok(manifest)
    }
}
