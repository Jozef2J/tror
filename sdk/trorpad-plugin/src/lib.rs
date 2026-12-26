use std::alloc::Layout;

pub use serde_json::{self, Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub value: String,
    pub index: Option<usize>,
}

pub trait Plugin: Default + 'static {
    fn command(&mut self, id: &str) -> Result<(), String>;

    fn event(&mut self, _name: &str, _params: &Value) -> Result<(), String> {
        Ok(())
    }

    fn answer(&mut self, _id: &str, _answer: Answer) -> Result<(), String> {
        Ok(())
    }

    fn panel_open(&mut self, _panel: &str) -> Result<(), String> {
        Ok(())
    }

    fn panel_event(&mut self, _panel: &str, _id: &str, _value: &Value) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "trorpad")]
unsafe extern "C" {
    #[link_name = "call"]
    fn host_call(ptr: *const u8, len: usize) -> usize;
    #[link_name = "take"]
    fn host_take(ptr: *mut u8);
}

#[cfg(target_arch = "wasm32")]
fn exchange(message: &[u8]) -> Vec<u8> {
    unsafe {
        let size = host_call(message.as_ptr(), message.len());
        let mut reply = vec![0u8; size];
        host_take(reply.as_mut_ptr());
        reply
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn exchange(_message: &[u8]) -> Vec<u8> {
    r#"{"error":"the plugin is not running inside TrorPad"}"#
        .as_bytes()
        .to_vec()
}

thread_local! {
    static REASON: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub fn request(method: &str, mut params: Value) -> Result<Value, String> {
    if let Some(reason) = REASON.with(|r| r.borrow_mut().take())
        && let Some(map) = params.as_object_mut()
    {
        map.insert("reason".to_owned(), json!(reason));
    }
    let message = serde_json::to_vec(&json!({ "method": method, "params": params }))
        .map_err(|e| e.to_string())?;
    let reply: Value = serde_json::from_slice(&exchange(&message)).map_err(|e| e.to_string())?;
    match reply.get("error") {
        Some(error) => Err(error.as_str().unwrap_or("host error").to_owned()),
        None => Ok(reply.get("ok").cloned().unwrap_or(Value::Null)),
    }
}

pub mod host {
    use super::{Value, json, request};
    use serde::Deserialize;
    use serde::Serialize;
    use serde::de::DeserializeOwned;

    #[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Selection {
        pub start: usize,
        pub end: usize,
        pub anchor: usize,
        pub head: usize,
    }

    impl Selection {
        pub fn is_empty(&self) -> bool {
            self.start == self.end
        }
    }

    #[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
    pub struct Info {
        pub path: Option<String>,
        pub syntax: String,
        pub line: usize,
        pub column: usize,
        pub length: usize,
        pub root: Option<String>,
    }

    fn parse<T: DeserializeOwned>(value: Value) -> Result<T, String> {
        serde_json::from_value(value).map_err(|e| e.to_string())
    }

    fn unit(method: &str, params: Value) -> Result<(), String> {
        request(method, params).map(|_| ())
    }

    pub fn text() -> Result<String, String> {
        parse(request("text", Value::Null)?)
    }

    pub fn selection() -> Result<Selection, String> {
        parse(request("selection", Value::Null)?)
    }

    pub fn info() -> Result<Info, String> {
        parse(request("info", Value::Null)?)
    }

    pub fn selected_text() -> Result<String, String> {
        let sel = selection()?;
        Ok(crate::text::slice(&text()?, sel.start, sel.end).to_owned())
    }

    pub fn replace(start: usize, end: usize, text: &str) -> Result<(), String> {
        unit(
            "replace",
            json!({ "start": start, "end": end, "text": text }),
        )
    }

    pub fn replace_selection(text: &str) -> Result<(), String> {
        let sel = selection()?;
        replace(sel.start, sel.end, text)
    }

    pub fn select(anchor: usize, head: usize) -> Result<(), String> {
        unit("select", json!({ "anchor": anchor, "head": head }))
    }

    pub fn notify(text: &str) -> Result<(), String> {
        unit("notify", json!({ "text": text }))
    }

    pub fn log(text: &str) -> Result<(), String> {
        unit("log", json!({ "text": text }))
    }

    pub fn log_error(text: &str) -> Result<(), String> {
        unit("log", json!({ "text": text, "error": true }))
    }

    pub fn open_tab(title: &str, text: &str) -> Result<(), String> {
        unit("open_tab", json!({ "title": title, "text": text }))
    }

    pub fn read_file(path: &str) -> Result<String, String> {
        parse(request("read_file", json!({ "path": path }))?)
    }

    pub fn write_file(path: &str, text: &str) -> Result<(), String> {
        unit("write_file", json!({ "path": path, "text": text }))
    }

    pub fn prompt(id: &str, title: &str, value: &str) -> Result<(), String> {
        unit(
            "prompt",
            json!({ "id": id, "title": title, "value": value }),
        )
    }

    pub fn pick<S: AsRef<str>>(id: &str, title: &str, items: &[S]) -> Result<(), String> {
        let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
        unit("pick", json!({ "id": id, "title": title, "items": items }))
    }

    pub fn language(id: &str, provider: Value) -> Result<(), String> {
        unit("language", json!({ "id": id, "provider": provider }))
    }

    pub fn panel(id: &str, ui: Value) -> Result<(), String> {
        unit("panel", json!({ "id": id, "ui": ui }))
    }

    pub fn show_panel(id: &str) -> Result<(), String> {
        unit("show_panel", json!({ "id": id }))
    }

    pub fn setting<T: DeserializeOwned>(key: &str) -> Result<T, String> {
        parse(request("setting", json!({ "key": key }))?)
    }

    pub fn storage_get<T: DeserializeOwned>(key: &str) -> Result<Option<T>, String> {
        match request("storage_get", json!({ "key": key }))? {
            Value::Null => Ok(None),
            value => parse(value).map(Some),
        }
    }

    pub fn storage_set<T: Serialize>(key: &str, value: &T) -> Result<(), String> {
        let value = serde_json::to_value(value).map_err(|e| e.to_string())?;
        unit("storage_set", json!({ "key": key, "value": value }))
    }

    #[derive(Debug, Clone, Default, Serialize)]
    pub struct Decoration {
        pub kind: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub start: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub end: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub line: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub color: Option<String>,
        pub message: String,
    }

    impl Decoration {
        pub fn highlight(start: usize, end: usize) -> Self {
            Self {
                kind: "highlight",
                start: Some(start),
                end: Some(end),
                ..Self::default()
            }
        }

        pub fn underline(start: usize, end: usize) -> Self {
            Self {
                kind: "underline",
                start: Some(start),
                end: Some(end),
                ..Self::default()
            }
        }

        pub fn after_line(line: usize) -> Self {
            Self { kind: "after_line", line: Some(line), ..Self::default() }
        }

        pub fn gutter(line: usize) -> Self {
            Self {
                kind: "gutter",
                line: Some(line),
                ..Self::default()
            }
        }

        pub fn color(mut self, hex: &str) -> Self {
            self.color = Some(hex.to_owned());
            self
        }

        pub fn message(mut self, text: &str) -> Self {
            self.message = text.to_owned();
            self
        }
    }

    pub fn decorate(key: &str, items: &[Decoration]) -> Result<(), String> {
        unit("decorate", json!({ "key": key, "items": items }))
    }

    pub fn clear_decorations(key: &str) -> Result<(), String> {
        decorate(key, &[])
    }

    #[derive(Debug, Clone, Deserialize)]
    pub struct Response {
        pub status: u16,
        pub body: String,
    }

    pub fn http(
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Result<Response, String> {
        let headers: serde_json::Map<String, Value> = headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), json!(v)))
            .collect();
        parse(request(
            "http",
            json!({ "method": method, "url": url, "headers": headers, "body": body }),
        )?)
    }

    pub fn get(url: &str) -> Result<Response, String> {
        http("GET", url, &[], None)
    }

    pub fn http_timeout(
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
        seconds: u64,
    ) -> Result<Response, String> {
        let headers: serde_json::Map<String, Value> = headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), json!(v)))
            .collect();
        parse(request(
            "http",
            json!({ "method": method, "url": url, "headers": headers, "body": body, "timeout": seconds }),
        )?)
    }

    pub fn status(text: &str, tip: &str) -> Result<(), String> {
        request("status", json!({ "text": text, "tip": tip, "icon": "" })).map(|_| ())
    }

    pub fn peek(spec: Value) -> Result<(), String> {
        request("peek", spec).map(|_| ())
    }

    #[derive(Deserialize, Debug, PartialEq, Eq)]
    pub struct SourceEntry {
        pub name: String,
        pub directory: bool,
    }

    #[derive(Deserialize, Debug, PartialEq, Eq)]
    pub struct SourceList {
        pub entries: Vec<SourceEntry>,
        pub truncated: bool,
    }

    #[derive(Debug, Clone)]
    pub struct Sources {
        context: u64,
    }

    impl Sources {
        pub fn current() -> Result<Self, String> {
            if api() < 12 {
                return Err("Update TrorPad to 0.65.1 or later".into());
            }
            let context = parse(request("source_context", json!({}))?)?;
            Ok(Self { context })
        }

        pub fn list(&self, path: &str) -> Result<SourceList, String> {
            parse(request(
                "source_list",
                json!({ "context": self.context, "path": path }),
            )?)
        }

        pub fn read(&self, path: &str) -> Result<String, String> {
            parse(request(
                "source_read",
                json!({ "context": self.context, "path": path }),
            )?)
        }

        pub fn open(&self, path: &str, line: usize) -> Result<(), String> {
            if line == 0 {
                return Err("Line numbers start at one".into());
            }
            unit(
                "source_open",
                json!({ "context": self.context, "path": path, "line": line }),
            )
        }
    }

    pub fn open_file(path: &str) -> Result<(), String> {
        request("open_file", json!({ "path": path })).map(|_| ())
    }

    pub fn api() -> u32 {
        super::request("api", json!({}))
            .ok()
            .and_then(|v| v.as_u64())
            .unwrap_or(1) as u32
    }

    pub fn because(reason: &str) {
        super::REASON.with(|r| *r.borrow_mut() = Some(reason.to_owned()));
    }

    #[derive(Debug, Clone, Deserialize)]
    pub struct Output {
        pub code: i32,
        pub stdout: String,
        pub stderr: String,
        #[serde(default)]
        pub timeout: bool,
    }

    pub fn worktrees(params: Value) -> Result<Value, String> {
        request("scm_worktree", params)
    }

    pub fn git(args: &[&str]) -> Result<Output, String> {
        parse(request("git", json!({ "args": args }))?)
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct Login {
        pub url: String,
        pub user: String,
        pub secret: String,
    }

    pub fn git_as(args: &[&str], login: &Login) -> Result<Output, String> {
        parse(request("git", json!({ "args": args, "login": login }))?)
    }

    pub fn git_clone(
        url: &str,
        name: &str,
        dir: &str,
        login: Option<&Login>,
    ) -> Result<String, String> {
        let reply = request(
            "git_clone",
            json!({ "url": url, "name": name, "dir": dir, "login": login }),
        )?;
        Ok(reply["path"].as_str().unwrap_or_default().to_owned())
    }

    pub fn clone_dir() -> Result<String, String> {
        request("clone_dir", json!({})).map(|v| v.as_str().unwrap_or_default().to_owned())
    }

    pub fn open_folder(path: &str) -> Result<(), String> {
        request("open_folder", json!({ "path": path })).map(|_| ())
    }

    pub fn open_url(url: &str) -> Result<(), String> {
        request("open_url", json!({ "url": url })).map(|_| ())
    }

    pub fn open_doc(uri: &str, name: &str, label: &str, text: &str) -> Result<(), String> {
        request(
            "open_doc",
            json!({ "uri": uri, "name": name, "label": label, "text": text }),
        )
        .map(|_| ())
    }

    pub fn secret_clear(key: &str) -> Result<(), String> {
        request("secret_clear", json!({ "key": key })).map(|_| ())
    }

    pub fn exec(target: &str, command: &str) -> Result<Output, String> {
        parse(request(
            "exec",
            json!({ "target": target, "command": command }),
        )?)
    }

    #[derive(Debug, Clone, Deserialize)]
    pub struct HostProfile {
        pub name: String,
        pub protocol: String,
        pub host: String,
        pub directory: String,
    }

    pub fn hosts() -> Result<Vec<HostProfile>, String> {
        parse(request("hosts", json!({}))?)
    }

    #[derive(Debug, Clone, Deserialize)]
    pub struct RemoteEntry {
        pub name: String,
        pub dir: bool,
        pub size: u64,
        pub mtime: Option<u64>,
    }

    pub fn remote_list(profile: &str, path: &str) -> Result<Vec<RemoteEntry>, String> {
        parse(request(
            "remote_list",
            json!({ "profile": profile, "path": path }),
        )?)
    }

    pub fn remote_read(profile: &str, path: &str) -> Result<String, String> {
        parse(request(
            "remote_read",
            json!({ "profile": profile, "path": path }),
        )?)
    }

    pub fn remote_write(profile: &str, path: &str, text: &str) -> Result<(), String> {
        unit(
            "remote_write",
            json!({ "profile": profile, "path": path, "text": text }),
        )
    }

    #[derive(Debug, Clone, Deserialize)]
    pub struct DatabaseProfile {
        pub name: String,
        pub kind: String,
    }

    pub fn databases() -> Result<Vec<DatabaseProfile>, String> {
        parse(request("databases", json!({}))?)
    }

    #[derive(Debug, Clone, Deserialize)]
    pub struct QueryResult {
        pub columns: Vec<String>,
        pub rows: Vec<Vec<Option<String>>>,
        pub affected: u64,
        pub truncated: bool,
    }

    pub fn db_query(profile: &str, sql: &str) -> Result<QueryResult, String> {
        parse(request(
            "db_query",
            json!({ "profile": profile, "sql": sql }),
        )?)
    }
}

pub mod text {
    pub fn byte_of(text: &str, char_index: usize) -> usize {
        text.char_indices()
            .nth(char_index)
            .map_or(text.len(), |(byte, _)| byte)
    }

    pub fn slice(text: &str, start: usize, end: usize) -> &str {
        let (start, end) = (start.min(end), start.max(end));
        let from = byte_of(text, start);
        let to = from + byte_of(&text[from..], end - start);
        &text[from..to]
    }

    pub fn lines_span(text: &str, start: usize, end: usize) -> (usize, usize) {
        let chars: Vec<char> = text.chars().collect();
        let (start, mut end) = (
            start.min(end).min(chars.len()),
            start.max(end).min(chars.len()),
        );
        if end > start && chars[end - 1] == '\n' {
            end -= 1;
        }
        let mut from = start;
        while from > 0 && chars[from - 1] != '\n' {
            from -= 1;
        }
        let mut to = end;
        while to < chars.len() && chars[to] != '\n' {
            to += 1;
        }
        if to > from && chars[to - 1] == '\r' {
            to -= 1;
        }
        (from, to)
    }

    pub fn chars(text: &str) -> usize {
        text.chars().count()
    }
}

pub mod ui {
    use super::{Value, json};

    pub fn column(children: Vec<Value>) -> Value {
        json!({ "type": "column", "children": children })
    }

    pub fn row(children: Vec<Value>) -> Value {
        json!({ "type": "row", "children": children })
    }

    pub fn heading(text: &str) -> Value {
        json!({ "type": "heading", "text": text })
    }

    pub fn text(text: &str) -> Value {
        json!({ "type": "text", "text": text })
    }

    pub fn strong(text: &str) -> Value {
        json!({ "type": "text", "text": text, "strong": true })
    }

    pub fn small(text: &str) -> Value {
        json!({ "type": "text", "text": text, "small": true })
    }

    pub fn code(text: &str) -> Value {
        json!({ "type": "code", "text": text })
    }

    pub fn button(id: &str, text: &str) -> Value {
        json!({ "type": "button", "id": id, "text": text })
    }

    pub fn primary(id: &str, text: &str) -> Value {
        json!({ "type": "button", "id": id, "text": text, "primary": true })
    }

    pub fn input(id: &str, value: &str, hint: &str) -> Value {
        json!({ "type": "input", "id": id, "value": value, "hint": hint })
    }

    pub fn multiline(id: &str, value: &str) -> Value {
        json!({ "type": "input", "id": id, "value": value, "multiline": true })
    }

    pub fn checkbox(id: &str, text: &str, value: bool) -> Value {
        json!({ "type": "checkbox", "id": id, "text": text, "value": value })
    }

    pub fn select<S: AsRef<str>>(id: &str, value: &str, options: &[S]) -> Value {
        let options: Vec<&str> = options.iter().map(AsRef::as_ref).collect();
        json!({ "type": "select", "id": id, "value": value, "options": options })
    }

    pub fn list<S: AsRef<str>>(id: &str, items: &[S], selected: Option<usize>) -> Value {
        let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
        json!({ "type": "list", "id": id, "items": items, "selected": selected })
    }

    pub fn progress(value: f32) -> Value {
        json!({ "type": "progress", "value": value })
    }

    pub fn separator() -> Value {
        json!({ "type": "separator" })
    }

    pub fn space(size: f32) -> Value {
        json!({ "type": "space", "size": size })
    }

    pub fn chat(mut spec: Value) -> Value {
        spec["type"] = json!("chat");
        spec
    }

    pub fn scm(mut spec: Value) -> Value {
        spec["type"] = json!("scm");
        spec
    }

    pub fn connect(mut spec: Value) -> Value {
        spec["type"] = json!("connect");
        spec
    }

    pub fn repos(mut spec: Value) -> Value {
        spec["type"] = json!("repos");
        spec
    }

    pub fn remote(mut spec: Value) -> Value {
        spec["type"] = json!("remote");
        spec
    }

    pub fn table<S: AsRef<str>>(
        id: &str,
        columns: &[S],
        rows: Vec<Vec<String>>,
        selected: Option<usize>,
    ) -> Value {
        let columns: Vec<&str> = columns.iter().map(AsRef::as_ref).collect();
        json!({ "type": "table", "id": id, "columns": columns, "rows": rows, "selected": selected })
    }

    pub fn node(id: &str, label: &str, children: Vec<Value>) -> Value {
        json!({ "id": id, "label": label, "children": children })
    }

    pub fn tree(id: &str, items: Vec<Value>, selected: Option<&str>) -> Value {
        json!({ "type": "tree", "id": id, "items": items, "selected": selected })
    }
}

fn layout(len: usize) -> Layout {
    Layout::from_size_align(len.max(1), 1).unwrap_or(Layout::new::<u8>())
}

#[doc(hidden)]
pub fn __alloc(len: usize) -> *mut u8 {
    unsafe { std::alloc::alloc(layout(len)) }
}

/// # Safety
/// `ptr` должен быть получен из `__alloc(len)` с тем же `len`.
#[doc(hidden)]
pub unsafe fn __free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        unsafe { std::alloc::dealloc(ptr, layout(len)) }
    }
}

fn dispatch<T: Plugin>(slot: &mut Option<T>, bytes: &[u8]) -> Result<(), String> {
    let message: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let string = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    if method == "initialize" {
        std::panic::set_hook(Box::new(|info| {
            let _ = host::log_error(&format!("panic: {info}"));
        }));
        *slot = Some(T::default());
        return Ok(());
    }
    let plugin = slot.as_mut().ok_or("plugin is not initialized")?;
    match method {
        "command" => plugin.command(&string("id")),
        "event" => match string("name").as_str() {
            "answer" => plugin.answer(
                &string("id"),
                Answer {
                    value: string("value"),
                    index: params
                        .get("index")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize),
                },
            ),
            "panel_open" => plugin.panel_open(&string("panel")),
            "panel" => plugin.panel_event(
                &string("panel"),
                &string("id"),
                params.get("value").unwrap_or(&Value::Null),
            ),
            name => plugin.event(name, &params),
        },
        other => Err(format!("unknown method \"{other}\"")),
    }
}

/// # Safety
/// `ptr..ptr+len` должен быть читаемой памятью модуля.
#[doc(hidden)]
pub unsafe fn __handle<T: Plugin>(slot: &mut Option<T>, ptr: *const u8, len: usize) -> u64 {
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let Err(error) = dispatch(slot, bytes) else {
        return 0;
    };
    let reply = serde_json::to_vec(&json!({ "error": error })).unwrap_or_default();
    let out = __alloc(reply.len());
    unsafe { std::ptr::copy_nonoverlapping(reply.as_ptr(), out, reply.len()) };
    ((out as usize as u64) << 32) | reply.len() as u64
}

#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        ::std::thread_local! {
            static __TRORPAD_PLUGIN: ::std::cell::RefCell<::std::option::Option<$plugin>> =
                const { ::std::cell::RefCell::new(::std::option::Option::None) };
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn trorpad_alloc(len: usize) -> *mut u8 {
            $crate::__alloc(len)
        }

        /// # Safety
        /// Вызывается только хостом TrorPad.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn trorpad_free(ptr: *mut u8, len: usize) {
            unsafe { $crate::__free(ptr, len) }
        }

        /// # Safety
        /// Вызывается только хостом TrorPad.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn trorpad_handle(ptr: *const u8, len: usize) -> u64 {
            __TRORPAD_PLUGIN.with_borrow_mut(|slot| unsafe { $crate::__handle(slot, ptr, len) })
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_listing_and_older_host() {
        let list: host::SourceList = serde_json::from_value(json!({
            "entries": [{"name":"theme","directory":true}],
            "truncated":true
        }))
        .unwrap();
        assert!(list.truncated);
        assert!(list.entries[0].directory);
        assert_eq!(list.entries[0].name, "theme");
        assert!(host::Sources::current().unwrap_err().contains("0.65.1"));
    }

    #[derive(Default)]
    struct Probe {
        seen: Vec<String>,
    }

    impl Plugin for Probe {
        fn command(&mut self, id: &str) -> Result<(), String> {
            self.seen.push(id.to_owned());
            if id == "bad" {
                Err("нельзя".into())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn dispatch_routes_commands_and_reports_errors() {
        let mut slot: Option<Probe> = None;
        assert!(dispatch(&mut slot, br#"{"method":"command","params":{"id":"a"}}"#).is_err());
        dispatch(&mut slot, br#"{"method":"initialize","params":{}}"#).unwrap();
        dispatch(&mut slot, br#"{"method":"command","params":{"id":"a"}}"#).unwrap();
        assert_eq!(
            dispatch(&mut slot, br#"{"method":"command","params":{"id":"bad"}}"#),
            Err("нельзя".into())
        );
        assert!(
            dispatch(&mut slot, br#"{"method":"x"}"#)
                .unwrap_err()
                .contains("x")
        );
        assert_eq!(slot.unwrap().seen, ["a", "bad"]);
    }

    #[test]
    fn lines_span_expands_to_whole_lines() {
        let t = "один\nдва\r\nтри\n";
        assert_eq!(text::lines_span(t, 6, 6), (5, 8));
        assert_eq!(text::lines_span(t, 1, 10), (0, 8));
        assert_eq!(text::lines_span(t, 1, 11), (0, 13));
        assert_eq!(text::lines_span(t, 0, 5), (0, 4));
        assert_eq!(text::slice(t, 5, 8), "два");
        assert_eq!(text::slice("абв", 1, 9), "бв");
    }
}
