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

pub(super) const ECHO: &str = r#"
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
        min_trorpad: String::new(),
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

pub(super) fn test_host(snap: Snapshot, dir: PathBuf) -> Host {
    let mut manifest = plugin().manifest;
    manifest.panels = serde_json::from_value(json!([{"id":"main","title":"Главная"}])).unwrap();
    manifest.settings = serde_json::from_value(json!([
        {"key":"name","title":"Имя","type":"text","default":"мир"}
    ]))
    .unwrap();
    Host {
        access: Default::default(),
        turns: Default::default(),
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
        context: Default::default(),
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
                super::super::gate::Question::Assistant(p) => p.body.clone(),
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
    assert!(matches!(&host.effects[0], Effect::Status(t, _, i) if t == "main ↑1" && i == "branch"));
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
    let asked = answering(&mut host, vec![Verdict::Block, Verdict::Always]);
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
    use crate::plugins::access::{Decision, Rule};
    let entries = host.access.list(&dir, &[]).unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|r| (r.domain.as_str(), r.rule))
            .collect::<Vec<_>>(),
        vec![("127.0.0.1", Rule::Allow), ("localhost", Rule::Block)]
    );
    host.access
        .edit(&dir, &host.manifest.name, "localhost", Decision::Reset)
        .unwrap();
    assert_eq!(host.access.list(&dir, &[]).unwrap().len(), 1);
    let _ = secret_set(&dir, &host.manifest.id, "token", None);
    let _ = std::fs::remove_dir_all(dir);
}

pub(super) fn snap(text: &str, root: Option<PathBuf>) -> Snapshot {
    Snapshot {
        assistant: None,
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
        let err = request(&mut host, method, &json!({"url":"https://example.com"})).unwrap_err();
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
        let err = request(&mut host, "write_file", &json!({"path":"link","text":"y"})).unwrap_err();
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
    let mut worker = Worker::spawn(
        3,
        plugin(),
        tx,
        super::super::gate::Gate::new().0,
        Default::default(),
    );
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

#[test]
fn language_provider_requires_permission_and_fixed_server() {
    let mut host = test_host(snap("", None), std::env::temp_dir());
    let mut params = json!({"id":"main","provider":{"server":"intelephense","extensions":["php"],"triggers":["->"],"page":"diagnostics"}});
    assert!(request(&mut host, "language", &params).is_err());
    host.manifest.permissions.push("lsp".into());
    request(&mut host, "language", &params).unwrap();
    assert!(matches!(host.effects.pop(), Some(Effect::Language(..))));
    params["provider"]["server"] = json!("local");
    request(&mut host, "language", &params).unwrap();
    assert!(matches!(host.effects.pop(), Some(Effect::Language(..))));
    host.manifest.permissions.clear();
    assert!(request(&mut host, "language", &params).is_err());
    host.manifest.permissions.push("lsp".into());
    params["provider"]["page"] = json!("allow");
    assert!(request(&mut host, "language", &params).is_err());
    params["provider"]["page"] = json!("complete");
    params["provider"]["server"] = json!("custom");
    assert!(request(&mut host, "language", &params).is_err());
    assert!(host.effects.is_empty());
}

fn assistant_input() -> Snapshot {
    use crate::plugins::assistant::{Permit, Scope};
    let text = "private line\npassword = 'demo_xyz';\nlet count = 15;\nprivate tail";
    let mut s = snap(text, None);
    s.sel = (
        text.find("password").unwrap(),
        text.find("private tail").unwrap(),
    );
    s.assistant = Some(Permit {
        profile: Some("shop".into()),
        production: true,
        enabled: true,
        scope: Some(Scope::Selection),
        document: Some((1, 1, s.sel)),
        generation: 0,
    });
    s
}
#[test]
fn assistant_host_limits_snapshot_and_refuses_unreviewed_operations() {
    use crate::plugins::gate::Verdict;
    let mut s = assistant_input();
    s.restrict();
    assert_eq!(
        s.rope.to_string(),
        "password = [REDACTED];\nlet count = 15;\n"
    );
    assert_eq!(s.sel, (0, s.rope.len_chars()));
    let dir = tempfile::tempdir().unwrap();
    let mut h = test_host(s, dir.path().to_owned());
    h.manifest.id = "assistant".into();
    h.manifest.permissions.push("network".into());
    h.manifest.domains.push("127.0.0.1".into());
    let params = json!({"url":"http://127.0.0.1:1/v1/chat/completions","method":"POST","body":json!({"model":"demo","messages":[{"role":"user","content":"password = 'demo_xyz'"}]}).to_string()});
    assert!(request(&mut h, "replace", &json!({"text":"bad"})).is_err());
    assert!(request(&mut h, "http", &params).is_err());
    let prompts = answering(&mut h, vec![Verdict::Session, Verdict::Deny]);
    for _ in 0..2 {
        assert_eq!(
            request(&mut h, "http", &params).unwrap_err(),
            tr!("отклонено пользователем")
        );
    }
    let approvals = prompts.join().unwrap();
    assert_eq!(approvals.len(), 2);
    assert!(
        approvals
            .iter()
            .all(|body| body.contains("[REDACTED]") && !body.contains("demo_xyz"))
    );
}
#[test]
#[ignore]
fn live_assistant_review_matches_sent_body() {
    use crate::plugins::gate::Verdict;
    use std::io::{BufRead, BufReader, Read, Write};
    let dir = tempfile::tempdir().unwrap();
    let path = PathBuf::from(std::env::var_os("TROR_ASSISTANT_FIXTURE").unwrap());
    for name in ["plugin.json", "plugin.wasm"] {
        std::fs::copy(path.join(name), dir.path().join(name)).unwrap();
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::fs::write(
        dir.path().join("settings.json"),
        json!({"ollama_url":format!("http://{addr}")}).to_string(),
    )
    .unwrap();
    std::fs::write(dir.path().join("storage.json"),json!({"state":{"provider":"Ollama","models":{"Ollama":["sample"]},"model":"sample","selection":true,"file":false}}).to_string()).unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        let mut count = 0;
        for line in reader.by_ref().lines() {
            let l = line.unwrap().to_ascii_lowercase();
            if l.is_empty() {
                break;
            }
            if let Some(size) = l.strip_prefix("content-length: ") {
                count = size.parse().unwrap()
            }
        }
        let mut body = vec![0; count];
        reader.read_exact(&mut body).unwrap();
        let response = json!({"choices":[{"message":{"content":"sample result"}}]}).to_string();
        write!(reader.get_mut(),"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
        String::from_utf8(body).unwrap()
    });
    let mut plugin = Loaded::load(dir.path()).unwrap();
    use crate::plugins::access::{Decision, Rule};
    let plugin_host = plugin.store.data_mut();
    plugin_host
        .access
        .edit(
            dir.path(),
            "Assistant",
            "127.0.0.1",
            Decision::Set(Rule::Ask),
        )
        .unwrap();
    let prompts = answering(
        plugin_host,
        vec![Verdict::Session, Verdict::Deny, Verdict::Allow],
    );
    let msg = json!({"method":"event","params":{"name":"panel","panel":"chat","id":"send","value":{"text":"Explain"}}});
    let first = plugin.send_with_fuel(&msg, Some(assistant_input()), super::FUEL_PROBE);
    assert!(first.error.is_none(), "{:?}", first.error);
    let response = plugin.send_with_fuel(&msg, Some(assistant_input()), super::FUEL_PROBE);
    assert!(response.error.is_none(), "{:?}", response.error);
    assert!(
        format!("{:?}", response.effects).contains("sample result"),
        "{:?}",
        response.effects
    );
    let asked = prompts.join().unwrap();
    let sent = server.join().unwrap();
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[0], "domain|127.0.0.1");
    assert_eq!(sent, asked[2]);
    assert!(sent.contains("let count = 15;") && sent.contains("[REDACTED]"));
    assert!(
        !sent.contains("private line")
            && !sent.contains("demo_xyz")
            && !sent.contains("private tail")
    );
    let saved = std::fs::read_to_string(dir.path().join("storage.json")).unwrap();
    assert!(!saved.contains("demo_xyz"));
}

#[test]
fn network_one_request_session_reload_and_cancel() {
    use crate::plugins::gate::Verdict;
    let dir = tempfile::tempdir().unwrap();
    let mut h = test_host(snap("", None), dir.path().to_owned());
    let seen = answering(
        &mut h,
        vec![Verdict::Deny, Verdict::Allow, Verdict::Session],
    );
    let url = "https://EXAMPLE.org:443/path?private=hidden";
    assert!(h.reach(url).is_err());
    h.reach(url).unwrap();
    h.reach(url).unwrap();
    h.reach("https://example.org./another").unwrap();
    assert_eq!(seen.join().unwrap(), vec!["domain|example.org"; 3]);
    assert!(!dir.path().join("grants.json").exists());
    assert!(h.access.journal().iter().all(|e| e.domain == "example.org"));
    let mut reload = test_host(snap("", None), dir.path().to_owned());
    reload.access = h.access.clone();
    reload.reach(url).unwrap();
    let mut other = test_host(snap("", None), dir.path().join("other"));
    other.access = h.access.clone();
    assert!(other.reach(url).is_err());
    let mut restarted = test_host(snap("", None), dir.path().to_owned());
    assert!(restarted.reach(url).is_err());
}

#[test]
fn network_override_manifest_and_reset_with_legacy_grants() {
    use crate::plugins::{
        access::{Decision, Rule},
        gate::Verdict,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("grants.json");
    std::fs::write(&path, r#"{"example.org":false,"git.example.net":true}"#).unwrap();
    let mut h = test_host(snap("", None), dir.path().to_owned());
    h.manifest.domains = vec!["example.org".into(), "*.example.com".into()];
    let u = "https://EXAMPLE.org./";
    assert!(h.reach(u).is_err());
    h.reach("https://git.example.net/").unwrap();
    let access = h.access.clone();
    let edit = |d, decision| access.edit(dir.path(), "demo", d, decision).unwrap();
    edit("example.org", Decision::Set(Rule::Ask));
    let prompts = answering(&mut h, vec![Verdict::Session]);
    h.reach(u).unwrap();
    assert_eq!(prompts.join().unwrap(), ["domain|example.org"]);
    edit("example.org", Decision::Set(Rule::Block));
    assert!(h.reach(u).is_err());
    edit("example.org", Decision::Reset);
    h.reach(u).unwrap();
    edit("*.example.com", Decision::Set(Rule::Block));
    assert!(h.reach("https://a.example.com").is_err());
    edit("a.example.com", Decision::Set(Rule::Allow));
    h.reach("https://a.example.com").unwrap();
    assert!(h.reach("https://b.example.com").is_err());
    access.clear();
    assert!(access.journal().is_empty());
    assert!(h.reach("https://example.com").is_err());
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("git.example.net")
    );
    std::fs::write(path, "{").unwrap();
    assert!(h.reach(u).is_err());
}

#[test]
fn network_http_redirect_does_not_contact_another_address() {
    use std::io::{BufRead, BufReader, Write};
    let dir = tempfile::tempdir().unwrap();
    let mut h = test_host(snap("", None), dir.path().to_owned());
    h.manifest.permissions.push("network".into());
    h.manifest.domains.push("127.0.0.1".into());
    let origin = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", origin.local_addr().unwrap());
    let dest = target.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = origin.accept().unwrap();
        for line in BufReader::new(&stream).lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        write!(stream,"HTTP/1.1 302 Found\r\nLocation: http://localhost:{}/other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",dest.port()).unwrap();
    });
    let reply = request(&mut h, "http", &json!({"url":url,"timeout":2})).unwrap();
    server.join().unwrap();
    assert_eq!(reply["status"], 302);
    target.set_nonblocking(true).unwrap();
    assert_eq!(
        target.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(h.reach("https://user:pw@example.org").is_err());
    assert!(h.reach("https://{secret:key}.example.org").is_err());
}

#[test]
fn network_pending_decision_cannot_undo_a_new_block() {
    use crate::plugins::{
        access::{Access, Decision, Rule},
        gate::Verdict,
    };
    let access = Access::default();
    let dir = tempfile::tempdir().unwrap();
    let denied = access.authorize(dir.path(), "demo", &[], "test.example", || {
        access.edit(
            dir.path(),
            "demo",
            "test.example",
            Decision::Set(Rule::Block),
        )?;
        Ok(Verdict::Always)
    });
    assert!(denied.is_err());
    assert_eq!(access.list(dir.path(), &[]).unwrap()[0].rule, Rule::Block);
    for _ in 0..105 {
        access
            .edit(dir.path(), "demo", "test.example", Decision::Cancel)
            .unwrap();
    }
    assert_eq!(access.journal().len(), 100);
}

#[test]
#[ignore]
fn live_network_git_manifest_respects_overrides() {
    use crate::plugins::access::{Decision, Rule};
    let dir = tempfile::tempdir().unwrap();
    let path = PathBuf::from(std::env::var_os("TROR_GIT_FIXTURE").unwrap());
    for name in ["plugin.json", "plugin.wasm"] {
        std::fs::copy(path.join(name), dir.path().join(name)).unwrap();
    }
    let mut plugin = Loaded::load(dir.path()).unwrap();
    let h = plugin.store.data_mut();
    assert_eq!(h.manifest.id, "git");
    let site = "api.github.com";
    h.reach("https://api.github.com").unwrap();
    h.access
        .edit(dir.path(), "Git", site, Decision::Set(Rule::Block))
        .unwrap();
    assert!(h.reach("https://API.GITHUB.com/").is_err());
    h.reach("https://gitlab.com").unwrap();
    h.access
        .edit(dir.path(), "Git", site, Decision::Reset)
        .unwrap();
    h.reach("https://api.github.com").unwrap();
}
