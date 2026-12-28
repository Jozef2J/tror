use crate::plugins::gate::{Ask, Gate, Question, Verdict};
use eframe::egui;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PORT: u16 = 41783;
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const LIMIT: usize = 2 << 20;

enum Call {
    Tabs(Sender<Value>),
    Text(String, Sender<Option<String>>),
    Apply(String, String, Sender<Result<String, String>>),
    Done(crate::app::plugins::Activity),
}

#[derive(Default)]
struct Shared {
    key: String,
    root: Option<PathBuf>,
    client: Option<String>,
    session: HashSet<String>,
    open: Vec<(u64, TcpStream)>,
}

pub(in crate::app) struct Server {
    stop: Arc<AtomicBool>,
    accept: Option<std::thread::JoinHandle<()>>,
    calls: Receiver<Call>,
    asks: Receiver<Ask>,
    shared: Arc<Mutex<Shared>>,
}

#[derive(Clone)]
struct Link {
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    calls: Sender<Call>,
    gate: Gate,
    wake: egui::Context,
}

fn key_path() -> Option<PathBuf> {
    eframe::storage_dir("Tror").map(|d| d.join("mcp.json"))
}

fn key(renew: bool) -> Result<String, String> {
    let path = key_path().ok_or(tr!("нет папки данных"))?;
    if !renew
        && let Some(key) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v["key"].as_str().map(str::to_owned))
            .filter(|k| k.len() >= 32)
    {
        return Ok(key);
    }
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = json!({"port": PORT, "key": key}).to_string();
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(key)
}

impl Server {
    fn start(wake: egui::Context) -> Result<Self, String> {
        let key = key(false)?;
        let listener = TcpListener::bind(("127.0.0.1", PORT)).map_err(|e| {
            tf!(
                "порт {PORT} занят или недоступен: {e}",
                "port {PORT} is busy or unavailable: {e}"
            )
        })?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Shared {
            key,
            ..Shared::default()
        }));
        let (calls_tx, calls) = channel();
        let (gate, asks) = Gate::new();
        let link = Link {
            stop: stop.clone(),
            shared: shared.clone(),
            calls: calls_tx,
            gate,
            wake,
        };
        let stopping = stop.clone();
        let accept = std::thread::spawn(move || {
            let mut count = 0u64;
            while !stopping.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let link = link.clone();
                        count += 1;
                        let id = count;
                        if let Ok(copy) = stream.try_clone() {
                            link.shared
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .open
                                .push((id, copy));
                        }
                        std::thread::spawn(move || {
                            serve(stream, &link);
                            link.shared
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .open
                                .retain(|(n, _)| *n != id);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(500)),
                }
            }
        });
        Ok(Self {
            stop,
            accept: Some(accept),
            calls,
            asks,
            shared,
        })
    }

    fn follow(&self, root: Option<&Path>) {
        let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if shared.root.as_deref() != root {
            shared.root = root.map(Path::to_path_buf);
        }
    }

    fn renew(&self, key: String) {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).key = key;
    }

    fn client(&self) -> Option<String> {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .client
            .clone()
            .filter(|c| !c.is_empty())
    }

    fn next_call(&self) -> Option<Call> {
        self.calls.try_recv().ok()
    }

    fn next_ask(&self) -> Option<Ask> {
        self.asks.try_recv().ok()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        let open = std::mem::take(&mut self.shared.lock().unwrap_or_else(|e| e.into_inner()).open);
        for (_, stream) in open {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn serve(stream: TcpStream, link: &Link) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(300)));
    let Ok(writer) = stream.try_clone() else {
        return;
    };
    let mut writer = writer;
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.split_whitespace();
        let (method, target) = (
            parts.next().unwrap_or_default().to_owned(),
            parts.next().unwrap_or_default().to_owned(),
        );
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 {
                return;
            }
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
            }
        }
        let get = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.as_str())
        };
        let length: usize = get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if length > LIMIT {
            let _ = respond(&mut writer, 413, "");
            return;
        }
        let mut body = vec![0u8; length];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let origin_ok = get("origin")
            .is_none_or(|o| o.starts_with("http://127.0.0.1") || o.starts_with("http://localhost"));
        if link.stop.load(Ordering::Relaxed) {
            let _ = respond(&mut writer, 503, "");
            return;
        }
        let key = link
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .key
            .clone();
        let auth_ok = get("authorization")
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|k| !key.is_empty() && k.trim() == key);
        let path = target.split('?').next().unwrap_or_default();
        let (status, text) = if !origin_ok {
            (403, String::new())
        } else if path != "/mcp" {
            (404, String::new())
        } else if !auth_ok {
            (401, String::new())
        } else if method == "POST" {
            match serde_json::from_slice::<Value>(&body) {
                Ok(Value::Array(batch)) => {
                    let out: Vec<Value> = batch.iter().filter_map(|m| answer(m, link)).collect();
                    if out.is_empty() {
                        (202, String::new())
                    } else {
                        (200, Value::Array(out).to_string())
                    }
                }
                Ok(message) => match answer(&message, link) {
                    Some(reply) => (200, reply.to_string()),
                    None => (202, String::new()),
                },
                Err(e) => (
                    400,
                    json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}}).to_string(),
                ),
            }
        } else if method == "DELETE" {
            (200, String::new())
        } else {
            (405, String::new())
        };
        if respond(&mut writer, status, &text).is_err() {
            return;
        }
    }
}

fn respond(writer: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "Payload Too Large",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}\r\n",
        body.len(),
        if status == 405 {
            "Allow: POST, DELETE\r\n"
        } else {
            ""
        }
    );
    writer.write_all(head.as_bytes())?;
    writer.write_all(body.as_bytes())?;
    writer.flush()
}

fn answer(message: &Value, link: &Link) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message["method"].as_str().unwrap_or_default();
    let params = &message["params"];
    let result = match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&VERSIONS[0]);
            let client = params["clientInfo"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            link.shared.lock().unwrap_or_else(|e| e.into_inner()).client = Some(client);
            link.wake.request_repaint();
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "trorpad", "version": env!("CARGO_PKG_VERSION")},
                "instructions": tr!("TrorPad — редактор кода. Инструменты дают доступ к открытым вкладкам, папке проекта, серверам, базам данных, консоли и Git. Изменения файлов, работа с серверами, базами, командами и изменения в Git выполняются только после подтверждения пользователя в окне TrorPad; в параметре reason кратко объясните, зачем нужно действие."),
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            let args = &params["arguments"];
            let mut detail = String::new();
            let outcome = call(name, args, link, &mut detail);
            report(name, args, &outcome, detail, link);
            let subject: String = ["path", "location", "host", "database", "target", "query"]
                .iter()
                .find_map(|k| args[*k].as_str().filter(|v| !v.is_empty()))
                .map(str::to_owned)
                .or_else(|| {
                    args["args"].as_array().map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                })
                .unwrap_or_default()
                .chars()
                .take(120)
                .collect();
            crate::system::trace::line(
                match &outcome {
                    Ok(_) => format!("[MCP] {name} {subject}"),
                    Err(e) => format!(
                        "[MCP] {name} {subject}: {}",
                        e.chars().take(200).collect::<String>()
                    ),
                },
                false,
            );
            let (text, error) = match outcome {
                Ok(text) => (text, false),
                Err(e) => (e, true),
            };
            Ok(json!({"content": [{"type": "text", "text": text}], "isError": error}))
        }
        _ => Err(json!({"code": -32601, "message": format!("unknown method {method}")})),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    })
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required},
    })
}

fn tools() -> Vec<Value> {
    let reason = json!({"type": "string", "description": "Why this is needed; shown to the user in the confirmation window"});
    vec![
        tool(
            "project_info",
            "Project folder of TrorPad and the open tabs.",
            json!({}),
            &[],
        ),
        tool(
            "list_tabs",
            "Open tabs: title, file location, unsaved changes.",
            json!({}),
            &[],
        ),
        tool(
            "read_tab",
            "Text of an open tab, including unsaved changes. Without location: the active tab.",
            json!({"location": {"type": "string", "description": "Location as given by list_tabs"}}),
            &[],
        ),
        tool(
            "list_files",
            "Files and folders in the project folder.",
            json!({"path": {"type": "string", "description": "Folder relative to the project folder; empty for the project folder"}}),
            &[],
        ),
        tool(
            "read_file",
            "Read a file from the project folder.",
            json!({"path": {"type": "string", "description": "Path relative to the project folder"}}),
            &["path"],
        ),
        tool(
            "search",
            "Search the project folder for text (case-insensitive). Returns path:line: text, up to 200 matches.",
            json!({"query": {"type": "string"}, "path": {"type": "string", "description": "Optional folder relative to the project folder"}}),
            &["query"],
        ),
        tool(
            "propose_edit",
            "Replace the whole text of a file (or an open tab). The user sees the difference and accepts or refuses it; the result is left unsaved in a TrorPad tab for the user to review and save.",
            json!({"path": {"type": "string", "description": "Path relative to the project folder, or a tab location from list_tabs"}, "text": {"type": "string", "description": "The complete new text"}, "reason": reason}),
            &["path", "text"],
        ),
        tool(
            "list_hosts",
            "Saved server profiles (no passwords).",
            json!({}),
            &[],
        ),
        tool(
            "remote_list",
            "List a folder on a saved server. Asks the user first.",
            json!({"host": {"type": "string"}, "path": {"type": "string"}, "reason": reason}),
            &["host", "path"],
        ),
        tool(
            "remote_read",
            "Read a file on a saved server. Asks the user first.",
            json!({"host": {"type": "string"}, "path": {"type": "string"}, "reason": reason}),
            &["host", "path"],
        ),
        tool(
            "remote_write",
            "Write a file on a saved server. Asks the user first.",
            json!({"host": {"type": "string"}, "path": {"type": "string"}, "text": {"type": "string"}, "reason": reason}),
            &["host", "path", "text"],
        ),
        tool(
            "list_databases",
            "Saved database profiles (no passwords).",
            json!({}),
            &[],
        ),
        tool(
            "db_query",
            "Run SQL on a saved database. Asks the user first.",
            json!({"database": {"type": "string"}, "sql": {"type": "string"}, "reason": reason}),
            &["database", "sql"],
        ),
        tool(
            "run_command",
            "Run a shell command on this computer (target \"local\", in the project folder) or on a saved SSH server (target = server name). Asks the user first.",
            json!({"target": {"type": "string"}, "command": {"type": "string"}, "reason": reason}),
            &["command"],
        ),
        tool(
            "git",
            "Run a Git command in the project folder, e.g. [\"status\"], [\"diff\"], [\"log\",\"-5\"]. Commands that change the repository ask the user first.",
            json!({"args": {"type": "array", "items": {"type": "string"}}, "reason": reason}),
            &["args"],
        ),
    ]
}

fn store() -> crate::remote::Store {
    crate::remote::Store::load(eframe::storage_dir("Tror").map(|d| d.join("connections.json")))
}

fn ui<T>(link: &Link, make: impl FnOnce(Sender<T>) -> Call) -> Result<T, String> {
    let (tx, rx) = channel();
    link.calls.send(make(tx)).map_err(|e| e.to_string())?;
    link.wake.request_repaint();
    rx.recv_timeout(Duration::from_secs(60))
        .map_err(|_| tr!("TrorPad не ответил").to_owned())
}

fn confirm(
    link: &Link,
    kind: &str,
    title: String,
    detail: String,
    reason: &str,
) -> Result<(), String> {
    if link
        .shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .session
        .contains(kind)
    {
        return Ok(());
    }
    let who = link
        .shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .client
        .clone()
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| tr!("ИИ-агент").to_owned());
    let wake = link.wake.clone();
    let repaint = move || wake.request_repaint();
    let question = Question::Action {
        kind: kind.to_owned(),
        title,
        detail,
        reason: reason.to_owned(),
    };
    match link.gate.ask(&who, question, Some(&repaint)) {
        Verdict::Allow => Ok(()),
        Verdict::Session => {
            link.shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .session
                .insert(kind.to_owned());
            Ok(())
        }
        Verdict::Deny | Verdict::Block | Verdict::Always => Err(tr!("Пользователь отклонил действие.").to_owned()),
    }
}

fn root(link: &Link) -> Result<PathBuf, String> {
    link.shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .root
        .clone()
        .ok_or(tr!("в TrorPad не открыта папка проекта").to_owned())
}

fn inside(root: &Path, path: &str) -> Result<PathBuf, String> {
    let base = root.canonicalize().map_err(|e| e.to_string())?;
    let joined = if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        base.join(path.trim_start_matches(['/', '\\']))
    };
    let target = match joined.canonicalize() {
        Ok(found) => found,
        Err(_) => joined
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .map(|p| p.join(joined.file_name().unwrap_or_default()))
            .ok_or_else(|| tf!("нет такого пути: {path}", "no such path: {path}"))?,
    };
    if target.starts_with(&base) {
        let shown = target.to_string_lossy().into_owned();
        Ok(shown
            .strip_prefix(r"\\?\")
            .filter(|rest| !rest.starts_with("UNC"))
            .map_or(target, PathBuf::from))
    } else {
        Err(tr!("путь вне папки проекта").to_owned())
    }
}

fn text_of(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err(tr!("файл больше 2 МБ").to_owned());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn search(root: &Path, query: &str) -> Vec<String> {
    let needle = query.to_lowercase();
    let mut hits = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if name != ".git" && name != "node_modules" {
                    stack.push(path);
                }
                continue;
            }
            if entry.metadata().is_ok_and(|m| m.len() > LIMIT as u64) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if bytes.iter().take(8000).any(|b| *b == 0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let shown = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string()
                .replace('\\', "/");
            for (number, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(&needle) {
                    let line: String = line.trim().chars().take(240).collect();
                    hits.push(format!("{shown}:{}: {line}", number + 1));
                    if hits.len() >= 200 {
                        return hits;
                    }
                }
            }
        }
    }
    hits
}

fn report(
    name: &str,
    args: &Value,
    outcome: &Result<String, String>,
    mut detail: String,
    link: &Link,
) {
    let s = |k: &str| args[k].as_str().unwrap_or_default().to_owned();
    let shown = |path: String| {
        if path.is_empty() {
            tr!("папку проекта").to_owned()
        } else {
            path.rsplit(['/', '\\']).next().unwrap_or(&path).to_owned()
        }
    };
    let title = match name {
        "project_info" | "list_tabs" => tr!("посмотрел открытые вкладки").to_owned(),
        "read_tab" => tf!(
            "прочитал вкладку {}",
            "read the tab {}",
            shown(s("location"))
        ),
        "list_files" => tf!("посмотрел {}", "looked at {}", shown(s("path"))),
        "read_file" => tf!("прочитал {}", "read {}", shown(s("path"))),
        "search" => tf!("искал «{}»", "searched for \"{}\"", s("query")),
        "propose_edit" => tf!("изменил {}", "changed {}", shown(s("path"))),
        "list_hosts" => tr!("посмотрел список серверов").to_owned(),
        "list_databases" => tr!("посмотрел список баз данных").to_owned(),
        "remote_list" => tf!("открыл {} на {}", "opened {} on {}", s("path"), s("host")),
        "remote_read" => tf!("прочитал {} на {}", "read {} on {}", s("path"), s("host")),
        "remote_write" => tf!("записал {} на {}", "wrote {} on {}", s("path"), s("host")),
        "db_query" => tf!("выполнил запрос к {}", "ran a query on {}", s("database")),
        "run_command" => tf!(
            "выполнил команду на {}",
            "ran a command on {}",
            if s("target").is_empty() || s("target") == "local" {
                tr!("этом компьютере").to_owned()
            } else {
                s("target")
            }
        ),
        "git" => format!(
            "git {}",
            args["args"]
                .as_array()
                .map(|a| a
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" "))
                .unwrap_or_default()
        ),
        other => other.to_owned(),
    };
    let declined = outcome
        .as_ref()
        .is_err_and(|e| e == tr!("Пользователь отклонил действие."));
    let title = match outcome {
        Ok(_) => title,
        Err(_) if declined => tf!("{title} — отклонено", "{title} — declined"),
        Err(e) => {
            detail = e.clone();
            tf!("{title} — ошибка", "{title} — failed")
        }
    };
    if let Ok(out) = outcome
        && matches!(name, "db_query" | "run_command" | "git")
    {
        let cut: String = out.chars().take(3000).collect();
        if !detail.is_empty() {
            detail.push_str("\n\n");
        }
        detail.push_str(&cut);
    }
    let who = link
        .shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .client
        .clone()
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| tr!("ИИ-агент").to_owned());
    let diff = name == "propose_edit" && (outcome.is_ok() || declined);
    let _ = link.calls.send(Call::Done(crate::app::plugins::Activity {
        at: 0.0,
        who,
        title,
        detail,
        diff,
        declined,
    }));
    link.wake.request_repaint();
}

fn call(name: &str, args: &Value, link: &Link, detail: &mut String) -> Result<String, String> {
    let s = |k: &str| args[k].as_str().unwrap_or_default().to_owned();
    let reason = s("reason");
    match name {
        "project_info" => {
            let tabs = ui(link, Call::Tabs)?;
            let root = root(link).ok().map(|r| r.display().to_string());
            Ok(json!({"project": root, "tabs": tabs}).to_string())
        }
        "list_tabs" => Ok(ui(link, Call::Tabs)?.to_string()),
        "read_tab" => ui(link, |tx| Call::Text(s("location"), tx))?
            .ok_or_else(|| tr!("такой вкладки нет").to_owned()),
        "list_files" => {
            let dir = inside(&root(link)?, &s("path"))?;
            let mut out: Vec<String> = std::fs::read_dir(&dir)
                .map_err(|e| e.to_string())?
                .flatten()
                .map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                        format!("{name}/")
                    } else {
                        name
                    }
                })
                .collect();
            out.sort();
            Ok(out.join("\n"))
        }
        "read_file" => text_of(&inside(&root(link)?, &s("path"))?),
        "search" => {
            let root = root(link)?;
            let dir = inside(&root, &s("path"))?;
            let query = s("query");
            if query.is_empty() {
                return Err(tr!("пустой запрос").to_owned());
            }
            let hits = search(&dir, &query);
            Ok(if hits.is_empty() {
                tr!("Ничего не найдено.").to_owned()
            } else {
                hits.join("\n")
            })
        }
        "propose_edit" => {
            let wanted = s("path");
            let text = args["text"].as_str().ok_or(tr!("нет нового текста"))?.to_owned();
            let open = ui(link, |tx| Call::Text(wanted.clone(), tx))?;
            let (location, current) = match open {
                Some(current) => (wanted.clone(), current),
                None => {
                    let path = inside(&root(link)?, &wanted)?;
                    let current = if path.exists() { text_of(&path)? } else { String::new() };
                    (path.display().to_string(), current)
                }
            };
            if current == text {
                return Ok(tr!("Текст не изменился.").to_owned());
            }
            let diff = similar::TextDiff::from_lines(&current, &text)
                .unified_diff()
                .context_radius(2)
                .header(tr!("было"), tr!("стало"))
                .to_string();
            *detail = diff.clone();
            confirm(link, "edit", location.clone(), diff, &reason)?;
            ui(link, |tx| Call::Apply(location.clone(), text.clone(), tx))?
        }
        "list_hosts" => Ok(Value::Array(
            store()
                .iter::<crate::remote::Profile>()
                .map(|p| json!({"name": p.name, "protocol": p.protocol.label(), "host": p.host, "directory": p.directory}))
                .collect(),
        )
        .to_string()),
        "list_databases" => Ok(Value::Array(
            store()
                .iter::<crate::remote::DbProfile>()
                .map(|p| json!({"name": p.name, "kind": p.kind.label()}))
                .collect(),
        )
        .to_string()),
        "remote_list" | "remote_read" | "remote_write" => {
            let host = s("host");
            let path = s("path");
            let store = store();
            let (profile, known) = store
                .host_with_key(&host)
                .ok_or_else(|| tf!("сервер «{host}» не найден", "server \"{host}\" not found"))?;
            let (kind, title, op) = match name {
                "remote_list" => ("read", tf!("Открыть папку {path}", "Open folder {path}"), crate::remote::OneShot::List(path.clone())),
                "remote_read" => ("read", tf!("Прочитать {path}", "Read {path}"), crate::remote::OneShot::Read(path.clone())),
                _ => {
                    let text = s("text");
                    (
                        "write",
                        tf!("Записать {path} ({} байт)", "Write {path} ({} bytes)", text.len()),
                        crate::remote::OneShot::Write(path.clone(), text.into_bytes()),
                    )
                }
            };
            confirm(link, &format!("{kind}:{host}"), title.clone(), title, &reason)?;
            crate::remote::one_shot(&profile, known.as_deref(), op).map(|v| match v {
                Value::String(text) => text,
                other => other.to_string(),
            })
        }
        "db_query" => {
            let database = s("database");
            let sql = s("sql");
            *detail = sql.clone();
            confirm(link, &format!("db:{database}"), database.clone(), sql.clone(), &reason)?;
            crate::db::one_shot(&store(), &database, &sql).map(|v| v.to_string())
        }
        "run_command" => {
            let target = s("target");
            let command = s("command");
            let local = target.is_empty() || target == "local";
            let place = if local { tr!("этот компьютер").to_owned() } else { target.clone() };
            *detail = format!("$ {command}");
            confirm(link, &format!("exec:{place}"), place.clone(), command.clone(), &reason)?;
            let out = if local {
                crate::plugins::gate::shell(root(link).ok().as_deref(), &command)?
            } else {
                let store = store();
                let (profile, known) = store
                    .host_with_key(&target)
                    .ok_or_else(|| tf!("сервер «{target}» не найден", "server \"{target}\" not found"))?;
                crate::remote::one_shot(&profile, known.as_deref(), crate::remote::OneShot::Exec(command))?
            };
            Ok(out.to_string())
        }
        "git" => {
            let root = root(link)?;
            let list: Vec<String> = args["args"]
                .as_array()
                .map(|a| a.iter().map(|v| v.as_str().unwrap_or_default().to_owned()).collect())
                .unwrap_or_default();
            crate::plugins::gate::git_checked(&root, &list, None, |title| {
                confirm(link, "git", title, root.display().to_string(), &reason)
            })
            .map(|out| out.to_string())
        }
        _ => Err(tf!("неизвестный инструмент {name}", "unknown tool {name}")),
    }
}

pub fn bridge() -> i32 {
    let Some(path) = key_path() else {
        return 1;
    };
    let Some((port, key)) = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| Some((v["port"].as_u64()?, v["key"].as_str()?.to_owned())))
    else {
        eprintln!("TrorPad: turn on AI agents (MCP) in Tools → Connect AI agents… first");
        return 1;
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(1800)))
        .build()
        .into();
    let url = format!("http://127.0.0.1:{port}/mcp");
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let reply = agent
            .post(&url)
            .header("Authorization", &format!("Bearer {key}"))
            .header("Content-Type", "application/json")
            .send(line.as_str())
            .map_err(|e| e.to_string())
            .and_then(|mut r| {
                let status = r.status().as_u16();
                r.body_mut()
                    .read_to_string()
                    .map(|b| (status, b))
                    .map_err(|e| e.to_string())
            });
        let text = match reply {
            Ok((_, body)) if !body.trim().is_empty() => body,
            Ok((202, _)) => continue,
            Ok((status, _)) => error_line(&line, &format!("TrorPad answered {status}")),
            Err(e) => error_line(
                &line,
                &format!("TrorPad is not running or AI agents are turned off: {e}"),
            ),
        };
        if text.is_empty() {
            continue;
        }
        if writeln!(stdout, "{}", text.trim()).is_err() || stdout.flush().is_err() {
            break;
        }
    }
    0
}

fn error_line(request: &str, message: &str) -> String {
    let id = serde_json::from_str::<Value>(request)
        .ok()
        .and_then(|v| v.get("id").cloned());
    match id {
        Some(id) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": message}})
                .to_string()
        }
        None => String::new(),
    }
}

impl crate::app::TrorApp {
    pub(super) fn mcp_frame(&mut self, ctx: &egui::Context, now: f64, toggled: bool) {
        if toggled || !self.settings.mcp {
            self.mcp_error = None;
        }
        if !self.settings.mcp {
            self.mcp = None;
        } else if self.mcp.is_none() && self.mcp_error.is_none() {
            match Server::start(ctx.clone()) {
                Ok(server) => self.mcp = Some(server),
                Err(e) => {
                    self.notify(tf!("ИИ-агенты: {e}", "AI agents: {e}"), now);
                    self.mcp_error = Some(e);
                }
            }
        }
        let Some(server) = &self.mcp else {
            return;
        };
        server.follow(self.project.root());
        while let Some(call) = self.mcp.as_ref().and_then(Server::next_call) {
            self.mcp_call(call, now);
        }
    }

    pub(super) fn mcp_modal(&mut self, ctx: &egui::Context, pal: &crate::theme::Palette) -> bool {
        use crate::widgets::{dialog, dialog_button, window_header};
        use egui::RichText;
        if !self.mcp_window {
            return false;
        }
        let secret = key(false).unwrap_or_default();
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "trorpad".to_owned());
        let claude = format!(
            "claude mcp add --transport http trorpad http://127.0.0.1:{PORT}/mcp --header \"Authorization: Bearer {secret}\""
        );
        let config = serde_json::to_string_pretty(
            &json!({"mcpServers": {"trorpad": {"command": exe, "args": ["--mcp"]}}}),
        )
        .unwrap_or_default();
        let mut close = false;
        let mut renew = false;
        let mut toggled = false;
        let (dot, status) = match (&self.mcp, &self.mcp_error) {
            (Some(server), _) => match server.client() {
                Some(client) => (
                    pal.accent,
                    tf!("Подключён: {client}", "Connected: {client}"),
                ),
                None => (pal.faint, tr!("Ждёт подключения").to_owned()),
            },
            (None, Some(error)) => (pal.warn, error.clone()),
            (None, None) => (pal.faint, tr!("Выключено").to_owned()),
        };
        let tab_id = egui::Id::unique("tror_mcp_client");
        let mut client: u8 = ctx.data(|d| d.get_temp(tab_id)).unwrap_or(0);
        let modal = dialog("tror_mcp", pal).show(ctx, |ui| {
            ui.set_width(520.0);
            close = window_header(ui, pal, tr!("Подключение ИИ-агентов"), true);
            ui.horizontal(|ui| {
                toggled = self.settings.agents_switch(ui, pal);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&status).color(pal.subtext)).truncate());
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.0, dot);
                });
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                crate::widgets::segmented(
                    ui,
                    pal,
                    &mut client,
                    &[(0, "Claude Code"), (1, "Claude Desktop"), (2, "Cursor")],
                    110.0,
                );
            });
            ui.add_space(8.0);
            let (hint, full) = match client {
                0 => (tr!("Выполните в терминале:"), claude.clone()),
                1 => (
                    tr!("Добавьте в claude_desktop_config.json:"),
                    config.clone(),
                ),
                _ => (tr!("Добавьте в ~/.cursor/mcp.json:"), config.clone()),
            };
            ui.label(RichText::new(hint).color(pal.subtext));
            let shown = if secret.is_empty() {
                full.clone()
            } else {
                full.replace(&secret, "••••••••")
            };
            egui::Frame::new()
                .fill(pal.mantle)
                .stroke(egui::Stroke::new(1.0, pal.border))
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 4,
                    top: 8,
                    bottom: 8,
                })
                .corner_radius(8.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        let copy = ui.available_width() - 30.0;
                        ui.scope(|ui| {
                            ui.set_max_width(copy);
                            ui.add(
                                egui::Label::new(RichText::new(&shown).monospace().color(pal.text))
                                    .wrap(),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            if crate::widgets::icon_button(ui, pal, crate::widgets::Icon::Copy)
                                .clicked()
                            {
                                ui.ctx().copy_text(full.clone());
                                self.notify(tr!("Скопировано"), ctx.input(|i| i.time));
                            }
                        });
                    });
                });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let link = ui
                    .add(
                        egui::Button::new(
                            RichText::new(tr!("Новый ключ")).small().color(pal.subtext),
                        )
                        .frame(false),
                    )
                    .on_hover_text(tr!("Отключит всех, кто подключён по старому ключу"))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if link.clicked() {
                    renew = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if dialog_button(ui, pal, tr!("Готово"), true) {
                        close = true;
                    }
                });
            });
        });
        ctx.data_mut(|d| d.insert_temp(tab_id, client));
        if renew {
            match key(true) {
                Ok(key) => {
                    if let Some(server) = &self.mcp {
                        server.renew(key);
                    }
                    crate::system::trace::line(tr!("[MCP] создан новый ключ").to_owned(), false);
                }
                Err(e) => self.mcp_error = Some(e),
            }
        }
        if close || modal.should_close() {
            self.mcp_window = false;
            self.focus_editor = true;
        }
        toggled
    }

    pub(super) fn next_agent_ask(&self) -> Option<Ask> {
        self.mcp.as_ref().and_then(Server::next_ask)
    }

    fn find_tab(&self, location: &str) -> Option<usize> {
        if location.is_empty() {
            return self.docs.get(self.active).map(|_| self.active);
        }
        let wanted = location.replace('\\', "/");
        self.docs.iter().position(|d| {
            d.location().is_some_and(|l| {
                l == location
                    || l.replace('\\', "/") == wanted
                    || l.replace('\\', "/")
                        .ends_with(&format!("/{}", wanted.trim_start_matches('/')))
            })
        })
    }

    fn mcp_call(&mut self, call: Call, now: f64) {
        match call {
            Call::Tabs(reply) => {
                let tabs: Vec<Value> = self
                    .docs
                    .iter()
                    .enumerate()
                    .map(|(i, d)| {
                        json!({
                            "title": d.title(),
                            "location": d.location(),
                            "unsaved": d.dirty(),
                            "active": i == self.active,
                        })
                    })
                    .collect();
                let _ = reply.send(Value::Array(tabs));
            }
            Call::Text(location, reply) => {
                let text = self.find_tab(&location).map(|i| self.docs[i].text());
                let _ = reply.send(text);
            }
            Call::Done(mut activity) => {
                activity.at = now;
                self.agent_feed.push(activity);
                if self.agent_feed.len() > 200 {
                    self.agent_feed.remove(0);
                }
            }
            Call::Apply(location, text, reply) => {
                let index = match self.find_tab(&location) {
                    Some(i) => Some(i),
                    None => {
                        let path = PathBuf::from(&location);
                        if path.exists() {
                            self.open_path(&path, now);
                        } else {
                            if let Some(dir) = path.parent() {
                                let _ = std::fs::create_dir_all(dir);
                            }
                            let _ = std::fs::write(&path, "");
                            self.open_path(&path, now);
                        }
                        self.find_tab(&location)
                    }
                };
                let result = match index {
                    Some(i) => {
                        self.docs[i].set_text(&text);
                        self.active = i;
                        self.focus_editor = true;
                        self.notify(
                            tf!(
                                "ИИ-агент изменил «{}» — проверьте и сохраните",
                                "An AI agent changed \"{}\" — review and save it",
                                self.docs[i].title()
                            ),
                            now,
                        );
                        Ok(tr!("Изменение применено во вкладке TrorPad; пользователь проверит и сохранит файл.").to_owned())
                    }
                    None => Err(tr!("не удалось открыть файл в TrorPad").to_owned()),
                };
                let _ = reply.send(result);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_project() {
        let root = std::env::temp_dir().join(format!("tror-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("css")).unwrap();
        std::fs::write(root.join("css/a.css"), "body { color: red }\n").unwrap();
        std::fs::write(root.join("index.php"), "<?php echo 'Red';\n").unwrap();
        assert!(inside(&root, "css/a.css").is_ok());
        assert!(inside(&root, "new/file.txt").is_err());
        assert!(inside(&root, "css/new.txt").is_ok());
        assert!(inside(&root, "../outside.txt").is_err());
        assert!(inside(&root, "/etc/passwd").is_err());
        let mut hits = search(&root, "RED");
        hits.sort();
        assert_eq!(
            hits,
            vec![
                "css/a.css:1: body { color: red }".to_owned(),
                "index.php:1: <?php echo 'Red';".to_owned()
            ]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn agent_talks_to_the_server_and_edits_need_consent() {
        let root = std::env::temp_dir().join(format!("tror-mcp-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
        let server = Server::start(egui::Context::default()).unwrap();
        server.follow(Some(&root));
        let secret = key(false).unwrap();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .http_status_as_error(false)
            .build()
            .into();
        let url = format!("http://127.0.0.1:{PORT}/mcp");
        let post = |body: Value, auth: bool| {
            let mut request = agent.post(&url);
            if auth {
                request = request.header("Authorization", &format!("Bearer {secret}"));
            }
            let mut response = request.send(body.to_string().as_str()).unwrap();
            let status = response.status().as_u16();
            let text = response.body_mut().read_to_string().unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::Null),
            )
        };
        let hello = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"test-agent"}}});
        assert_eq!(post(hello.clone(), false).0, 401);
        let (status, reply) = post(hello, true);
        assert_eq!(status, 200);
        assert_eq!(reply["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(server.client().as_deref(), Some("test-agent"));
        assert_eq!(
            post(
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                true
            )
            .0,
            202
        );
        let (_, list) = post(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}), true);
        assert!(list["result"]["tools"].as_array().unwrap().len() > 10);
        let (_, read) = post(
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"a.txt"}}}),
            true,
        );
        assert_eq!(read["result"]["content"][0]["text"], "one\ntwo\n");
        let (_, outside) = post(
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"../x"}}}),
            true,
        );
        assert_eq!(outside["result"]["isError"], true);
        let edit = std::thread::spawn({
            let agent = agent.clone();
            let url = url.clone();
            let secret = secret.clone();
            move || {
                let body = json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"propose_edit","arguments":{"path":"a.txt","text":"one\n2\n","reason":"fix"}}});
                let mut response = agent
                    .post(&url)
                    .header("Authorization", &format!("Bearer {secret}"))
                    .send(body.to_string().as_str())
                    .unwrap();
                serde_json::from_str::<Value>(&response.body_mut().read_to_string().unwrap())
                    .unwrap()
            }
        });
        let mut asked = None;
        let mut applied = None;
        let mut done = Vec::new();
        let started = std::time::Instant::now();
        while applied.is_none() && started.elapsed() < Duration::from_secs(20) {
            if let Some(ask) = server.next_ask() {
                if let Question::Action { kind, detail, .. } = &ask.question {
                    asked = Some((ask.plugin.clone(), kind.clone(), detail.clone()));
                }
                ask.answer(Verdict::Allow);
            }
            match server.next_call() {
                Some(Call::Text(_, reply)) => {
                    let _ = reply.send(None);
                }
                Some(Call::Apply(location, text, reply)) => {
                    applied = Some((location, text));
                    let _ = reply.send(Ok("done".to_owned()));
                }
                Some(Call::Tabs(reply)) => {
                    let _ = reply.send(json!([]));
                }
                Some(Call::Done(activity)) => done.push(activity),
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        let reply = edit.join().unwrap();
        while let Some(call) = server.next_call() {
            if let Call::Done(activity) = call {
                done.push(activity);
            }
        }
        assert!(done.iter().any(|a| a.title.contains("a.txt") && a.diff && a.who == "test-agent"));
        let (who, kind, diff) = asked.unwrap();
        assert!(who.contains("test-agent"));
        assert_eq!(kind, "edit");
        assert!(diff.contains("-two") && diff.contains("+2"), "{diff}");
        let (location, text) = applied.unwrap();
        assert!(location.ends_with("a.txt"));
        assert_eq!(text, "one\n2\n");
        assert_eq!(reply["result"]["isError"], false);
        drop(server);
        assert!(agent.post(&url).send("{}").is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn tools_are_described_for_agents() {
        let list = tools();
        assert!(list.iter().all(|t| t["inputSchema"]["type"] == "object"));
        let names: Vec<&str> = list.iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(
            names.contains(&"propose_edit")
                && names.contains(&"db_query")
                && names.contains(&"git")
        );
    }
}
