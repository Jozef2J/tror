mod scm;
mod sources;
pub(crate) use sources::source_path;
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
const API: u32 = 14;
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
    #[serde(default)]
    pub min_trorpad: String,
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
    pub assistant: Option<super::assistant::Permit>,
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
    ScmPair(PathBuf, String, Option<String>),
    MergeText(PathBuf, String, String),
    Prompt(String, String, String),
    Pick(String, String, Vec<String>),
    Panel(String, Value),
    Language(String, Value),
    ShowPanel(String),
    Decorate(String, Vec<Decoration>),
    Status(String, String, String),
    Peek(Value),
    OpenFile(PathBuf),
    OpenSource(String, usize),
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

fn http(params: &Value, reveal: &dyn Fn(&str) -> String, reviewed: bool) -> Result<Value, String> {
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
    let mut builder = ureq::Agent::config_builder();
    if reviewed { builder = builder.max_redirects(0); }
    let agent: ureq::Agent = builder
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
    let body = params.get("body").and_then(Value::as_str).map(|s| if reviewed { s.to_owned() } else { reveal(s) });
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
    turns: super::assistant::Turns,
    context: sources::Context,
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

impl Snapshot {
    fn restrict(&mut self) {
        use super::assistant::{Scope, mask};
        self.root = None;
        self.path = self
            .path
            .as_deref()
            .map(|p| mask(p.rsplit(['/', '\\']).next().unwrap_or_default()));
        let scope = self.assistant.as_ref().and_then(|p| p.scope);
        let len = self.rope.len_chars();
        let range = match scope {
            Some(Scope::File) => 0..len,
            Some(Scope::Selection) => {
                self.sel.0.min(self.sel.1)..self.sel.0.max(self.sel.1).min(len)
            }
            _ => 0..0,
        };
        let end = range.end.min(range.start.saturating_add(150_001));
        let code = self
            .rope
            .get_slice(range.start..end)
            .map(|s| mask(&s.to_string()))
            .unwrap_or_default();
        self.rope = Rope::from_str(&code);
        self.sel = if scope == Some(Scope::Selection) {
            (0, self.rope.len_chars())
        } else {
            (0, 0)
        };
    }
}
impl Host {
    fn assistant_http(&mut self, params: &Value) -> Result<Value, String> {
        use super::gate::{Question, Verdict};
        let blocked =
            || tr!("Запрос ассистента заблокирован. Проверьте профиль и содержимое.").to_owned();
        let permit = self
            .snap
            .as_ref()
            .and_then(|s| s.assistant.as_ref())
            .cloned()
            .ok_or_else(blocked)?;
        let url = params["url"].as_str().ok_or_else(blocked)?;
        let uri = url.parse::<ureq::http::Uri>().map_err(|_| blocked())?;
        if !permit.enabled
            || uri.authority().is_none_or(|a| a.as_str().contains('@'))
            || uri.query().is_some()
            || url.contains(['{', '}', '#'])
            || super::assistant::mask(url) != url
        {
            return Err(blocked());
        }
        let method = params["method"].as_str().unwrap_or_default();
        if method == "GET" && uri.path().ends_with("/models") && params["body"].is_null() {
            self.reach(url)?;
            return http(params, &|s| self.reveal(s), true);
        }
        if method != "POST"
            || !(uri.path().ends_with("/messages") || uri.path().ends_with("/chat/completions"))
        {
            return Err(blocked());
        }
        let raw = params["body"].as_str().ok_or_else(blocked)?;
        let preview = self.turns.preview(&permit, url, raw)?;
        self.reach(url)?;
        let user = preview.messages.last().ok_or_else(blocked)?.1.clone();
        let mut clean = params.clone();
        clean["body"] = Value::String(preview.body.clone());
        let gate = self.gate.as_ref().ok_or_else(blocked)?;
        if gate.ask(
            &self.manifest.name,
            Question::Assistant(preview),
            self.wake.as_deref(),
        ) != Verdict::Allow
        {
            return Err(tr!("отклонено пользователем").into());
        }
        self.context.check()?;
        let response = http(&clean, &|s| self.reveal(s), true)?;
        self.turns.remember(&permit, url, &user, &response);
        Ok(response)
    }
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
            context: self.context.clone(),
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
    host.context.check()?;
    if host.manifest.id == "assistant" && matches!(method, "replace" | "select") {
        return Err(tr!("Вставка требует подтверждения в редакторе.").into());
    }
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
            | "scm_merge" | "scm_rebase" | "scm_pair"
            | "scm_worktree" | "scm_patch"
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
        "language" => {
            allowed(host, "lsp")?;
            let spec = &params["provider"];
            let valid = |key: &str, allowed: &[&str]| {
                spec[key].as_array().is_some_and(|values| {
                    !values.is_empty() && values.len() <= 32 && values.iter().all(|v| {
                        v.as_str().is_some_and(|s| allowed.contains(&s))
                    })
                })
            };
            let local=spec["server"]=="local";
            let accepted=if local {
                 valid("extensions",&["php","php3","php4","php5","php7","php8","phtml","js","jsx","ts","tsx","mjs","cjs","py","pyi","html","htm","css","less","scss","json","jsonc"]) && valid("triggers",&["->","?->","::",".","<",":"])
            } else {
                !(spec["server"] != "intelephense"
                || !valid("extensions", &["php", "phtml", "php3", "php4", "php5", "php7", "php8", "inc", "phps"])
                || !valid("triggers", &["->", "::", "?->", "\\"])
                )
            };
            if !accepted || !matches!(spec["page"].as_str(), Some("resume" | "diagnostics" | "complete" | "define" | "settings"))
            {
                return Err(tr!("Неизвестный профиль языкового сервера").into());
            }
            host.effects.push(Effect::Language(s("id"), spec.clone()));
            Ok(Value::Null)
        }
        "source_context" | "source_list" | "source_read" | "source_open" => {
            allowed(host, "sources")?;
            sources::request(host, method, params)
        }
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
            if host.manifest.id == "assistant" { return host.assistant_http(params); }
            host.reach(&s("url"))?;
            http(params, &|text| host.reveal(text), false)
        }
        "git" | "scm_merge" | "scm_rebase" | "scm_pair" | "scm_worktree" | "scm_patch" => {
            allowed(host,"git")?;
            scm::request(host,method,params)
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
                    "after_line" => DecoKind::AfterLine,
                    _ => DecoKind::Highlight,
                };
                let num = |k: &str| item.get(k).and_then(Value::as_u64).map(|v| v as usize);
                let (start, end) = if matches!(kind,DecoKind::Gutter | DecoKind::AfterLine) {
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
        "open_file" if allowed(host, "sources").is_ok() && allowed(host, "fs").is_err() => {
            let context = sources::request(host, "source_context", &Value::Null)?;
            sources::request(
                host,
                "source_open",
                &json!({"context":context,"path":s("path"),"line":1}),
            )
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
    fn relocate(mut self, dir: &Path) -> Self {
        self.dir = dir.to_owned();
        self.store.data_mut().dir = dir.to_owned();
        self
    }

    pub fn load(dir: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(dir.join("plugin.json")).map_err(|e| e.to_string())?;
        let manifest =
            localize_now(serde_json::from_str(&text).map_err(|e| format!("plugin.json: {e}"))?);
        if !super::compatible(&manifest.min_trorpad) {
            return Err(tf!("Нужен TrorPad {}", "Requires TrorPad {}", manifest.min_trorpad));
        }
        let bytes = std::fs::read(dir.join(&manifest.wasm))
            .map_err(|e| format!("{}: {e}", manifest.wasm))?;
        let mut loaded = Self::from_bytes(manifest, dir.to_path_buf(), &bytes)?;
        let init = json!({"method": "initialize", "params": {"api": API, "app": env!("CARGO_PKG_VERSION")}});
        match loaded.send(&init, None).error {
            Some(_) => Err(tf!(
                "ошибка запуска плагина (initialize, API {API})",
                "plugin startup failed (initialize, API {API})"
            )),
            None => Ok(loaded),
        }
    }

    fn from_bytes(manifest: Manifest, dir: PathBuf, bytes: &[u8]) -> Result<Self, String> {
        let engine = engine();
        let module = Module::new(&engine, bytes).map_err(|e| e.to_string())?;
        let host = Host {
            turns: Default::default(),
            context: Default::default(),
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
        jobs: std::sync::mpsc::Receiver<(Job, sources::Context)>,
        done: std::sync::mpsc::Sender<Done>,
        gate: super::gate::Gate,
    ) {
        self.store.data_mut().gate = Some(gate);
        self.store.data_mut().early = Some((plugin, done.clone()));
        for (job, context) in jobs {
            let started = std::time::Instant::now();
            self.store.data_mut().wake = Some(job.wake);
            self.store.data_mut().context = context.clone();
            let outcome = if context.valid() {
                self.send(&job.message, job.snap)
            } else {
                Outcome::default()
            };
            let wake = self.store.data_mut().wake.take();
            let sent = done.send(Done {
                context,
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
        self.send_with_fuel(message, snap, FUEL)
    }

    fn send_with_fuel(&mut self, message: &Value, snap: Option<Snapshot>, fuel: u64) -> Outcome {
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
        let mut snap = snap;
        if self.store.data().manifest.id == "assistant" && let Some(s) = &mut snap {
            s.restrict();
        }
        self.store.data_mut().snap = snap;
        self.store.data_mut().effects.clear();
        let result = self
            .store
            .set_fuel(fuel)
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
        if out_len > 1 << 20 {
            return Err(tr!("Ответ плагина больше 1 МиБ.").into());
        }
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
    context: sources::Context,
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
    tx: std::sync::mpsc::Sender<(Job, sources::Context)>,
    context: sources::Context,
    root: Option<PathBuf>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.context.renew();
    }
}

impl Worker {
    pub(super) fn spawn(
        plugin: usize,
        loaded: Loaded,
        done: std::sync::mpsc::Sender<Done>,
        gate: super::gate::Gate,
    ) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let manifest = loaded.manifest.clone();
        let dir = loaded.dir.clone();
        std::thread::spawn(move || loaded.serve(plugin, rx, done, gate));
        Self {
            manifest,
            dir,
            broken: None,
            busy: 0,
            context: Default::default(),
            root: None,
            tx,
        }
    }

    pub(super) fn run(&mut self, job: Job) {
        self.observe(job.snap.as_ref().and_then(|snap| snap.root.as_deref()));
        let params = &job.message["params"];
        if self.manifest.permissions.iter().any(|p| p == "sources")
            && params["id"] == "cancel_sources"
            && (job.message["method"] == "command" || params["name"] == "panel")
        {
            self.context.renew();
        }
        if self.tx.send((job, self.context.clone())).is_ok() {
            self.busy += 1;
        }
    }

    pub(super) fn observe(&mut self, root: Option<&Path>) {
        if self.root.as_deref() != root && self.manifest.permissions.iter().any(|p| p == "sources") {
            self.context.renew();
            self.root = root.map(Path::to_owned);
        }
    }

    pub fn wants(&self, event: &str) -> bool {
        self.manifest.events.iter().any(|e| e == event)
    }

    pub(super) fn finish(&mut self, done: &Done) -> bool {
        if !done.outcome.partial {
            self.busy = self.busy.saturating_sub(1);
        }
        if done.outcome.broken {
            self.broken = done.outcome.error.clone();
        }
        done.context.valid()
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
            "{} {} ({}) · API {API} · TrorPad {}",
            self.manifest.name, self.manifest.version, self.manifest.id, env!("CARGO_PKG_VERSION")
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
    load_enabled(dir, &[], None)
}

pub(super) fn load_enabled(
    dir: &Path,
    off: &[String],
    mut prepared: Option<(PathBuf, Loaded)>,
) -> (Vec<Loaded>, Vec<String>) {
    let mut loaded = Vec::new();
    let mut errors = Vec::new();
    let dirs: Vec<PathBuf> = manifests(dir)
        .into_iter()
        .filter(|(_, m)| !m.as_ref().is_ok_and(|m| off.contains(&m.id)))
        .map(|(d, _)| d)
        .collect();
    for dir in dirs {
        let result = if let Some((_, plugin)) = prepared.take_if(|(target, _)| *target == dir) {
            Ok(plugin.relocate(&dir))
        } else {
            Loaded::load(&dir)
        };
        match result {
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
mod tests;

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

#[cfg(test)]
mod source_tests;
