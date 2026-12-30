use super::*;

#[test]
fn connecting_does_not_queue_editor_writes() {
    let mut panel = RemotePanel::new(7);
    let (tx, commands) = std::sync::mpsc::channel();
    let (_, rx) = std::sync::mpsc::channel();
    let profile = Profile::new("fixture".into());
    panel.conn = Some(Connection {
        journal_host: remote::JournalHost::from(&profile),
        profile: profile.name,
        tx, rx, paths: Default::default(), hangup: Default::default(),
    });
    let ctx = egui::Context::default();
    let save = |panel: &mut RemotePanel, expect| {
        panel.upload(&ctx, "fixture", "/index.php", vec![1], (1, 2), expect)
    };
    assert!(save(&mut panel, Some(9)).is_err());
    assert!(panel.queue.is_empty() && commands.try_recv().is_err());
    panel.connected = true;
    save(&mut panel, None).unwrap();
    assert!(matches!(commands.try_recv(), Ok(Cmd::Review { .. })));
    save(&mut panel, Some(9)).unwrap();
    assert!(matches!(commands.try_recv(), Ok(Cmd::Upload { expect: Some(9), .. })));
}

#[test]
fn upload_dialog_stays_inside_the_editor_after_refocus() {
    use egui_kittest::{Harness, kittest::Queryable};
    for (width, dark) in [(320.0, true), (920.0, false)] {
        let pal = crate::theme::palette(dark, 0, &Default::default());
        let mut panel = RemotePanel::new(9);
        let batch = panel.batch();
        batch.uploads = true;
        batch.target = "/images/".repeat(12);
        batch.add("image.png".into(), 300);
        let mut h = Harness::builder().with_size(egui::vec2(width, 420.0))
            .build_ui(move |ui| panel.batch_window(ui.ctx(), &pal));
        h.run_steps(3);
        for focused in [false, true] {
            h.event(egui::Event::WindowFocused(focused));
            h.run_steps(3);
            let rect = h.get_by_label(tr!("Скрыть")).rect();
            assert!(rect.left() >= 0.0 && rect.right() <= width && rect.bottom() <= 420.0);
        }
    }
}

#[test]
fn cancelled_mirror_keeps_local_extras_until_downloads_finish() {
    let root = std::env::temp_dir().join(format!("tror-cancel-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let extra = root.join("old.txt");
    std::fs::write(&extra, b"preserve").unwrap();
    let mut dialog = remote::sync::Dialog::new("/site".into(), root.clone(), String::new(), false);
    dialog.mode = remote::sync::Mode::Down;
    dialog.remove = true;
    dialog.local.insert("old.txt".into(), (8, None));
    dialog.remote.insert("new.txt".into(), (4, None));
    let mut panel = RemotePanel::new(9);
    panel.connected = true;
    panel.paused = true;
    panel.apply_sync(dialog);
    let before_cancel = extra.exists();
    panel.cancel_batch();
    panel.batch_tick();
    let after_cancel = std::fs::read(&extra);
    std::fs::remove_dir_all(&root).unwrap();
    assert!(before_cancel);
    assert_eq!(after_cancel.unwrap(), b"preserve");
    assert!(panel.transfers.is_empty());
}

#[test]
fn missing_upload_source_cancels_pending_server_deletions() {
    let mut panel = RemotePanel::new(9);
    let mut dialog = remote::sync::Dialog::new("/site".into(), std::env::temp_dir(), String::new(), false);
    dialog.mode = remote::sync::Mode::Up;
    dialog.remove = true;
    dialog.local.insert(format!("tror-not-here-{}", std::process::id()), (3, None));
    dialog.remote.insert("old.txt".into(), (4, None));
    panel.connected = true;
    panel.apply_sync(dialog);
    panel.batch_tick();
    let batch = panel.batch.as_ref().unwrap();
    assert_eq!(batch.failed.len(), 1);
    assert!(batch.finished.is_some() && batch.cleanup.is_none() && batch.cleaning.is_none());
    assert_eq!(panel.pending, 0);
}

#[test]
fn mirror_without_transfers_is_still_cancelled_on_disconnect() {
    let mut panel = RemotePanel::new(9);
    let mut dialog = remote::sync::Dialog::new("/site".into(), PathBuf::new(), String::new(), false);
    dialog.mode = remote::sync::Mode::Up;
    dialog.remove = true;
    dialog.remote.insert("old.txt".into(), (4, None));
    panel.connected = true;
    panel.apply_sync(dialog);
    assert!(panel.batch.as_ref().unwrap().cleanup.is_some());
    panel.disconnect();
    panel.batch_tick();
    let batch = panel.batch.as_ref().unwrap();
    assert!(batch.lost && batch.finished.is_some() && batch.cleanup.is_none());
}

#[test]
fn disconnect_discards_pending_sync() {
    let mut panel = RemotePanel::new(9);
    panel.sync = Some(remote::sync::Dialog::new("/site".into(), PathBuf::new(), String::new(), false));
    panel.disconnect();
    assert!(panel.sync.is_none());
}

fn wait(panel: &mut RemotePanel, mut done: impl FnMut(&RemotePanel) -> bool) {
    let start = std::time::Instant::now();
    while !done(panel) {
        assert!(start.elapsed().as_secs() < 20, "timeout");
        panel.poll();
        if panel.host_key.take().is_some()
            && let Some(conn) = &panel.conn
        {
            let _ = conn.tx.send(Cmd::TrustHost(true));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
#[ignore]
fn live_transfer_queue_pauses_and_retries() {
    let ctx = egui::Context::default();
    let mut panel = RemotePanel::new(9);
    panel.store = Store::default();
    panel.store.profiles.push(Profile {
        name: "t".into(),
        protocol: remote::Protocol::Sftp,
        host: "127.0.0.1".into(),
        port: 2222,
        user: "sftpu".into(),
        password: "pw".into(),
        ..Profile::new("t".into())
    });
    panel.selected = 0;
    panel.connect(&ctx);
    wait(&mut panel, |p| p.connected && p.pending == 0);
    let out = std::env::temp_dir().join(format!("tror-queue-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    panel.paused = true;
    for name in ["a.txt", "b.txt", "locked.txt"] {
        let path = format!("/home/sftpu/www/q/{name}");
        panel.save_to.insert(path.clone(), out.join(name));
        panel.send(Cmd::Download(path), name.to_owned());
    }
    assert_eq!(panel.transfers.len(), 3);
    assert!(panel.running.is_none());
    std::thread::sleep(std::time::Duration::from_millis(300));
    panel.poll();
    assert!(!out.join("a.txt").exists());
    panel.paused = false;
    panel.pump();
    wait(&mut panel, |p| p.transfers.is_empty() && p.running.is_none());
    assert_eq!(std::fs::read_to_string(out.join("a.txt")).unwrap(), "aaa\n");
    assert_eq!(std::fs::read_to_string(out.join("b.txt")).unwrap(), "bbb\n");
    assert_eq!(panel.failed.len(), 1);
    assert!(panel.failed[0].path().ends_with("locked.txt"));
    assert!(!out.join("locked.txt").exists());
    std::process::Command::new("chmod")
        .args(["644", "/home/sftpu/www/q/locked.txt"])
        .status()
        .unwrap();
    panel.retry_failed();
    wait(&mut panel, |p| p.transfers.is_empty() && p.running.is_none());
    assert!(panel.failed.is_empty());
    assert_eq!(std::fs::read_to_string(out.join("locked.txt")).unwrap(), "lll\n");
    std::fs::remove_dir_all(out).ok();
}

#[test]
#[ignore]
fn live_parallel_transfers_use_extra_connections() {
    let ctx = egui::Context::default();
    let mut panel = RemotePanel::new(7);
    panel.store = Store::default();
    let mut profile = Profile {
        name: "t".into(),
        protocol: remote::Protocol::Sftp,
        host: "127.0.0.1".into(),
        port: 2222,
        user: "sftpu".into(),
        password: "pw".into(),
        ..Profile::new("t".into())
    };
    profile.tune.max_conn = 3;
    panel.store.profiles.push(profile);
    panel.selected = 0;
    panel.connect(&ctx);
    wait(&mut panel, |p| p.connected && p.pending == 0);
    let out = std::env::temp_dir().join(format!("tror-lanes-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    for i in 1..=6 {
        let path = format!("/home/sftpu/www/q/p{i}.txt");
        panel.save_to.insert(path.clone(), out.join(format!("p{i}.txt")));
        panel.send(Cmd::Download(path), format!("p{i}"));
    }
    assert_eq!(panel.lanes.len(), 2);
    let mut busy_lanes = 0;
    wait(&mut panel, |p| {
        busy_lanes = busy_lanes.max(p.lanes.iter().filter(|l| l.busy()).count());
        p.transfers.is_empty() && p.running.is_none() && p.lanes.iter().all(|l| !l.busy())
    });
    assert!(busy_lanes > 0);
    for i in 1..=6 {
        let text = std::fs::read_to_string(out.join(format!("p{i}.txt"))).unwrap();
        assert!(text.starts_with(&format!("p{i}\n")) && text.len() > 1_000_000);
    }
    assert!(panel.failed.is_empty());
    std::fs::remove_dir_all(out).ok();
}

#[test]
#[ignore]
fn live_drag_out_downloads_only_when_asked() {
    let ctx = egui::Context::default();
    let mut panel = RemotePanel::new(8);
    panel.store = Store::default();
    panel.store.profiles.push(Profile {
        name: "t".into(),
        protocol: remote::Protocol::Sftp,
        host: "127.0.0.1".into(),
        port: 2222,
        user: "sftpu".into(),
        password: "pw".into(),
        ..Profile::new("t".into())
    });
    panel.selected = 0;
    panel.connect(&ctx);
    wait(&mut panel, |p| p.connected && p.pending == 0);
    let item = vec![("/home/sftpu/www/q/a.txt".to_owned(), false)];
    panel.prepare_drag_out(item.clone()).unwrap();
    for _ in 0..10 {
        panel.feed_promise();
        panel.poll();
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(panel.transfers.is_empty() && panel.running.is_none());
    assert!(panel.batch.is_none());
    panel.abandon_drag_out();
    assert!(panel.out_drag.is_none());
    let promise = panel.prepare_drag_out(item).unwrap();
    promise.ask();
    let tops = panel.out_drag.clone().unwrap().1;
    let start = std::time::Instant::now();
    while panel.promise.is_some() {
        assert!(start.elapsed().as_secs() < 20, "timeout");
        panel.feed_promise();
        panel.poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&tops[0]).unwrap(), "aaa\n");
}

#[test]
fn upload_result_opens_only_confirmed_files_or_the_destination_folder() {
    use egui_kittest::{Harness, kittest::Queryable};
    use std::sync::mpsc::channel;

    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("css");
    std::fs::create_dir(&folder).unwrap();
    for name in ["css/style.css", "a.php", "б.twig", "fail.js"] {
        std::fs::write(root.path().join(name), name).unwrap();
    }
    for (names, expected, directory) in [
        (vec!["a.php"], vec!["/site/a.php"], false),
        (vec!["б.twig", "a.php"], vec!["/site/a.php", "/site/б.twig"], false),
        (vec!["fail.js", "a.php"], vec!["/site/a.php"], false),
        (vec!["fail.js"], vec![], false),
        (vec!["css"], vec![], true),
        (vec!["a.php", "css"], vec![], true),
    ] {
        let mut panel = RemotePanel::new(9);
        let (tx, commands) = channel();
        let (events, rx) = channel();
        let profile = Profile::new("upload".into());
        panel.conn = Some(Connection {
            journal_host: remote::JournalHost::from(&profile),
            profile: profile.name,
            tx, rx, paths: Default::default(), hangup: Default::default(),
        });
        panel.connected = true;
        panel.put_local(names.iter().map(|n| root.path().join(n)).collect(), "/site");
        for _ in &names {
            let Cmd::Upload { path, .. } = commands.try_recv().unwrap() else { panic!("expected upload") };
            let event = if path.ends_with("fail.js") {
                Event::Failed { path, error: "denied".into() }
            } else {
                Event::Uploaded { path, doc: None, change: None }
            };
            events.send(event).unwrap();
            panel.poll();
        }
        panel.batch_tick();
        assert!(panel.batch.as_ref().unwrap().finished.is_some());
        assert!(commands.try_iter().all(|c| matches!(c, Cmd::List(_))));
        let pal = crate::theme::palette(true, 0, &Default::default());
        let mut h = Harness::builder().with_size(egui::vec2(320., 420.))
            .with_context_setup(|ctx| crate::theme::install_fonts(ctx, None, None, &[], 4).unwrap())
            .build_ui_state(move |ui, panel: &mut RemotePanel| panel.batch_window(ui.ctx(), &pal), panel);
        h.run_steps(4);
        assert_eq!(h.query_by_label(tr!("Открыть")).is_some(), !expected.is_empty(), "{names:?}");
        assert_eq!(h.query_by_label(tr!("Открыть папку")).is_some(), directory, "{names:?}");
        if directory {
            h.get_by_label(tr!("Открыть папку")).click();
            h.run_steps(3);
            assert!(matches!(commands.try_recv(), Ok(Cmd::List(dir)) if dir == "/site"));
        } else if !expected.is_empty() {
            h.get_by_label(tr!("Открыть")).click();
            h.run_steps(3);
            assert!(h.state().batch.is_none());
            for path in expected {
                let cmd = commands.try_recv().unwrap();
                assert!(matches!(cmd, Cmd::Editor(..)));
                assert!(matches!(cmd.operation(), Cmd::Download(p) if p == path));
            }
        }
        assert!(commands.try_recv().is_err());
    }
}
