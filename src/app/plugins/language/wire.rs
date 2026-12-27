use super::local;
use super::model::{self, position, uri};
use crate::remote::{self, Profile};
use eframe::egui;
use ropey::Rope;
use serde_json::{Value, json};
use std::io::{ErrorKind, Read, Write};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
};
use std::time::{Duration, Instant};
const LIMIT: usize = 8 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Query {
    Sync,
    Complete,
    Define,
    Fix(usize),
}
pub(super) struct Job {
    pub seq: u64,
    pub version: u64,
    pub path: String,
    pub text: Rope,
    pub at: usize,
    pub query: Query,
}
pub(super) enum Event {
    Ready,
    Signature(u64, String),
    Failed(String),
    Diagnostics(u64, Value),
    Reply(u64, Query, Value),
}
pub(super) struct Client {
    tx: SyncSender<Job>,
    rx: Receiver<Event>,
    stop: Arc<AtomicBool>,
}
impl Drop for Client {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
}
impl Client {
    pub fn start(profile: Profile, key: String, root: String, ctx: egui::Context) -> Self {
        Self::worker(ctx, move |stop, jobs, emit| {
            serve(&profile, &key, &root, stop, jobs, emit)
        })
    }
    pub fn start_local(settings: local::Settings, root: String, ctx: egui::Context) -> Self {
        Self::worker(ctx, move |stop, jobs, emit| {
            let workspace = local::Workspace::create(&root, &settings, stop)?;
            let mut pipe = workspace.start(&settings, stop)?;
            run(
                &mut pipe,
                &workspace.base(),
                stop,
                jobs,
                emit,
                Some(&workspace),
            )
            .map_err(|_| {
                tr!("Локальный анализатор остановлен. Проверьте Node.js и языковые пакеты.")
                    .to_owned()
            })
        })
    }
    fn worker(
        ctx: egui::Context,
        work: impl FnOnce(&AtomicBool, &Receiver<Job>, &dyn Fn(Event)) -> Result<(), String>
        + Send
        + 'static,
    ) -> Self {
        let (tx, jobs) = mpsc::sync_channel(1);
        let (send, rx) = mpsc::sync_channel(12);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        std::thread::spawn(move || {
            let emit = |event| {
                let _ = send.send(event);
                ctx.request_repaint();
            };
            if let Err(e) = work(&cancel, &jobs, &emit) {
                emit(Event::Failed(e))
            }
        });
        Self { tx, rx, stop }
    }
    pub fn submit(&self, job: Job) -> bool {
        self.tx.try_send(job).is_ok()
    }
    pub fn poll(&self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}
fn failed() -> String {
    tr!("Сервер языка не отвечает. Проверьте Intelephense и доступ по SSH.").into()
}
fn frame(data: &Value) -> Result<Vec<u8>, String> {
    let body = serde_json::to_vec(data).map_err(|_| failed())?;
    if body.len() > LIMIT {
        return Err(failed());
    }
    let mut bytes = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    bytes.extend(body);
    Ok(bytes)
}
fn take(buf: &mut Vec<u8>) -> Result<Option<Value>, String> {
    let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if buf.len() > 4096 {
            Err(failed())
        } else {
            Ok(None)
        };
    };
    if i > 4096 {
        return Err(failed());
    }
    let len = std::str::from_utf8(&buf[..i])
        .ok()
        .and_then(|s| {
            s.lines().find_map(|s| {
                let (name, v) = s.split_once(':')?;
                if name.eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
        })
        .filter(|n| *n <= LIMIT)
        .ok_or_else(failed)?;
    let end = i + 4 + len;
    if buf.len() < end {
        return Ok(None);
    }
    let v = serde_json::from_slice(&buf[i + 4..end]).map_err(|_| failed())?;
    buf.drain(..end);
    Ok(Some(v))
}
fn write(ch: &mut impl Write, v: Value, stop: &AtomicBool) -> Result<(), String> {
    let bytes = frame(&v)?;
    let mut rest = bytes.as_slice();
    let start = Instant::now();
    while !rest.is_empty() {
        if stop.load(Ordering::Acquire) || start.elapsed().as_secs() > 15 {
            return Err(failed());
        }
        match ch.write(rest) {
            Ok(0) => return Err(failed()),
            Ok(n) => rest = &rest[n..],
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(8))
            }
            Err(_) => return Err(failed()),
        }
    }
    Ok(())
}

fn serve(
    profile: &Profile,
    key: &str,
    root: &str,
    stop: &AtomicBool,
    jobs: &Receiver<Job>,
    emit: &dyn Fn(Event),
) -> Result<(), String> {
    let (session, _) = remote::open_session(profile, Some(key), &|_, _| false)?;
    let mut channel = session.channel_session().map_err(|_| failed())?;
    channel
        .handle_extended_data(ssh2::ExtendedData::Ignore)
        .map_err(|_| failed())?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    channel
        .exec(&format!(
            "cd {} && exec intelephense --stdio",
            remote::quote(root)
        ))
        .map_err(|_| failed())?;
    session.set_blocking(false);
    let result = run(&mut channel, root, stop, jobs, emit, None);
    let _ = channel.close();
    result
}
fn notification(name: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","method":name,"params":params})
}
fn run(
    ch: &mut (impl Read + Write),
    root: &str,
    stop: &AtomicBool,
    jobs: &Receiver<Job>,
    emit: &dyn Fn(Event),
    workspace: Option<&local::Workspace>,
) -> Result<(), String> {
    let mut buf = Vec::new();
    let mut tmp = [0; 32768];
    let folders = json!([{"uri":uri(root),"name":remote::file_name(root)}]);
    let options = if workspace.is_some() {
        json!({"storagePath":remote::join(root,".analysis"),"clearCache":true})
    } else {
        Value::Null
    };
    write(
        ch,
        json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
 "processId":null,"initializationOptions":options,"rootUri":uri(root),"workspaceFolders":folders,
 "capabilities":{"general":{"positionEncodings":["utf-16"]},"textDocument":{"publishDiagnostics":{"versionSupport":true},"completion":{"completionItem":{"snippetSupport":false}}}}}}),
        stop,
    )?;
    let mut ready = false;
    let mut pending = None;
    let mut start = Instant::now();
    let mut doc = String::new();
    let mut active = String::new();
    let mut version = 0;
    while !stop.load(Ordering::Acquire) {
        if start.elapsed().as_secs() > 40 {
            if !ready {
                return Err(failed());
            }
            if let Some((id, q)) = pending.take() {
                emit(Event::Reply(id, q, Value::Null))
            }
        }
        if ready && let Ok(job) = jobs.try_recv() {
            if let Some((id, _)) = pending.take() {
                write(ch, notification("$/cancelRequest", json!({"id":id})), stop)?
            }
            active = if let Some(w) = workspace {
                w.mapped(&job.path)?
            } else {
                job.path.clone()
            };
            let lang = if workspace.is_some() {
                local::language(&job.path).map_or("php", |x| x.1)
            } else {
                "php"
            };
            let next = uri(&active);
            if next != doc {
                if !doc.is_empty() {
                    write(
                        ch,
                        notification("textDocument/didClose", json!({"textDocument":{"uri":doc}})),
                        stop,
                    )?
                }
                doc = next;
                write(
                    ch,
                    notification(
                        "textDocument/didOpen",
                        json!({"textDocument":{"uri":doc,"languageId":lang,"version":job.version,"text":job.text.to_string()}}),
                    ),
                    stop,
                )?;
            } else if version != job.version {
                write(
                    ch,
                    notification(
                        "textDocument/didChange",
                        json!({"textDocument":{"uri":doc,"version":job.version},"contentChanges":[{"text":job.text.to_string()}]}),
                    ),
                    stop,
                )?;
            }
            version = job.version;
            if job.query != Query::Sync {
                let method = if job.query == Query::Define {
                    "textDocument/definition"
                } else {
                    "textDocument/completion"
                };
                let pos = if matches!(job.query, Query::Fix(_)) {
                    model::word(&job.text, job.at).start
                } else {
                    job.at
                };
                let mut params =
                    json!({"textDocument":{"uri":doc},"position":position(&job.text,pos)});
                if method == "textDocument/completion" {
                    params["context"] = json!({"triggerKind":1});
                }
                write(
                    ch,
                    json!({"jsonrpc":"2.0","id":job.seq,"method":method,"params":params}),
                    stop,
                )?;
                if job.query == Query::Define {
                    write(
                        ch,
                        json!({"jsonrpc":"2.0","id":format!("hover-{}",job.seq),"method":"textDocument/hover","params":params}),
                        stop,
                    )?;
                }
                pending = Some((job.seq, job.query));
                start = Instant::now();
            }
        }
        match ch.read(&mut tmp) {
            Ok(0) => return Err(failed()),
            Ok(n) => buf.extend(&tmp[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(22));
                continue;
            }
            Err(_) => return Err(failed()),
        }
        while let Some(mut v) = take(&mut buf)? {
            if let Some(method) = v["method"].as_str() {
                if !v["id"].is_null() {
                    let result = match method {
                        "workspace/workspaceFolders" => folders.clone(),
                        "workspace/configuration" => json!(vec![
                            Value::Null;
                            v["params"]["items"]
                                .as_array()
                                .map_or(0, Vec::len)
                                .min(256)
                        ]),
                        "workspace/applyEdit" => json!({"applied":false}),
                        _ => Value::Null,
                    };
                    write(
                        ch,
                        json!({"jsonrpc":"2.0","id":v["id"],"result":result}),
                        stop,
                    )?;
                } else if method == "textDocument/publishDiagnostics"
                    && !doc.is_empty()
                    && v["params"]["uri"]
                        .as_str()
                        .and_then(|s| model::from_uri(s, root))
                        .is_some_and(|s| uri(&s) == doc)
                    && v["params"]["version"].as_u64().is_none_or(|n| n == version)
                {
                    emit(Event::Diagnostics(
                        version,
                        v["params"]["diagnostics"].take(),
                    ))
                }
            } else if let Some(seq) = v["id"]
                .as_str()
                .and_then(|id| id.strip_prefix("hover-"))
                .and_then(|n| n.parse().ok())
            {
                let parts = &v["result"]["contents"];
                let part = parts.get(0).unwrap_or(parts);
                if let Some(text) = part.get("value").unwrap_or(part).as_str() {
                    let signature = text
                        .lines()
                        .filter(|line| !line.starts_with("```") && line.trim() != "<?php")
                        .take(4)
                        .collect::<Vec<_>>()
                        .join("\n");
                    emit(Event::Signature(
                        seq,
                        signature.trim().chars().take(360).collect(),
                    ))
                }
            } else if let Some(id) = v["id"].as_u64() {
                if id == 0 && !ready {
                    if v["result"]["capabilities"].is_null() {
                        return Err(failed());
                    }
                    write(ch, notification("initialized", json!({})), stop)?;
                    ready = true;
                    emit(Event::Ready);
                } else if let Some((seq, q)) = pending
                    && seq == id
                {
                    pending = None;
                    if q == Query::Define
                        && let Some(w) = workspace
                    {
                        let def = if v["result"].is_array() {
                            v["result"].get_mut(0)
                        } else {
                            v.get_mut("result")
                        };
                        if let Some(item) = def {
                            for key in ["uri", "targetUri"] {
                                if let Some(url) = item.get(key).and_then(Value::as_str) {
                                    item[key] = json!(w.original(url, &active));
                                }
                            }
                        }
                    }
                    emit(Event::Reply(seq, q, v["result"].take()))
                }
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_and_joined_frames() {
        let v = json!({"text":"ёж 🔎"});
        let mut buf = frame(&v).unwrap();
        let last = buf.pop().unwrap();
        assert!(take(&mut buf).unwrap().is_none());
        buf.push(last);
        buf.extend(frame(&v).unwrap());
        assert_eq!(take(&mut buf).unwrap(), Some(v.clone()));
        assert_eq!(take(&mut buf).unwrap(), Some(v));
        assert!(take(&mut b"Content-Length: 934522022\r\n\r\n".to_vec()).is_err());
    }
}

#[cfg(test)]
mod local_tests {
    use super::*;
    #[test]
    #[ignore]
    fn live_code_plugin() {
        use crate::plugins::wasm::{Effect, Loaded};
        let path = std::env::var("TROR_TEST_PLUGIN").unwrap();
        let mut plugin = Loaded::load(std::path::Path::new(&path)).unwrap();
        let out = plugin.send(
            &json!({"method":"command","params":{"id":"diagnostics"}}),
            None,
        );
        assert!(out.error.is_none(), "{:?}", out.error);
        assert!(
            out.effects
                .iter()
                .any(|e| matches!(e, Effect::Language(..)))
        );
    }
    fn next(client: &Client) -> Event {
        match client.rx.recv_timeout(Duration::from_secs(90)).unwrap() {
            Event::Failed(s) => panic!("{s}"),
            event => event,
        }
    }
    #[test]
    #[ignore]
    fn live_local_engines() {
        let tmp = tempfile::tempdir().unwrap();
        let root = local::portable(tmp.path());
        std::fs::create_dir(tmp.path().join("src")).unwrap();
        std::fs::write(
            tmp.path().join("src/Offers.php"),
            "<?php\nclass Offers { public function active(): array {return [];} }",
        )
        .unwrap();
        for (file, text, expected) in [
            ("файл.php", "<?php\n$a=new Offers();\n$a->activ();", "activ"),
            ("app.js", "$('div').addClas('ok');", "addClas"),
            ("style.css", "a {colr:red;}", "colr"),
            ("page.html", "<section>", "section"),
            ("settings.json", "{\"test\":1,}", "comma"),
            ("feed.py", "def cost() -> int:\n    return '1'\n", "int"),
        ] {
            let kind = local::language(file).unwrap().0;
            let client = Client::start_local(
                local::Settings {
                    kind,
                    endpoint: None,
                    dirs: if kind == 0 {
                        "src".into()
                    } else {
                        String::new()
                    },
                    jquery: true,
                },
                root.clone(),
                Default::default(),
            );
            assert!(matches!(next(&client), Event::Ready));
            let path = remote::join(&root, file);
            let submit = |n, body: &str, query| {
                assert!(client.submit(Job {
                    path: path.clone(),
                    text: Rope::from_str(body),
                    at: body.find("activ").unwrap_or(0),
                    seq: n,
                    version: n,
                    query
                }))
            };
            submit(1, text, Query::Sync);
            loop {
                if let Event::Diagnostics(_, v) = next(&client) {
                    if v.as_array().is_some_and(Vec::is_empty) {
                        continue;
                    }
                    println!("{file}: {v}");
                    if v.to_string().contains(expected) {
                        break;
                    }
                }
            }
            if kind == 0 {
                submit(2, &text.replace("activ", "active"), Query::Define);
                loop {
                    if let Event::Reply(2, _, v) = next(&client) {
                        assert_eq!(
                            v[0]["uri"],
                            model::uri(&remote::join(&root, "src/Offers.php"))
                        );
                        break;
                    }
                }
            }
        }
    }
}
