use crate::text::editor::{DecoKind, Decoration};
use std::path::{Path, PathBuf};

use ropey::Rope;
use serde::Deserialize;
use serde_json::{Value, json};
use wasmi::{
    Caller, Config, Engine, Extern, Instance, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc,
};

#[cfg(not(test))]
const FUEL: u64 = 4_000_000_000;
#[cfg(test)]
const FUEL: u64 = 2_000_000;
const API: u32 = 8;
const MEMORY: usize = 512 << 20;
#[cfg(test)]
const FUEL_PROBE: u64 = 300_000_000;

#[derive(Deserialize, Clone, Debug)]
pub struct CommandDef {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub key: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct PanelDef {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub dock: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct SettingDef {
    pub key: String,
    pub title: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub default: Value,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub half: bool,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default = "default_wasm")]
    pub wasm: String,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub commands: Vec<CommandDef>,
    #[serde(default)]
    pub panels: Vec<PanelDef>,
    #[serde(default)]
    pub settings: Vec<SettingDef>,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub en: std::collections::HashMap<String, String>,
}

fn localize(mut manifest: Manifest, english: bool) -> Manifest {
    if !english || manifest.en.is_empty() {
        return manifest;
    }
    let en = std::mem::take(&mut manifest.en);
    let swap = |text: &mut String| {
        if let Some(english) = en.get(text.as_str()) {
            *text = english.clone();
        }
    };
    swap(&mut manifest.name);
    manifest
        .commands
        .iter_mut()
        .for_each(|c| swap(&mut c.title));
    manifest.panels.iter_mut().for_each(|p| swap(&mut p.title));
    for setting in &mut manifest.settings {
        swap(&mut setting.title);
        swap(&mut setting.section);
        swap(&mut setting.hint);
        swap(&mut setting.unit);
    }
    manifest.en = en;
    manifest
}

fn localize_now(manifest: Manifest) -> Manifest {
    localize(manifest, crate::i18n::english())
}

fn default_wasm() -> String {
    "plugin.wasm".into()
}

#[derive(Default, Debug)]
pub struct Outcome {
    pub effects: Vec<Effect>,
    pub sel: Option<(usize, usize)>,
    pub error: Option<String>,
    pub broken: bool,
    pub partial: bool,
}

pub struct Snapshot {
    pub rope: Rope,
    pub sel: (usize, usize),
    pub path: Option<String>,
    pub syntax: String,
    pub root: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    Edit(std::ops::Range<usize>, String),
    Select(usize, usize),
    Notify(String),
    Log(String, bool),
    OpenTab(String, String),
    Prompt(String, String, String),
    Pick(String, String, Vec<String>),
    Panel(String, Value),
    ShowPanel(String),
    Decorate(String, Vec<Decoration>),
    Status(String, String, String),
    Peek(Value),
    OpenFile(PathBuf),
    OpenFolder(Option<PathBuf>),
    OpenUrl(String),
    OpenDoc {
        uri: String,
        name: String,
        label: String,
        text: String,
    },
}

fn hex_color(text: &str) -> Option<[u8; 3]> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

fn http(params: &Value, reveal: &dyn Fn(&str) -> String) -> Result<Value, String> {
    use std::io::Read;
    let url = reveal(
        params
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let url = url.as_str();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(tr!("адрес должен начинаться с http:// или https://").into());
    }
    let method = params
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(
            params
                .get("timeout")
                .and_then(Value::as_u64)
                .unwrap_or(20)
                .clamp(1, 600),
        )))
        .user_agent(concat!("trorpad-plugin/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let headers: Vec<(String, String)> = params
        .get("headers")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), reveal(v.as_str().unwrap_or_default())))
                .collect()
        })
        .unwrap_or_default();
    let body = params.get("body").and_then(Value::as_str).map(reveal);
    let request = ureq::http::Request::builder()
        .method(method.as_str())
        .uri(url);
    let request = headers
        .iter()
        .fold(request, |r, (k, v)| r.header(k.as_str(), v.as_str()));
    let response = match body {
        Some(body) => agent.run(request.body(body).map_err(|e| e.to_string())?),
        None => agent.run(request.body(()).map_err(|e| e.to_string())?),
    }
    .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let mut out = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(10 << 20)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    Ok(json!({"status": status, "body": String::from_utf8_lossy(&out)}))
}

struct Host {
    snap: Option<Snapshot>,
    effects: Vec<Effect>,
    reply: Vec<u8>,
    manifest: Manifest,
    dir: PathBuf,
    limits: StoreLimits,
    gate: Option<super::gate::Gate>,
    wake: Option<Box<dyn Fn() + Send>>,
    session: std::collections::HashSet<String>,
    early: Option<(usize, std::sync::mpsc::Sender<Done>)>,
}

impl Host {
    fn flush(&mut self) {
        let Some((plugin, done)) = &self.early else {
            return;
        };
        let (shown, kept): (Vec<Effect>, Vec<Effect>) = std::mem::take(&mut self.effects)
            .into_iter()
            .partition(|e| {
                matches!(
                    e,
                    Effect::Panel(..)
                        | Effect::ShowPanel(..)
                        | Effect::Notify(..)
                        | Effect::Log(..)
                        | Effect::Status(..)
                )
            });
        self.effects = kept;
        if shown.is_empty() {
            return;
        }
        let _ = done.send(Done {
            plugin: *plugin,
            doc: None,
            outcome: Outcome {
                effects: shown,
                partial: true,
                ..Outcome::default()
            },
            took: std::time::Duration::ZERO,
        });
        if let Some(wake) = &self.wake {
            wake();
        }
    }

    fn confirm(
        &mut self,
        kind: &str,
        title: String,
        detail: String,
        reason: String,
    ) -> Result<(), String> {
        if self.session.contains(kind) {
            return Ok(());
        }
        let gate = self
            .gate
            .clone()
            .ok_or(tr!("подтверждение сейчас недоступно"))?;
        let question = super::gate::Question::Action {
            kind: kind.to_owned(),
            title,
            detail,
            reason,
        };
        match gate.ask(&self.manifest.name, question, self.wake.as_deref()) {
            super::gate::Verdict::Allow => Ok(()),
            super::gate::Verdict::Session => {
                self.session.insert(kind.to_owned());
                Ok(())
            }
            super::gate::Verdict::Deny => Err(tr!("отклонено пользователем").into()),
        }
    }

    fn reach(&mut self, url: &str) -> Result<(), String> {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(tr!("адрес должен начинаться с http:// или https://").into());
        }
        let domain = super::gate::domain_of(url).ok_or(tr!("неверный адрес"))?;
        if self
            .manifest
            .domains
            .iter()
            .any(|p| super::gate::matches(p, &domain))
        {
            return Ok(());
        }
        let path = self.dir.join("grants.json");
        let mut grants = storage_load(&path);
        match grants.get(&domain).and_then(Value::as_bool) {
            Some(true) => return Ok(()),
            Some(false) => {
                return Err(tf!(
                    "доступ к {domain} запрещён в «Управлении плагинами»",
                    "access to {domain} is denied in Plugin manager"
                ));
            }
            None => {}
        }
        let gate = self
            .gate
            .clone()
            .ok_or(tr!("подтверждение сейчас недоступно"))?;
        let verdict = gate.ask(
            &self.manifest.name,
            super::gate::Question::Domain(domain.clone()),
            self.wake.as_deref(),
        );
        let allowed = verdict != super::gate::Verdict::Deny;
        grants.insert(domain.clone(), json!(allowed));
        let text = serde_json::to_string_pretty(&grants).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
        if allowed {
            Ok(())
        } else {
            Err(tf!(
                "доступ к {domain} отклонён",
                "access to {domain} was denied"
            ))
        }
    }

    fn login(&mut self, spec: Option<&Value>) -> Result<Option<super::gate::Login>, String> {
        let Some(spec) = spec.filter(|v| v.is_object()) else {
            return Ok(None);
        };
        let field = |k: &str| {
            spec.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let key = field("secret");
        if !secret_key(&self.manifest, &key) {
            return Err(tf!(
                "секрет «{key}» не описан в plugin.json",
                "secret \"{key}\" is not described in plugin.json"
            ));
        }
        let url = field("url");
        if !url.starts_with("https://") {
            return Err(tr!("адрес для входа должен начинаться с https://").into());
        }
        self.reach(&url)?;
        let Some(token) = secret_get(&self.dir, &self.manifest.id, &key).filter(|t| !t.is_empty())
        else {
            return Ok(None);
        };
        let user = match field("user") {
            user if user.is_empty() => "x-access-token".to_owned(),
            user => user,
        };
        Ok(Some(super::gate::Login { url, user, token }))
    }

    fn reveal(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(start) = rest.find("{secret:") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 8..];
            let Some(end) = after.find('}') else {
                out.push_str(&rest[start..]);
                return out;
            };
            let key = &after[..end];
            if secret_key(&self.manifest, key) {
                out.push_str(&secret_get(&self.dir, &self.manifest.id, key).unwrap_or_default());
            } else {
                out.push_str(&rest[start..start + 8 + end + 1]);
            }
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        out
    }
}

pub fn grants(dir: &Path) -> Vec<(String, bool)> {
    storage_load(&dir.join("grants.json"))
        .into_iter()
        .filter_map(|(domain, v)| v.as_bool().map(|allowed| (domain, allowed)))
        .collect()
}

pub fn forget_grant(dir: &Path, domain: &str) {
    let path = dir.join("grants.json");
    let mut map = storage_load(&path);
    if map.remove(domain).is_some()
        && let Ok(text) = serde_json::to_string_pretty(&map)
    {
        let _ = std::fs::write(path, text);
    }
}

fn secret_key(manifest: &Manifest, key: &str) -> bool {
    let (base, name) = key.split_once(':').unwrap_or((key, "x"));
    let named = !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    named
        && manifest
            .settings
            .iter()
            .any(|d| d.key == base && d.kind == "secret")
}

fn secret_account(id: &str, key: &str) -> String {
    format!("plugin.{id}.{key}")
}

fn secret_get(dir: &Path, id: &str, key: &str) -> Option<String> {
    if crate::remote::vault::in_file() {
        storage_load(&dir.join("secrets.json"))
            .get(key)
            .and_then(Value::as_str)
            .and_then(crate::remote::masked::reveal)
    } else {
        crate::remote::vault::secret(&secret_account(id, key))
            .ok()
            .flatten()
    }
}

fn secret_set(dir: &Path, id: &str, key: &str, value: Option<&str>) -> Result<(), String> {
    if crate::remote::vault::in_file() {
        let path = dir.join("secrets.json");
        let mut map = storage_load(&path);
        match value {
            Some(value) => map.insert(key.to_owned(), json!(crate::remote::masked::hide(value))),
            None => map.remove(key),
        };
        let text = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    } else {
        crate::remote::vault::set_secret(&secret_account(id, key), value)
    }
}

pub struct Loaded {
    pub manifest: Manifest,
    pub dir: PathBuf,
    store: Store<Host>,
    memory: Memory,
    alloc: TypedFunc<u32, u32>,
    free: TypedFunc<(u32, u32), ()>,
    handle: TypedFunc<(u32, u32), u64>,
    pub broken: Option<String>,
}

fn memory_of(caller: &Caller<'_, Host>) -> Option<Memory> {
    caller.get_export("memory").and_then(Extern::into_memory)
}

fn read_bytes(caller: &Caller<'_, Host>, ptr: u32, len: u32) -> Option<Vec<u8>> {
    let memory = memory_of(caller)?;
    let start = ptr as usize;
    let end = start.checked_add(len as usize)?;
    memory.data(caller).get(start..end).map(<[u8]>::to_vec)
}

fn inside(root: &Path, path: &str) -> Result<PathBuf, String> {
    let candidate = Path::new(path);
    let full = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root.join(candidate)
    };
    let base = root.canonicalize().map_err(|e| e.to_string())?;
    let parent = full.parent().ok_or(tr!("неверный путь"))?;
    let parent = parent.canonicalize().map_err(|e| e.to_string())?;
    let target = parent.join(full.file_name().ok_or(tr!("неверный путь"))?);
    let real = match target.canonicalize() {
        Ok(real) => real,
        Err(_) if target.symlink_metadata().is_err() => target.clone(),
        Err(e) => return Err(e.to_string()),
    };
    if !parent.starts_with(&base) || !real.starts_with(&base) {
        return Err(tr!("путь вне папки проекта").into());
    }
    Ok(target)
}

fn settings_of(dir: &Path, manifest: &Manifest) -> serde_json::Map<String, Value> {
    let saved = storage_load(&dir.join("settings.json"));
    manifest
        .settings
        .iter()
        .map(|d| {
            let value = saved
                .get(&d.key)
                .cloned()
                .unwrap_or_else(|| d.default.clone());
            (d.key.clone(), value)
        })
        .collect()
}

fn save_settings(dir: &Path, values: &serde_json::Map<String, Value>) -> Result<(), String> {
    let text = serde_json::to_string_pretty(values).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("settings.json"), text).map_err(|e| e.to_string())
}

fn storage_load(path: &Path) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn store() -> crate::remote::Store {
    crate::remote::Store::load(eframe::storage_dir("Tror").map(|d| d.join("connections.json")))
}

fn request(host: &mut Host, method: &str, params: &Value) -> Result<Value, String> {
    let s = |k: &str| {
        params
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let n = |k: &str| params.get(k).and_then(Value::as_u64).unwrap_or_default() as usize;
    let allowed = |host: &Host, p: &str| {
        if host.manifest.permissions.iter().any(|x| x == p) {
            Ok(())
        } else {
            Err(tf!(
                "нет разрешения «{p}» в plugin.json",
                "no \"{p}\" permission in plugin.json"
            ))
        }
    };
    if matches!(
        method,
        "http"
            | "git"
            | "git_clone"
            | "exec"
            | "remote_list"
            | "remote_read"
            | "remote_write"
            | "db_query"
    ) {
        host.flush();
    }
    match method {
        "api" => Ok(json!(API)),
        "notify" => {
            host.effects.push(Effect::Notify(s("text")));
            Ok(Value::Null)
        }
        "log" => {
            let error = params
                .get("error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            host.effects.push(Effect::Log(s("text"), error));
            Ok(Value::Null)
        }
        "open_tab" => {
            host.effects.push(Effect::OpenTab(s("title"), s("text")));
            Ok(Value::Null)
        }
        "prompt" => {
            host.effects
                .push(Effect::Prompt(s("id"), s("title"), s("value")));
            Ok(Value::Null)
        }
        "pick" => {
            let items = params
                .get("items")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            host.effects.push(Effect::Pick(s("id"), s("title"), items));
            Ok(Value::Null)
        }
        "panel" | "show_panel" => {
            let id = s("id");
            if !host.manifest.panels.iter().any(|p| p.id == id) {
                return Err(tf!(
                    "панель «{id}» не описана в plugin.json",
                    "panel \"{id}\" is not described in plugin.json"
                ));
            }
            host.effects.push(if method == "panel" {
                Effect::Panel(id, params.get("ui").cloned().unwrap_or(Value::Null))
            } else {
                Effect::ShowPanel(id)
            });
            Ok(Value::Null)
        }
        "status" => {
            host.effects.push(Effect::Status(
                s("text").chars().take(60).collect(),
                s("tip"),
                s("icon"),
            ));
            Ok(Value::Null)
        }
        "peek" => {
            host.effects.push(Effect::Peek(params.clone()));
            Ok(Value::Null)
        }
        "setting" if secret_key(&host.manifest, &s("key")) => Ok(json!(
            secret_get(&host.dir, &host.manifest.id, &s("key")).is_some_and(|v| !v.is_empty())
        )),
        "setting" => settings_of(&host.dir, &host.manifest)
            .get(&s("key"))
            .cloned()
            .ok_or_else(|| {
                tf!(
                    "настройка «{}» не описана в plugin.json",
                    "setting \"{}\" is not described in plugin.json",
                    s("key")
                )
            }),
        "storage_get" => Ok(storage_load(&host.dir.join("storage.json"))
            .get(&s("key"))
            .cloned()
            .unwrap_or(Value::Null)),
        "storage_set" => {
            let mut map = storage_load(&host.dir.join("storage.json"));
            map.insert(
                s("key"),
                params.get("value").cloned().unwrap_or(Value::Null),
            );
            let text = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
            std::fs::write(host.dir.join("storage.json"), text).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "http" => {
            allowed(host, "network")?;
            host.reach(&s("url"))?;
            http(params, &|text| host.reveal(text))
        }
        "git" => {
            allowed(host, "git")?;
            let args: Vec<String> = params
                .get("args")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            let root = match host.snap.as_ref().and_then(|s| s.root.clone()) {
                Some(root) => root,
                None if args.len() == 1 && args[0] == "version" => std::env::temp_dir(),
                None => return Err(tr!("нет открытой папки проекта").into()),
            };
            let login = host.login(params.get("login"))?;
            if login.is_some()
                && !matches!(
                    args.first().map(String::as_str),
                    Some("push" | "pull" | "fetch")
                )
            {
                return Err(tr!("токен передаётся только командам push, pull и fetch").into());
            }
            super::gate::git_checked(&root, &args, login.as_ref(), |title| {
                host.confirm("git", title, root.display().to_string(), s("reason"))
            })
        }
        "git_clone" => {
            allowed(host, "git")?;
            let login = host.login(params.get("login"))?;
            let parent = match s("dir") {
                dir if dir.trim().is_empty() => {
                    super::gate::documents().join("TrorPad").join("repos")
                }
                dir => PathBuf::from(dir.trim()),
            };
            let target = super::gate::clone_target(&parent, &s("name"))?;
            if !target.join(".git").is_dir() {
                host.confirm(
                    "git",
                    format!("git clone {}", s("url")),
                    target.display().to_string(),
                    s("reason"),
                )?;
            }
            let path = super::gate::clone_repo(&parent, &s("url"), &s("name"), login.as_ref())?;
            Ok(json!({"path": path.display().to_string()}))
        }
        "clone_dir" => Ok(json!(
            super::gate::documents()
                .join("TrorPad")
                .join("repos")
                .display()
                .to_string()
        )),
        "open_folder" => {
            let path = s("path");
            if path.is_empty() {
                host.effects.push(Effect::OpenFolder(None));
                return Ok(Value::Null);
            }
            let path = PathBuf::from(path);
            if !path.is_dir() {
                return Err(tf!(
                    "папка {} не найдена",
                    "folder {} not found",
                    path.display()
                ));
            }
            host.effects.push(Effect::OpenFolder(Some(path)));
            Ok(Value::Null)
        }
        "open_url" => {
            let url = s("url");
            host.reach(&url)?;
            host.effects.push(Effect::OpenUrl(url));
            Ok(Value::Null)
        }
        "open_doc" => {
            let uri = s("uri");
            if !uri.contains("://") {
                return Err(tr!("адрес документа должен содержать «://»").into());
            }
            host.effects.push(Effect::OpenDoc {
                uri,
                name: s("name"),
                label: s("label"),
                text: s("text"),
            });
            Ok(Value::Null)
        }
        "secret_clear" => {
            let key = s("key");
            if !secret_key(&host.manifest, &key) {
                return Err(tf!(
                    "секрет «{key}» не описан в plugin.json",
                    "secret \"{key}\" is not described in plugin.json"
                ));
            }
            secret_set(&host.dir, &host.manifest.id, &key, None)?;
            Ok(Value::Null)
        }
        "exec" => {
            allowed(host, "console")?;
            let target = s("target");
            let command = s("command");
            let local = target.is_empty() || target == "local";
            let place = if local {
                tr!("этот компьютер").to_owned()
            } else {
                target.clone()
            };
            host.confirm(
                &format!("exec:{place}"),
                place.clone(),
                command.clone(),
                s("reason"),
            )?;
            if local {
                let root = host.snap.as_ref().and_then(|s| s.root.clone());
                super::gate::shell(root.as_deref(), &command)
            } else {
                let store = store();
                let (profile, known) = store.host_with_key(&target).ok_or_else(|| {
                    tf!(
                        "профиль «{target}» не найден",
                        "profile \"{target}\" not found"
                    )
                })?;
                crate::remote::one_shot(
                    &profile,
                    known.as_deref(),
                    crate::remote::OneShot::Exec(command),
                )
            }
        }
        "hosts" | "databases" => {
            allowed(host, if method == "hosts" { "hosts" } else { "db" })?;
            let store = store();
            Ok(if method == "hosts" {
                Value::Array(
                    store
                        .iter::<crate::remote::Profile>()
                        .map(|p| json!({"name": p.name, "protocol": p.protocol.label(), "host": p.host, "directory": p.directory}))
                        .collect(),
                )
            } else {
                Value::Array(
                    store
                        .iter::<crate::remote::DbProfile>()
                        .map(|p| json!({"name": p.name, "kind": p.kind.label()}))
                        .collect(),
                )
            })
        }
        "remote_list" | "remote_read" | "remote_write" => {
            allowed(host, "hosts")?;
            let store = store();
            let name = s("profile");
            let (profile, known) = store
                .host_with_key(&name)
                .ok_or_else(|| tf!("профиль «{name}» не найден", "profile \"{name}\" not found"))?;
            let op = match method {
                "remote_list" => crate::remote::OneShot::List(s("path")),
                "remote_read" => crate::remote::OneShot::Read(s("path")),
                _ => {
                    let text = s("text");
                    host.confirm(
                        &format!("write:{name}"),
                        name.clone(),
                        tf!(
                            "Записать {} ({} байт)",
                            "Write {} ({} bytes)",
                            s("path"),
                            text.len()
                        ),
                        s("reason"),
                    )?;
                    crate::remote::OneShot::Write(s("path"), text.into_bytes())
                }
            };
            crate::remote::one_shot(&profile, known.as_deref(), op)
        }
        "db_query" => {
            allowed(host, "db")?;
            let profile = s("profile");
            host.confirm(
                &format!("db:{profile}"),
                profile.clone(),
                s("sql"),
                s("reason"),
            )?;
            crate::db::one_shot(&store(), &profile, &s("sql"))
        }
        "decorate" => {
            let snap = host.snap.as_ref().ok_or(tr!("нет открытого файла"))?;
            let len = snap.rope.len_chars();
            let lines = snap.rope.len_lines();
            let mut items = Vec::new();
            for item in params
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let kind = match item
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("highlight")
                {
                    "underline" => DecoKind::Underline,
                    "gutter" => DecoKind::Gutter,
                    _ => DecoKind::Highlight,
                };
                let num = |k: &str| item.get(k).and_then(Value::as_u64).map(|v| v as usize);
                let (start, end) = if kind == DecoKind::Gutter {
                    let line = num("line").unwrap_or(1).clamp(1, lines) - 1;
                    (line, line)
                } else {
                    let a = num("start").unwrap_or(0).min(len);
                    let b = num("end").unwrap_or(a).min(len);
                    (a.min(b), a.max(b))
                };
                items.push(Decoration {
                    kind,
                    start,
                    end,
                    color: item
                        .get("color")
                        .and_then(Value::as_str)
                        .and_then(hex_color),
                    message: item
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                });
                if items.len() >= 5000 {
                    break;
                }
            }
            host.effects.push(Effect::Decorate(s("key"), items));
            Ok(Value::Null)
        }
        "open_file" => {
            let root = host
                .snap
                .as_ref()
                .and_then(|s| s.root.clone())
                .ok_or(tr!("нет открытой папки проекта"))?;
            let path = inside(&root, &s("path"))?;
            host.effects.push(Effect::OpenFile(path));
            Ok(Value::Null)
        }
        "read_file" | "write_file" => {
            allowed(host, "fs")?;
            let root = host
                .snap
                .as_ref()
                .and_then(|s| s.root.clone())
                .ok_or(tr!("нет открытой папки проекта"))?;
            let path = inside(&root, &s("path"))?;
            if method == "read_file" {
                let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                Ok(json!(text))
            } else {
                std::fs::write(&path, s("text")).map_err(|e| e.to_string())?;
                Ok(Value::Null)
            }
        }
        _ => {
            let snap = host.snap.as_mut().ok_or(tr!("нет открытого файла"))?;
            let len = snap.rope.len_chars();
            match method {
                "text" => Ok(json!(snap.rope.to_string())),
                "selection" => Ok(
                    json!({"start": snap.sel.0.min(snap.sel.1), "end": snap.sel.0.max(snap.sel.1), "anchor": snap.sel.0, "head": snap.sel.1}),
                ),
                "info" => {
                    let line = snap.rope.char_to_line(snap.sel.1.min(len));
                    let column = snap.sel.1.min(len) - snap.rope.line_to_char(line);
                    Ok(json!({
                        "path": snap.path,
                        "syntax": snap.syntax,
                        "line": line + 1,
                        "column": column + 1,
                        "length": len,
                        "root": snap.root.as_ref().map(|r| r.display().to_string()),
                    }))
                }
                "replace" => {
                    let (start, end) = (n("start").min(len), n("end").min(len));
                    let (start, end) = (start.min(end), start.max(end));
                    let text = s("text");
                    snap.rope.remove(start..end);
                    snap.rope.insert(start, &text);
                    let added = text.chars().count();
                    let shift = |p: usize| {
                        if p <= start {
                            p
                        } else if p >= end {
                            p - (end - start) + added
                        } else {
                            start + added
                        }
                    };
                    snap.sel = (shift(snap.sel.0), shift(snap.sel.1));
                    host.effects.push(Effect::Edit(start..end, text));
                    Ok(Value::Null)
                }
                "select" => {
                    let (a, b) = (n("anchor").min(len), n("head").min(len));
                    snap.sel = (a, b);
                    host.effects.push(Effect::Select(a, b));
                    Ok(Value::Null)
                }
                _ => Err(tf!(
                    "неизвестный запрос «{method}»",
                    "unknown request \"{method}\""
                )),
            }
        }
    }
}

fn call(mut caller: Caller<'_, Host>, ptr: u32, len: u32) -> u32 {
    let reply = match read_bytes(&caller, ptr, len)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    {
        Some(message) => {
            let method = message
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let params = message.get("params").cloned().unwrap_or(Value::Null);
            match request(caller.data_mut(), &method, &params) {
                Ok(value) => json!({ "ok": value }),
                Err(e) => json!({ "error": e }),
            }
        }
        None => json!({ "error": tr!("неверное сообщение") }),
    };
    let bytes = serde_json::to_vec(&reply).unwrap_or_default();
    let size = bytes.len() as u32;
    caller.data_mut().reply = bytes;
    size
}

fn take(mut caller: Caller<'_, Host>, ptr: u32) {
    let bytes = std::mem::take(&mut caller.data_mut().reply);
    if let Some(memory) = memory_of(&caller) {
        let _ = memory.write(&mut caller, ptr as usize, &bytes);
    }
}

fn engine() -> Engine {
    let mut config = Config::default();
    config.consume_fuel(true);
    Engine::new(&config)
}

impl Loaded {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(dir.join("plugin.json")).map_err(|e| e.to_string())?;
        let manifest =
            localize_now(serde_json::from_str(&text).map_err(|e| format!("plugin.json: {e}"))?);
        let bytes = std::fs::read(dir.join(&manifest.wasm))
            .map_err(|e| format!("{}: {e}", manifest.wasm))?;
        let mut loaded = Self::from_bytes(manifest, dir.to_path_buf(), &bytes)?;
        let init = json!({"method": "initialize", "params": {"api": API, "app": env!("CARGO_PKG_VERSION")}});
        match loaded.send(&init, None).error {
            Some(e) => Err(format!("initialize: {e}")),
            None => Ok(loaded),
        }
    }

    fn from_bytes(manifest: Manifest, dir: PathBuf, bytes: &[u8]) -> Result<Self, String> {
        let engine = engine();
        let module = Module::new(&engine, bytes).map_err(|e| e.to_string())?;
        let host = Host {
            snap: None,
            effects: Vec::new(),
            reply: Vec::new(),
            manifest: manifest.clone(),
            dir: dir.clone(),
            limits: StoreLimitsBuilder::new().memory_size(MEMORY).build(),
            gate: None,
            wake: None,
            session: std::collections::HashSet::new(),
            early: None,
        };
        let mut store = Store::new(&engine, host);
        store.limiter(|host| &mut host.limits);
        store.set_fuel(FUEL).map_err(|e| e.to_string())?;
        let mut linker = <Linker<Host>>::new(&engine);
        linker
            .func_wrap("trorpad", "call", call)
            .map_err(|e| e.to_string())?;
        linker
            .func_wrap("trorpad", "take", take)
            .map_err(|e| e.to_string())?;
        let instance: Instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|e| e.to_string())?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or(tr!("нет экспорта memory"))?;
        let alloc = instance
            .get_typed_func::<u32, u32>(&store, "trorpad_alloc")
            .map_err(|e| format!("trorpad_alloc: {e}"))?;
        let free = instance
            .get_typed_func::<(u32, u32), ()>(&store, "trorpad_free")
            .map_err(|e| format!("trorpad_free: {e}"))?;
        let handle = instance
            .get_typed_func::<(u32, u32), u64>(&store, "trorpad_handle")
            .map_err(|e| format!("trorpad_handle: {e}"))?;
        Ok(Self {
            manifest,
            dir,
            store,
            memory,
            alloc,
            free,
            handle,
            broken: None,
        })
    }

    fn serve(
        mut self,
        plugin: usize,
        jobs: std::sync::mpsc::Receiver<Job>,
        done: std::sync::mpsc::Sender<Done>,
        gate: super::gate::Gate,
    ) {
        self.store.data_mut().gate = Some(gate);
        self.store.data_mut().early = Some((plugin, done.clone()));
        for job in jobs {
            let started = std::time::Instant::now();
            self.store.data_mut().wake = Some(job.wake);
            let outcome = self.send(&job.message, job.snap);
            let wake = self.store.data_mut().wake.take();
            let sent = done.send(Done {
                plugin,
                doc: job.doc,
                outcome,
                took: started.elapsed(),
            });
            if let Some(wake) = wake {
                wake();
            }
            if sent.is_err() {
                break;
            }
        }
    }

    pub fn send(&mut self, message: &Value, snap: Option<Snapshot>) -> Outcome {
        if let Some(reason) = &self.broken {
            return Outcome {
                error: Some(tf!(
                    "плагин остановлен: {reason}",
                    "plugin stopped: {reason}"
                )),
                broken: true,
                ..Outcome::default()
            };
        }
        self.store.data_mut().snap = snap;
        self.store.data_mut().effects.clear();
        let result = self
            .store
            .set_fuel(FUEL)
            .map_err(|e| e.to_string())
            .and_then(|()| self.exchange(message));
        let sel = self.store.data_mut().snap.take().map(|s| s.sel);
        let mut effects = std::mem::take(&mut self.store.data_mut().effects);
        match result {
            Ok(error) => Outcome {
                effects,
                sel,
                error,
                broken: false,
                partial: false,
            },
            Err(e) => {
                effects.retain(|e| matches!(e, Effect::Log(..)));
                let panic = effects.iter().rev().find_map(|e| match e {
                    Effect::Log(text, true) if text.starts_with(tr!("паника")) => {
                        Some(text.clone())
                    }
                    _ => None,
                });
                let reason = match panic {
                    Some(text) => text,
                    None if e.contains("fuel") => tr!("превышен лимит работы").to_owned(),
                    None => e,
                };
                self.broken = Some(reason.clone());
                Outcome {
                    effects,
                    sel: None,
                    error: Some(reason),
                    broken: true,
                    partial: false,
                }
            }
        }
    }

    fn exchange(&mut self, message: &Value) -> Result<Option<String>, String> {
        let bytes = serde_json::to_vec(message).map_err(|e| e.to_string())?;
        let len = bytes.len() as u32;
        let ptr = self
            .alloc
            .call(&mut self.store, len)
            .map_err(|e| e.to_string())?;
        self.memory
            .write(&mut self.store, ptr as usize, &bytes)
            .map_err(|e| e.to_string())?;
        let packed = self
            .handle
            .call(&mut self.store, (ptr, len))
            .map_err(|e| e.to_string())?;
        let _ = self.free.call(&mut self.store, (ptr, len));
        if packed == 0 {
            return Ok(None);
        }
        let (out_ptr, out_len) = ((packed >> 32) as u32, packed as u32);
        let mut out = vec![0u8; out_len as usize];
        self.memory
            .read(&self.store, out_ptr as usize, &mut out)
            .map_err(|e| e.to_string())?;
        let _ = self.free.call(&mut self.store, (out_ptr, out_len));
        let reply: Value = serde_json::from_slice(&out).unwrap_or(Value::Null);
        Ok(reply
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned))
    }
}

pub struct Job {
    pub message: Value,
    pub snap: Option<Snapshot>,
    pub doc: Option<(u64, u64)>,
    pub wake: Box<dyn Fn() + Send>,
}

pub struct Done {
    pub plugin: usize,
    pub doc: Option<(u64, u64)>,
    pub outcome: Outcome,
    pub took: std::time::Duration,
}

pub struct Worker {
    manifest: Manifest,
    dir: PathBuf,
    broken: Option<String>,
    busy: usize,
    tx: std::sync::mpsc::Sender<Job>,
}

impl Worker {
    pub(super) fn spawn(
        plugin: usize,
        loaded: Loaded,
        done: std::sync::mpsc::Sender<Done>,
        gate: super::gate::Gate,
    ) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let manifest = loaded.manifest.clone();
        let dir = loaded.dir.clone();
        std::thread::spawn(move || loaded.serve(plugin, rx, done, gate));
        Self {
            manifest,
            dir,
            broken: None,
            busy: 0,
            tx,
        }
    }

    pub(super) fn run(&mut self, job: Job) {
        if self.tx.send(job).is_ok() {
            self.busy += 1;
        }
    }

    pub fn wants(&self, event: &str) -> bool {
        self.manifest.events.iter().any(|e| e == event)
    }

    pub(super) fn finish(&mut self, outcome: &Outcome) {
        if outcome.partial {
            return;
        }
        self.busy = self.busy.saturating_sub(1);
        if outcome.broken {
            self.broken = outcome.error.clone();
        }
    }

    pub(super) fn is_busy(&self) -> bool {
        self.busy > 0
    }

    pub fn broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    pub(super) fn describe(&self) -> String {
        format!(
            "{} {} ({})",
            self.manifest.name, self.manifest.version, self.manifest.id
        )
    }

    pub fn commands(&self) -> &[CommandDef] {
        &self.manifest.commands
    }

    pub fn panels(&self) -> &[PanelDef] {
        &self.manifest.panels
    }

    pub fn setting_defs(&self) -> &[SettingDef] {
        &self.manifest.settings
    }

    pub fn settings(&self) -> serde_json::Map<String, Value> {
        let mut values = settings_of(&self.dir, &self.manifest);
        for def in self.manifest.settings.iter().filter(|d| d.kind == "secret") {
            let stored =
                secret_get(&self.dir, &self.manifest.id, &def.key).is_some_and(|v| !v.is_empty());
            values.insert(def.key.clone(), json!({"stored": stored}));
        }
        values
    }

    pub fn save_secret(&self, key: &str, value: &str) -> Result<(), String> {
        if !secret_key(&self.manifest, key) {
            return Err(tf!(
                "секрет «{key}» не описан в plugin.json",
                "secret \"{key}\" is not described in plugin.json"
            ));
        }
        let value = value.trim();
        secret_set(
            &self.dir,
            &self.manifest.id,
            key,
            (!value.is_empty()).then_some(value),
        )
    }

    pub fn save_settings(&self, values: &serde_json::Map<String, Value>) -> Result<(), String> {
        let mut plain = values.clone();
        for def in self.manifest.settings.iter().filter(|d| d.kind == "secret") {
            if let Some(Value::String(text)) = plain.remove(&def.key)
                && !text.is_empty()
            {
                secret_set(&self.dir, &self.manifest.id, &def.key, Some(&text))?;
            }
        }
        save_settings(&self.dir, &plain)
    }
}

pub fn manifests(dir: &Path) -> Vec<(PathBuf, Result<Manifest, String>)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("plugin.json").is_file())
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|d| {
            let manifest = std::fs::read_to_string(d.join("plugin.json"))
                .map_err(|e| e.to_string())
                .and_then(|t| {
                    serde_json::from_str::<Manifest>(&t)
                        .map(localize_now)
                        .map_err(|e| format!("plugin.json: {e}"))
                });
            (d, manifest)
        })
        .collect()
}

pub(super) fn load_all(dir: &Path) -> (Vec<Loaded>, Vec<String>) {
    load_enabled(dir, &[])
}

pub(super) fn load_enabled(dir: &Path, off: &[String]) -> (Vec<Loaded>, Vec<String>) {
    let mut loaded = Vec::new();
    let mut errors = Vec::new();
    let dirs: Vec<PathBuf> = manifests(dir)
        .into_iter()
        .filter(|(_, m)| !m.as_ref().is_ok_and(|m| off.contains(&m.id)))
        .map(|(d, _)| d)
        .collect();
    for dir in dirs {
        match Loaded::load(&dir) {
            Ok(plugin)
                if loaded
                    .iter()
                    .any(|p: &Loaded| p.manifest.id == plugin.manifest.id) =>
            {
                errors.push(tf!(
                    "{}: id «{}» уже занят другим плагином",
                    "{}: id \"{}\" is already used by another plugin",
                    dir.file_name().unwrap_or_default().to_string_lossy(),
                    plugin.manifest.id
                ))
            }
            Ok(plugin) => loaded.push(plugin),
            Err(e) => errors.push(format!(
                "{}: {e}",
                dir.file_name().unwrap_or_default().to_string_lossy()
            )),
        }
    }
    (loaded, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_secret_slots_follow_declared_secrets() {
        let manifest: Manifest = serde_json::from_value(json!({
            "id": "git", "name": "Git", "version": "1.0.0",
            "settings": [
                {"key": "github_token", "title": "Token", "type": "secret"},
                {"key": "gutter", "title": "Marks", "type": "bool"}
            ]
        }))
        .unwrap();
        for good in [
            "github_token",
            "github_token:Jozef2J",
            "github_token:work.org_2-x",
        ] {
            assert!(secret_key(&manifest, good), "{good}");
        }
        for bad in [
            "github_token:",
            "github_token:a b",
            "github_token:a/b",
            "gutter",
            "gutter:x",
            "other:x",
        ] {
            assert!(!secret_key(&manifest, bad), "{bad}");
        }
        assert!(!secret_key(
            &manifest,
            &format!("github_token:{}", "a".repeat(41))
        ));
    }

    const ECHO: &str = r#"
(module
  (import "trorpad" "call" (func $call (param i32 i32) (result i32)))
  (import "trorpad" "take" (func $take (param i32)))
  (memory (export "memory") 2)
  (global $next (mut i32) (i32.const 4096))
  (data (i32.const 0) "{\"method\":\"replace\",\"params\":{\"start\":0,\"end\":5,\"text\":\"HELLO\"}}")
  (data (i32.const 200) "{\"method\":\"notify\",\"params\":{\"text\":\"done\"}}")
  (data (i32.const 300) "{\"method\":\"read_file\",\"params\":{\"path\":\"../secret\"}}")
  (data (i32.const 400) "{\"error\":\"boom\"}")
  (func (export "trorpad_alloc") (param $len i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $next))
    (global.set $next (i32.add (global.get $next) (i32.add (local.get $len) (i32.const 8))))
    (local.get $p))
  (func (export "trorpad_free") (param i32 i32))
  (func (export "trorpad_handle") (param $ptr i32) (param $len i32) (result i64)
    (local $n i32)
    (if (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 11))) (i32.const 105))
      (then (return (i64.const 0))))
    (if (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 11))) (i32.const 103))
      (then
        (if (i32.eq (memory.grow (i32.const 9000)) (i32.const -1))
          (then (return (i64.const 0))))
        (return (i64.or (i64.shl (i64.const 400) (i64.const 32)) (i64.const 16)))))
    (if (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 11))) (i32.const 108))
      (then (loop $spin (br $spin))))
    (if (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.const 11))) (i32.const 101))
      (then
        (local.set $n (call $call (i32.const 300) (i32.const 52)))
        (call $take (i32.const 8000))
        (return (i64.or (i64.shl (i64.const 400) (i64.const 32)) (i64.const 16)))))
    (drop (call $call (i32.const 0) (i32.const 64)))
    (call $take (i32.const 8000))
    (drop (call $call (i32.const 200) (i32.const 44)))
    (call $take (i32.const 8000))
    (i64.const 0))
)"#;

    fn plugin() -> Loaded {
        let manifest = Manifest {
            id: "echo".into(),
            name: "Echo".into(),
            version: String::new(),
            wasm: String::new(),
            permissions: vec!["fs".into()],
            events: vec!["saved".into()],
            commands: Vec::new(),
            panels: Vec::new(),
            settings: Vec::new(),
            domains: Vec::new(),
            en: Default::default(),
        };
        let bytes = wat::parse_str(ECHO).unwrap();
        let dir = std::env::temp_dir();
        let mut loaded = Loaded::from_bytes(manifest, dir, &bytes).unwrap();
        assert_eq!(
            loaded.send(&json!({"method":"initialize"}), None).error,
            None
        );
        loaded
    }

    fn test_host(snap: Snapshot, dir: PathBuf) -> Host {
        let mut manifest = plugin().manifest;
        manifest.panels = serde_json::from_value(json!([{"id":"main","title":"Главная"}])).unwrap();
        manifest.settings = serde_json::from_value(json!([
            {"key":"name","title":"Имя","type":"text","default":"мир"}
        ]))
        .unwrap();
        Host {
            snap: Some(snap),
            effects: Vec::new(),
            reply: Vec::new(),
            manifest,
            dir,
            limits: StoreLimits::default(),
            gate: None,
            wake: None,
            session: std::collections::HashSet::new(),
            early: None,
        }
    }

    fn answering(
        host: &mut Host,
        verdicts: Vec<super::super::gate::Verdict>,
    ) -> std::thread::JoinHandle<Vec<String>> {
        let (gate, asks) = super::super::gate::Gate::new();
        host.gate = Some(gate);
        std::thread::spawn(move || {
            let mut seen = Vec::new();
            for verdict in verdicts {
                let Ok(ask) = asks.recv_timeout(std::time::Duration::from_secs(10)) else {
                    break;
                };
                seen.push(match &ask.question {
                    super::super::gate::Question::Action {
                        kind,
                        detail,
                        reason,
                        ..
                    } => {
                        format!("{kind}|{detail}|{reason}")
                    }
                    super::super::gate::Question::Domain(domain) => format!("domain|{domain}"),
                });
                ask.answer(verdict);
            }
            seen
        })
    }

    #[test]
    fn english_names_replace_russian_ones() {
        let text = r#"{"id":"x","name":"Инструменты","commands":[{"id":"a","title":"Сортировать"}],
            "settings":[{"key":"k","title":"Ключ","section":"Раздел"}],
            "en":{"Инструменты":"Tools","Сортировать":"Sort","Ключ":"Key"}}"#;
        let manifest: Manifest = serde_json::from_str(text).unwrap();
        let english = localize(manifest.clone(), true);
        assert_eq!(english.name, "Tools");
        assert_eq!(english.commands[0].title, "Sort");
        assert_eq!(english.settings[0].title, "Key");
        assert_eq!(english.settings[0].section, "Раздел");
        assert_eq!(localize(manifest, false).name, "Инструменты");
    }

    #[test]
    fn status_peek_and_open_file_become_effects() {
        let dir = std::env::temp_dir().join(format!("tror-peek-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.php"), "<?php").unwrap();
        let mut snap = snap("x", None);
        snap.root = Some(dir.clone());
        let mut host = test_host(snap, dir.clone());
        request(
            &mut host,
            "status",
            &json!({"text": "main ↑1", "tip": "Git", "icon": "branch"}),
        )
        .unwrap();
        request(
            &mut host,
            "peek",
            &json!({"title": "t", "text": "-a\n+b", "diff": true}),
        )
        .unwrap();
        request(&mut host, "open_file", &json!({"path": "src/a.php"})).unwrap();
        assert!(request(&mut host, "open_file", &json!({"path": "../x"})).is_err());
        assert!(
            matches!(&host.effects[0], Effect::Status(t, _, i) if t == "main ↑1" && i == "branch")
        );
        assert!(matches!(&host.effects[1], Effect::Peek(v) if v["diff"] == true));
        assert!(matches!(&host.effects[2], Effect::OpenFile(p) if p.ends_with("src/a.php")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn panel_is_shown_before_a_long_request() {
        let dir = std::env::temp_dir().join(format!("tror-early-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut host = test_host(snap("x", None), dir.clone());
        host.manifest.permissions.push("network".into());
        let (tx, rx) = std::sync::mpsc::channel();
        host.early = Some((3, tx));
        request(&mut host, "notify", &json!({"text":"Думаю…"})).unwrap();
        request(&mut host, "replace", &json!({"start":0,"end":1,"text":"y"})).unwrap();
        let _ = request(&mut host, "http", &json!({"url":"ftp://nowhere"}));
        let early = rx.try_recv().unwrap();
        assert_eq!(early.plugin, 3);
        assert!(early.outcome.partial);
        assert!(matches!(&early.outcome.effects[..], [Effect::Notify(text)] if text == "Думаю…"));
        assert!(matches!(&host.effects[..], [Effect::Edit(..)]));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn commands_run_only_after_confirmation() {
        use super::super::gate::Verdict;
        let dir = std::env::temp_dir().join(format!("tror-exec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut host = test_host(snap("x", Some(dir.clone())), dir.clone());
        host.manifest.permissions.push("console".into());
        let asked = answering(&mut host, vec![Verdict::Deny, Verdict::Session]);
        let denied = request(
            &mut host,
            "exec",
            &json!({"command":"echo one","reason":"проверка"}),
        );
        assert!(denied.unwrap_err().contains("отклонено"));
        let out = request(&mut host, "exec", &json!({"command":"echo two"})).unwrap();
        assert_eq!(out["stdout"].as_str().unwrap().trim(), "two");
        let again = request(&mut host, "exec", &json!({"command":"echo three"})).unwrap();
        assert_eq!(again["stdout"].as_str().unwrap().trim(), "three");
        let seen = asked.join().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].ends_with("|echo one|проверка"), "{seen:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn git_reads_freely_and_asks_before_changes() {
        use super::super::gate::Verdict;
        let dir = std::env::temp_dir().join(format!("tror-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status();
        if !init.is_ok_and(|s| s.success()) {
            return;
        }
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        let mut host = test_host(snap("x", Some(dir.clone())), dir.clone());
        host.manifest.permissions.push("git".into());
        let asked = answering(&mut host, vec![Verdict::Allow]);
        let status = request(&mut host, "git", &json!({"args":["status","--porcelain"]})).unwrap();
        assert!(status["stdout"].as_str().unwrap().contains("a.txt"));
        request(&mut host, "git", &json!({"args":["add","a.txt"]})).unwrap();
        let commit = request(
            &mut host,
            "git",
            &json!({"args":["-c","user.name=x","commit","-m","first"]}),
        );
        assert!(commit.is_err());
        let commit = request(
            &mut host,
            "git",
            &json!({"args":["commit","-m","first","--author","T <t@t>"],"reason":"сохранить"}),
        )
        .unwrap();
        assert!(commit.get("code").is_some());
        let seen = asked.join().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].starts_with("git|"), "{seen:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn network_asks_for_new_addresses_and_fills_in_secrets() {
        use super::super::gate::Verdict;
        use std::io::{Read, Write};
        let _guard = crate::remote::vault::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let read = stream.read(&mut buffer).unwrap();
            let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap();
            request
        });
        let dir = std::env::temp_dir().join(format!("tror-net-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut host = test_host(snap("x", None), dir.clone());
        host.manifest.permissions.push("network".into());
        host.manifest.settings.push(
            serde_json::from_value(json!({"key":"token","title":"Токен","type":"secret"})).unwrap(),
        );
        secret_set(&dir, &host.manifest.id, "token", Some("s3cret")).unwrap();
        assert_eq!(
            request(&mut host, "setting", &json!({"key":"token"})).unwrap(),
            json!(true)
        );
        let asked = answering(&mut host, vec![Verdict::Deny, Verdict::Allow]);
        let url = format!("http://127.0.0.1:{port}/x");
        let other = "http://localhost:9/y";
        assert!(request(&mut host, "http", &json!({"url": other})).is_err());
        assert!(
            request(&mut host, "http", &json!({"url": other}))
                .unwrap_err()
                .contains("запрещён")
        );
        let reply = request(
            &mut host,
            "http",
            &json!({"url": url, "headers": {"Authorization": "Bearer {secret:token}", "X-Other": "{secret:nope}"}}),
        )
        .unwrap();
        assert_eq!(reply["body"], "ok");
        let seen = asked.join().unwrap();
        assert_eq!(
            seen,
            vec!["domain|localhost".to_owned(), "domain|127.0.0.1".to_owned()]
        );
        let sent = server.join().unwrap().to_ascii_lowercase();
        assert!(sent.contains("authorization: bearer s3cret"), "{sent}");
        assert!(sent.contains("x-other: {secret:nope}"), "{sent}");
        assert_eq!(
            grants(&dir),
            vec![
                ("127.0.0.1".to_owned(), true),
                ("localhost".to_owned(), false)
            ]
        );
        forget_grant(&dir, "localhost");
        assert_eq!(grants(&dir).len(), 1);
        let _ = secret_set(&dir, &host.manifest.id, "token", None);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn snap(text: &str, root: Option<PathBuf>) -> Snapshot {
        Snapshot {
            rope: Rope::from_str(text),
            sel: (7, 7),
            path: None,
            syntax: "Text".into(),
            root,
        }
    }

    #[test]
    fn decorations_and_permissions() {
        let mut host = test_host(snap("one\ntwo\nthree", None), std::env::temp_dir());
        request(
            &mut host,
            "decorate",
            &json!({"key":"k","items":[
                {"kind":"highlight","start":2,"end":99,"color":"#ff0000","message":"m"},
                {"kind":"gutter","line":50},
                {"kind":"underline","start":5,"end":4}
            ]}),
        )
        .unwrap();
        let Some(Effect::Decorate(key, items)) = host.effects.pop() else {
            panic!("нет декораций");
        };
        assert_eq!(key, "k");
        assert_eq!(
            (items[0].start, items[0].end, items[0].color),
            (2, 13, Some([255, 0, 0]))
        );
        assert_eq!((items[1].kind, items[1].start), (DecoKind::Gutter, 2));
        assert_eq!((items[2].start, items[2].end), (4, 5));
        for method in ["http", "hosts", "databases", "remote_read", "db_query"] {
            let err =
                request(&mut host, method, &json!({"url":"https://example.com"})).unwrap_err();
            assert!(err.contains("нет разрешения"), "{method}: {err}");
        }
        host.manifest.permissions.push("network".into());
        let err = request(&mut host, "http", &json!({"url":"file:///etc/passwd"})).unwrap_err();
        assert!(err.contains("http"));
    }

    #[test]
    fn command_edits_and_notifies() {
        let mut p = plugin();
        let out = p.send(
            &json!({"method":"command","params":{"id":"x"}}),
            Some(snap("hello world", None)),
        );
        assert_eq!(out.error, None);
        assert_eq!(out.sel, Some((7, 7)));
        assert_eq!(
            out.effects,
            vec![
                Effect::Edit(0..5, "HELLO".into()),
                Effect::Notify("done".into())
            ]
        );
    }

    #[test]
    fn plugin_errors_and_path_escape_are_reported() {
        let dir = std::env::temp_dir().join(format!("tror-wasm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = plugin();
        let out = p.send(
            &json!({"method":"error"}),
            Some(snap("x", Some(dir.clone()))),
        );
        assert_eq!(out.error.as_deref(), Some("boom"));
        let mut host = test_host(snap("x", Some(dir.clone())), dir.clone());
        assert!(request(&mut host, "read_file", &json!({"path":"../secret"})).is_err());
        #[cfg(unix)]
        {
            let outside = std::env::temp_dir().join(format!("tror-out-{}", std::process::id()));
            std::fs::write(&outside, "x").unwrap();
            std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
            let err =
                request(&mut host, "write_file", &json!({"path":"link","text":"y"})).unwrap_err();
            assert!(err.contains("вне"), "{err}");
            assert_eq!(std::fs::read_to_string(&outside).unwrap(), "x");
            std::fs::remove_file(outside).ok();
        }
        std::fs::write(dir.join("a.txt"), "data").unwrap();
        assert_eq!(
            request(&mut host, "read_file", &json!({"path":"a.txt"})).unwrap(),
            json!("data")
        );
        host.manifest.permissions.clear();
        assert!(
            request(&mut host, "read_file", &json!({"path":"a.txt"}))
                .unwrap_err()
                .contains("разрешения")
        );
        request(&mut host, "storage_set", &json!({"key":"k","value":[1,2]})).unwrap();
        assert_eq!(
            request(&mut host, "storage_get", &json!({"key":"k"})).unwrap(),
            json!([1, 2])
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn endless_loop_is_stopped_by_fuel() {
        let mut p = plugin();
        let err = p.send(&json!({"method":"loop"}), None).error.unwrap();
        assert!(err.contains("лимит"), "{err}");
        assert!(
            p.send(&json!({"method":"initialize"}), None)
                .error
                .is_some()
        );
    }

    #[test]
    fn dialogs_panels_and_settings() {
        let dir = std::env::temp_dir().join(format!("tror-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut host = test_host(snap("x", None), dir.clone());
        request(
            &mut host,
            "prompt",
            &json!({"id":"q","title":"Имя?","value":"a"}),
        )
        .unwrap();
        request(
            &mut host,
            "pick",
            &json!({"id":"p","title":"Что?","items":["x","y"]}),
        )
        .unwrap();
        request(
            &mut host,
            "panel",
            &json!({"id":"main","ui":{"type":"text","text":"привет"}}),
        )
        .unwrap();
        assert!(request(&mut host, "panel", &json!({"id":"nope"})).is_err());
        request(&mut host, "show_panel", &json!({"id":"main"})).unwrap();
        assert_eq!(
            host.effects,
            vec![
                Effect::Prompt("q".into(), "Имя?".into(), "a".into()),
                Effect::Pick("p".into(), "Что?".into(), vec!["x".into(), "y".into()]),
                Effect::Panel("main".into(), json!({"type":"text","text":"привет"})),
                Effect::ShowPanel("main".into()),
            ]
        );
        assert_eq!(
            request(&mut host, "setting", &json!({"key":"name"})).unwrap(),
            json!("мир")
        );
        let mut values = settings_of(&dir, &host.manifest);
        values.insert("name".into(), json!("Jozef"));
        save_settings(&dir, &values).unwrap();
        assert_eq!(
            request(&mut host, "setting", &json!({"key":"name"})).unwrap(),
            json!("Jozef")
        );
        assert!(request(&mut host, "setting", &json!({"key":"x"})).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn worker_runs_jobs_in_background() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut worker = Worker::spawn(3, plugin(), tx, super::super::gate::Gate::new().0);
        let woke = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = woke.clone();
        worker.run(Job {
            message: json!({"method":"command","params":{"id":"x"}}),
            snap: Some(snap("hello world", None)),
            doc: Some((7, 2)),
            wake: Box::new(move || flag.store(true, std::sync::atomic::Ordering::SeqCst)),
        });
        assert_eq!(worker.busy, 1);
        let done = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!((done.plugin, done.doc), (3, Some((7, 2))));
        assert_eq!(done.outcome.effects.len(), 2);
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(woke.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn memory_growth_is_limited() {
        let mut p = plugin();
        assert_eq!(p.send(&json!({"method":"grow"}), None).error, None);
    }

    #[test]
    fn replace_keeps_selection_consistent() {
        let mut host = test_host(snap("abcdef", None), PathBuf::new());
        host.snap.as_mut().unwrap().sel = (4, 6);
        request(
            &mut host,
            "replace",
            &json!({"start":1,"end":3,"text":"XYZW"}),
        )
        .unwrap();
        let s = host.snap.as_ref().unwrap();
        assert_eq!(s.rope.to_string(), "aXYZWdef");
        assert_eq!(s.sel, (6, 8));
    }
}

#[cfg(test)]
mod speed {
    #[test]
    #[ignore]
    fn fuel_speed() {
        let mut config = wasmi::Config::default();
        config.consume_fuel(true);
        let engine = wasmi::Engine::new(&config);
        let bytes = wat::parse_str(r#"(module (func (export "f") (loop $l (br $l))))"#).unwrap();
        let module = wasmi::Module::new(&engine, &bytes).unwrap();
        let mut store = wasmi::Store::new(&engine, ());
        store.set_fuel(super::FUEL_PROBE).unwrap();
        let linker = <wasmi::Linker<()>>::new(&engine);
        let inst = linker.instantiate_and_start(&mut store, &module).unwrap();
        let f = inst.get_typed_func::<(), ()>(&store, "f").unwrap();
        let start = std::time::Instant::now();
        let _ = f.call(&mut store, ());
        eprintln!("{} fuel in {:?}", super::FUEL_PROBE, start.elapsed());
    }
}
