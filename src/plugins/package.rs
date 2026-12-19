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

impl Package {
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
        })
    }
}

impl Plugins {
    pub fn install(&mut self, package: Package) -> Result<wasm::Manifest, String> {
        let dir = self
            .dir
            .as_deref()
            .ok_or(tr!("нет папки данных программы"))?;
        let Package { manifest, files } = package;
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
        for (relative, data) in files {
            let path = staging.join(relative);
            fs::create_dir_all(path.parent().unwrap()).map_err(io)?;
            fs::File::create_new(path)
                .and_then(|mut f| std::io::Write::write_all(&mut f, &data))
                .map_err(io)?;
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
        if installed {
            fs::rename(&target, &previous).map_err(io)?;
        }
        if let Err(e) = fs::rename(staging, &target) {
            if installed && let Err(restore) = fs::rename(&previous, &target) {
                let _ = temp.keep();
                return Err(format!("{e}; {}: {restore}", previous.display()));
            }
            return Err(e.to_string());
        }
        self.reload_prepared(ready.map(|plugin| (target, plugin)));
        Ok(manifest)
    }
}
