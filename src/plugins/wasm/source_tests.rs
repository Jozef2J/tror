use super::*;

#[test]
fn theme_sources_need_no_write_access() {
    let root = tempfile::tempdir().unwrap();
    for theme in ["parent", "child"] {
        let dir = root.path().join(theme);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("style.css"), "/* Theme Name: Demo */").unwrap();
        std::fs::write(dir.join("page.php"), "<?php\nget_header();\n").unwrap();
    }
    let mut host = tests::test_host(
        tests::snap("", Some(root.path().into())),
        root.path().into(),
    );
    host.manifest.permissions = vec!["sources".into()];
    let context = request(&mut host, "source_context", &json!({})).unwrap();
    let list = request(
        &mut host,
        "source_list",
        &json!({"context":context,"path":""}),
    )
    .unwrap();
    assert_eq!(list["entries"][0]["name"], "child");
    assert_eq!(list["entries"][1]["name"], "parent");
    let params = json!({"context":context,"path":"child/page.php","line":2});
    assert_eq!(
        request(&mut host, "source_read", &params).unwrap(),
        "<?php\nget_header();\n"
    );
    assert!(request(&mut host, "write_file", &params).is_err());
    request(&mut host, "source_open", &params).unwrap();
}

fn source_host(root: &Path) -> Host {
    let mut host = tests::test_host(tests::snap("", Some(root.into())), root.into());
    host.manifest.permissions = vec!["sources".into()];
    host
}

#[test]
fn access_is_bound_to_permission_and_project() {
    let root = tempfile::tempdir().unwrap();
    let mut host = source_host(root.path());
    host.manifest.permissions.clear();
    for method in [
        "source_context",
        "source_list",
        "source_read",
        "source_open",
    ] {
        assert!(request(&mut host, method, &json!({})).is_err());
    }
    host.manifest.permissions.push("sources".into());
    let context = request(&mut host, "source_context", &json!({})).unwrap();
    let params = json!({"path":"","context":context});
    assert!(request(&mut host, "source_list", &json!({"path":""})).is_err());
    let previous = host.context.clone();
    host.context.renew();
    assert!(!previous.valid());
    assert!(request(&mut host, "source_list", &params).is_err());
    host.snap = None;
    assert!(request(&mut host, "source_context", &json!({})).is_err());
}

#[test]
fn source_limits_and_exclusions() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("theme");
    std::fs::create_dir(&dir).unwrap();
    let mut host = source_host(&dir);
    let context = request(&mut host, "source_context", &json!({})).unwrap();
    std::fs::write(root.path().join("outside.php"), "outside").unwrap();
    std::fs::write(dir.join("large.php"), vec![b'x'; 512 * 1024 + 1]).unwrap();
    std::fs::write(dir.join("binary.php"), [0, 1]).unwrap();
    std::fs::write(dir.join("normal.php"), "ok").unwrap();
    std::fs::create_dir(dir.join("uploads")).unwrap();
    std::fs::write(dir.join("uploads/file.php"), "hidden").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.path(), dir.join("linked")).unwrap();
        std::os::unix::fs::symlink(dir.join("normal.php"), dir.join("alias.php")).unwrap();
    }
    for name in [
        "wp-config.php",
        "db.config.php",
        ".env",
        "token.js",
        "secret.php",
        "notes.txt",
    ] {
        std::fs::write(dir.join(name), "sensitive").unwrap();
    }
    for path in [
        "wp-config.php",
        "db.config.php",
        ".env",
        "token.js",
        "secret.php",
        "notes.txt",
        "../outside.php",
        "linked/outside.php",
        "alias.php",
        "uploads/file.php",
        "large.php",
        "/outside.php",
        "..\\outside.php",
        "normal.php:stream.php",
    ] {
        let params = json!({"context":context,"path":path,"line":1});
        for method in ["source_read", "source_open", "open_file"] {
            assert!(
                request(&mut host, method, &params).is_err(),
                "{method} {path}"
            );
        }
    }
    assert!(
        request(
            &mut host,
            "source_read",
            &json!({"context":context,"path":"binary.php"})
        )
        .is_err()
    );
    assert!(
        request(
            &mut host,
            "source_open",
            &json!({"context":context,"path":"normal.php","line":0})
        )
        .is_err()
    );
    assert!(host.effects.is_empty());
    let params = json!({"context":context,"path":""});
    let list = request(&mut host, "source_list", &params).unwrap();
    assert_eq!(list["entries"].as_array().unwrap().len(), 3);
    for index in 0..513 {
        std::fs::write(dir.join(format!("{index}.js")), "").unwrap();
    }
    let list = request(&mut host, "source_list", &params).unwrap();
    assert_eq!(list["entries"].as_array().unwrap().len(), 512);
    assert_eq!(list["truncated"], true);
}

#[test]
fn source_budget_resets_for_the_next_job() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("style.css"), vec![b'x'; 512 * 1024]).unwrap();
    let mut host = source_host(root.path());
    let fresh = host.context.clone();
    let context = request(&mut host, "source_context", &json!({})).unwrap();
    let params = json!({"context":context,"path":"style.css"});
    for _ in 0..15 {
        request(&mut host, "source_read", &params).unwrap();
    }
    assert!(request(&mut host, "source_read", &params).is_err());
    host.context = fresh;
    let params = json!({"context":context,"path":""});
    for _ in 0..256 {
        request(&mut host, "source_list", &params).unwrap();
    }
    assert!(request(&mut host, "source_list", &params).is_err());
}

#[test]
fn reload_keeps_one_subscription_and_discards_stale_replies() {
    use crate::plugins::Plugins;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("demo");
    std::fs::create_dir(&dir).unwrap();
    let manifest = json!({"id":"demo","name":"Demo","wasm":"plugin.wasm","events":["saved"],"permissions":["sources"]});
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(
        dir.join("plugin.wasm"),
        wat::parse_str(
            r#"(module
            (import "trorpad" "call" (func $call (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (data (i32.const 0) "{\"method\":\"notify\",\"params\":{\"text\":\"done\"}}")
            (func (export "trorpad_alloc") (param i32) (result i32) i32.const 128)
            (func (export "trorpad_free") (param i32 i32))
            (func (export "trorpad_handle") (param i32 i32) (result i64)
                (drop (call $call (i32.const 0) (i32.const 44)))
                i64.const 0))"#,
        )
        .unwrap(),
    )
    .unwrap();
    let mut plugins = Plugins::new(Some(root.path().into()), vec![]);
    let send = |plugins: &mut Plugins, message: Value| {
        let (tx, rx) = std::sync::mpsc::channel();
        plugins.send(
            0,
            Job {
                message,
                snap: Some(tests::snap("hello", Some(root.path().into()))),
                doc: None,
                wake: Box::new(move || {
                    let _ = tx.send(());
                }),
            },
        );
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    };
    let saved = json!({"method":"event","params":{"name":"saved"}});
    send(&mut plugins, saved.clone());
    plugins.reload();
    assert_eq!(
        plugins.workers().filter(|(_, w)| w.wants("saved")).count(),
        1
    );
    send(&mut plugins, saved.clone());
    let replies = plugins.finished(Some(root.path()));
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].outcome.effects.len(), 1);
    send(&mut plugins, saved.clone());
    send(
        &mut plugins,
        json!({"method":"command","params":{"id":"cancel_sources"}}),
    );
    assert_eq!(plugins.finished(Some(root.path())).len(), 1);
    send(&mut plugins, saved);
    assert!(plugins.finished(Some(&dir)).is_empty());
    assert!(plugins.finished(Some(root.path())).is_empty());
    assert!(plugins.busy().is_none());
}

#[test]
fn startup_errors_do_not_echo_wasm_payloads() {
    let root = tempfile::tempdir().unwrap();
    let manifest = json!({"id":"demo","name":"Demo"});
    std::fs::write(root.path().join("plugin.json"), manifest.to_string()).unwrap();
    for len in [16, 4294967295u32] {
        let module = format!(
            r#"(module
            (memory (export "memory") 1)
            (data (i32.const 0) "{{\"error\":\"test\"}}")
            (func (export "trorpad_alloc") (param i32) (result i32) i32.const 128)
            (func (export "trorpad_free") (param i32 i32))
            (func (export "trorpad_handle") (param i32 i32) (result i64) i64.const {len}))"#
        );
        std::fs::write(
            root.path().join("plugin.wasm"),
            wat::parse_str(module).unwrap(),
        )
        .unwrap();
        let error = Loaded::load(root.path()).err().unwrap();
        assert!(error.contains("initialize"));
        assert!(!error.contains("test"));
    }
}
