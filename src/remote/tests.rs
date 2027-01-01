use super::*;

#[test]
fn keepalive_respects_protocol_defaults_and_host_settings() {
    for protocol in Protocol::ALL {
        let mut profile = Profile { protocol, ..Default::default() };
        let default = if protocol == Protocol::Sftp { 25 } else { 60 };
        assert_eq!(idle_interval(&profile), Duration::from_secs(default));
        for (setting, seconds) in [(1, 5), (25, 25), (120, 120), (4000, 3600)] {
            profile.tune.keepalive = setting;
            assert_eq!(idle_interval(&profile), Duration::from_secs(seconds));
        }
    }
}

#[test]
fn paths() {
    assert_eq!(join("/var/www", "index.php"), "/var/www/index.php");
    assert_eq!(join("/", "etc"), "/etc");
    assert_eq!(parent("/var/www/site"), "/var/www");
    assert_eq!(parent("/var"), "/");
    assert_eq!(parent("/"), "/");
    assert_eq!(file_name("/var/www/index.php"), "index.php");
}

#[test]
fn store_roundtrip_masks_password() {
    let _guard = crate::remote::vault::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::remote::vault::reset_for_test();
    crate::remote::vault::set_in_file(true);
    let dir = std::env::temp_dir().join(format!("tror-test-{}", std::process::id()));
    let path = dir.join("connections.json");
    let mut store = Store::load(Some(path.clone()));
    assert!(store.profiles.is_empty());
    store.profiles.push(Profile {
        name: "Клиент".into(),
        protocol: Protocol::Ftp,
        host: "example.org".into(),
        port: 21,
        user: "admin".into(),
        password: "s3cret пароль".into(),
        key_file: String::new(),
        passphrase: String::new(),
        directory: "/www".into(),
        url: "https://example.org".into(),
        insecure_tls: false,
        ..Default::default()
    });
    store
        .known_hosts
        .insert("example.org:22".into(), "ab12".into());
    store.save().unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("s3cret"));
    assert!(raw.contains("example.org"));
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions())
            & 0o777,
        0o600
    );
    let loaded = Store::load(Some(path));
    assert_eq!(loaded.profiles, store.profiles);
    assert_eq!(loaded.known_hosts, store.known_hosts);
    std::fs::remove_dir_all(dir).ok();
}

fn vault_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tror-vault-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("connections.json")
}

fn sample() -> Profile {
    Profile {
        name: "Клиент".into(),
        host: "example.org".into(),
        user: "admin".into(),
        password: "s3cret".into(),
        ..Profile::new("x".into())
    }
}

#[test]
fn old_masked_passwords_move_to_the_vault() {
    let _guard = crate::remote::vault::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::remote::vault::reset_for_test();
    MIGRATED.store(false, Ordering::Relaxed);
    let path = vault_dir("migrate");
    let hidden = masked::hide("s3cret");
    std::fs::write(
        &path,
        format!(r#"{{"profiles":[{{"name":"Клиент","host":"example.org","port":22,"user":"admin","password":"{hidden}"}}],"databases":[{{"name":"b","password":"{}"}}]}}"#, masked::hide("dbpw")),
    )
    .unwrap();
    let store = Store::load(Some(path.clone()));
    assert_eq!(store.profiles[0].password, "s3cret");
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(!raw.contains(&hidden), "{raw}");
    assert!(raw.contains("example.org"));
    crate::remote::vault::reset_cache_for_test();
    let again = Store::load(Some(path.clone()));
    assert_eq!(again.profiles[0].password, "s3cret");
    assert_eq!(again.databases[0].password, "dbpw");
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn switching_modes_moves_passwords_both_ways() {
    let _guard = crate::remote::vault::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::remote::vault::reset_for_test();
    let path = vault_dir("switch");
    let mut store = Store::load(Some(path.clone()));
    store.profiles.push(sample());
    store.save().unwrap();
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains(&masked::hide("s3cret"))
    );
    Store::switch_vault(Some(path.clone()), true).unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains(&masked::hide("s3cret"))
    );
    assert!(
        crate::remote::vault::backend::ENTRIES
            .lock()
            .unwrap()
            .is_empty()
    );
    Store::switch_vault(Some(path.clone()), false).unwrap();
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains(&masked::hide("s3cret"))
    );
    crate::remote::vault::reset_cache_for_test();
    assert_eq!(
        Store::load(Some(path.clone())).profiles[0].password,
        "s3cret"
    );
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn broken_vault_keeps_passwords_in_file_and_loses_nothing() {
    let _guard = crate::remote::vault::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::remote::vault::reset_for_test();
    let path = vault_dir("broken");
    let mut store = Store::load(Some(path.clone()));
    store.profiles.push(sample());
    store.save().unwrap();
    crate::remote::vault::reset_cache_for_test();
    crate::remote::vault::backend::BROKEN.store(true, Ordering::Relaxed);
    let mut locked = Store::load(Some(path.clone()));
    assert!(locked.locked);
    let mut other = sample();
    other.name = "Новый".into();
    other.password = "fresh".into();
    locked.profiles.push(other);
    locked.save().unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains(&masked::hide("fresh"))
    );
    assert!(Store::switch_vault(Some(path.clone()), false).is_err());
    crate::remote::vault::backend::BROKEN.store(false, Ordering::Relaxed);
    crate::remote::vault::reset_cache_for_test();
    let fine = Store::load(Some(path.clone()));
    assert_eq!(fine.profiles[0].password, "s3cret");
    assert_eq!(fine.profiles[1].password, "fresh");
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn entries_sorted_dirs_first() {
    let mut entries = vec![
        Entry {
            name: "b.php".into(),
            is_dir: false,
            size: 1,
            mtime: None,
            ..Default::default()
        },
        Entry {
            name: "Zeta".into(),
            is_dir: true,
            size: 0,
            mtime: None,
            ..Default::default()
        },
        Entry {
            name: "a.php".into(),
            is_dir: false,
            size: 1,
            mtime: None,
            ..Default::default()
        },
        Entry {
            name: "alpha".into(),
            is_dir: true,
            size: 0,
            mtime: None,
            ..Default::default()
        },
    ];
    sort(&mut entries);
    let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["alpha", "Zeta", "a.php", "b.php"]);
}

fn exercise(protocol: Protocol, port: u16) {
    let profile = Profile {
        name: "test".into(),
        protocol,
        host: "127.0.0.1".into(),
        port,
        user: "jozef".into(),
        password: "secret".into(),
        key_file: String::new(),
        passphrase: String::new(),
        directory: String::new(),
        url: String::new(),
        insecure_tls: protocol == Protocol::Ftps,
        ..Default::default()
    };
    let conn = connect(&profile, None, || {});
    let next = || loop {
        match conn
            .rx
            .recv_timeout(Duration::from_secs(20))
            .expect("ответ сервера")
        {
            Event::Log(..) | Event::Progress { .. } => {}
            event => break event,
        }
    };
    let home = loop {
        match next() {
            Event::HostKey {
                fingerprint,
                changed,
            } => {
                assert_eq!(fingerprint.len(), 64);
                assert!(!changed);
                conn.tx.send(Cmd::TrustHost(true)).unwrap();
            }
            Event::Connected { home, .. } => break home,
            Event::Closed(e) | Event::Error(e) => panic!("{e}"),
            _ => panic!("неожиданное событие"),
        }
    };
    let www = join(&home, "www");
    conn.tx.send(Cmd::List(www.clone())).unwrap();
    let Event::Listing { entries, .. } = next() else {
        panic!("нет списка")
    };
    let names: Vec<_> = entries
        .iter()
        .map(|e| (e.name.as_str(), e.is_dir))
        .collect();
    assert_eq!(names[0], ("css", true));
    assert!(names.contains(&("index.php", false)));

    let file = join(&www, &format!("tror-{}.txt", protocol.label()));
    let body = "привет\nсервер".as_bytes().to_vec();
    conn.tx
        .send(Cmd::Upload {
            path: file.clone(),
            data: body.clone(),
            doc: Some((7, 9)),
            expect: None,
        })
        .unwrap();
    let Event::Uploaded { doc, .. } = next() else {
        panic!("нет загрузки")
    };
    assert_eq!(doc, Some((7, 9)));
    conn.tx.send(Cmd::Download(file.clone())).unwrap();
    let Event::Downloaded { data, .. } = next() else {
        panic!("нет файла")
    };
    assert_eq!(data, body);

    let (reply, result) = channel();
    conn.tx.send(Cmd::Draft(file.clone(), reply)).unwrap();
    assert_eq!(result.recv_timeout(Duration::from_secs(20)).unwrap().unwrap(), body);

    let cancelled = Arc::new(EditorTransfer::new(file.clone(), None));
    cancelled.cancel_open();
    conn.tx.send(Cmd::Editor(cancelled, Box::new(Cmd::Download(file.clone())))).unwrap();
    assert!(matches!(next(), Event::EditorRead { data, .. } if data.is_empty()));
    let opening = Arc::new(EditorTransfer::new(file.clone(), None));
    conn.tx.send(Cmd::Editor(opening.clone(), Box::new(Cmd::Download(file.clone())))).unwrap();
    assert!(matches!(next(), Event::EditorRead { data, .. } if data == body));
    assert_eq!(opening.status().1, body.len() as u64);
    let sending = Arc::new(EditorTransfer::new(file.clone(), Some(7)));
    sending.cancel_open();
    let upload = Cmd::Upload {
        path: file.clone(), data: body.clone(), doc: Some((7, 9)),
        expect: Some(crate::text::document::content_hash(&body)),
    };
    let tracked = Cmd::Editor(sending, Box::new(upload));
    assert!(!tracked.retry_after_disconnect());
    conn.tx.send(tracked).unwrap();
    assert!(matches!(next(), Event::Uploaded { doc: Some((7, 9)), .. }));

    let dir = join(&www, &format!("dir-{}", protocol.label()));
    conn.tx.send(Cmd::Mkdir(dir.clone())).unwrap();
    assert!(matches!(next(), Event::FolderCreated(p) if p == dir));
    let moved = join(&dir, "moved.txt");
    conn.tx.send(Cmd::Rename(file, moved.clone())).unwrap();
    assert!(matches!(next(), Event::Moved { to, .. } if to == moved));
    let deep = join(&dir, "a/b/deep.bin");
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    conn.tx
        .send(Cmd::Upload {
            path: deep.clone(),
            data: big.clone(),
            doc: None,
            expect: None,
        })
        .unwrap();
    assert!(matches!(next(), Event::Uploaded { .. }));
    conn.tx.send(Cmd::Walk(dir.clone())).unwrap();
    let Event::Walked { files, .. } = next() else {
        panic!("нет обхода")
    };
    assert_eq!(
        files,
        vec![(deep.clone(), 300_000), (moved.clone(), body.len() as u64)]
    );
    let local = std::env::temp_dir().join(format!("tror-sync-live-{}", std::process::id()));
    std::fs::create_dir(&local).unwrap();
    let dialog = sync::Dialog::new(dir.clone(), local.clone(), String::new(), false);
    conn.tx.send(Cmd::Sync { dialog: Box::new(dialog), verify: false }).unwrap();
    let Event::Scanned { dialog, verified: false } = next() else {
        panic!("нет сравнения")
    };
    assert_eq!(dialog.plan().down.len(), 2);
    std::fs::write(local.join("new.txt"), b"new").unwrap();
    conn.tx.send(Cmd::Sync { dialog, verify: true }).unwrap();
    assert!(matches!(next(), Event::Error(_)));
    std::fs::remove_dir_all(local).unwrap();

    let missing = join(&dir, "gone.txt");
    let save = |path: &str| Cmd::Upload {
        path: path.to_owned(),
        data: b"edited".to_vec(),
        doc: Some((7, 10)),
        expect: Some(crate::text::document::content_hash(&body)),
    };
    conn.tx.send(save(&missing)).unwrap();
    assert!(matches!(next(), Event::Failed { path, .. } if path == missing));
    let changed = vec![42; 8 * 1024 * 1024 + 1];
    conn.tx.send(Cmd::Upload {
        path: moved.clone(), data: changed.clone(), doc: None, expect: None,
    }).unwrap();
    assert!(matches!(next(), Event::Uploaded { .. }));
    conn.tx.send(Cmd::Review { path: moved.clone(), doc: (7, 10) }).unwrap();
    assert!(matches!(next(), Event::Conflict { server, .. } if server == changed));
    conn.tx.send(Cmd::Upload {
        path: moved.clone(), data: changed.clone(), doc: Some((7, 10)),
        expect: Some(crate::text::document::content_hash(&body)),
    }).unwrap();
    assert!(matches!(next(), Event::Uploaded { doc: Some((7, 10)), .. }));
    conn.tx.send(save(&moved)).unwrap();
    assert!(matches!(next(), Event::Conflict { server, .. } if server == changed));
    conn.tx.send(Cmd::Download(deep)).unwrap();
    let Event::Downloaded { data, .. } = next() else {
        panic!("нет файла")
    };
    assert!(data == big);
    conn.tx
        .send(Cmd::Delete {
            path: dir.clone(),
            dir: true,
        })
        .unwrap();
    assert!(matches!(next(), Event::Changed(p) if p == www));
    conn.tx.send(Cmd::List(www.clone())).unwrap();
    let Event::Listing { entries, .. } = next() else {
        panic!("нет списка")
    };
    assert!(entries.iter().all(|e| !e.name.starts_with("dir-")));
    conn.tx
        .send(Cmd::Download(join(&www, "missing.txt")))
        .unwrap();
    assert!(matches!(next(), Event::Failed { .. }));
}

#[test]
fn watchdog_closes_a_stuck_connection() {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let peer = Arc::new(std::sync::Mutex::new(Some(listener.accept().unwrap().0)));
    let escaped = Arc::new(AtomicBool::new(false));
    let escape = {
        let (peer, escaped) = (peer.clone(), escaped.clone());
        Box::new(move || {
            escaped.store(true, Ordering::Relaxed);
            peer.lock().unwrap().take();
        })
    };
    let watch = Watchdog::new(
        Duration::from_millis(600),
        Duration::from_millis(600),
        Default::default(),
        escape,
    );
    watch.watch(stream.try_clone().ok(), "[SFTP]");
    let started = std::time::Instant::now();
    let read = watch.guard(|| stream.read(&mut [0u8; 8]));
    assert!(matches!(read, Ok(0) | Err(_)));
    assert!(watch.fired());
    assert!(started.elapsed() < Duration::from_secs(5));
    if cfg!(unix) {
        assert!(!escaped.load(Ordering::Relaxed));
        let quick = watch.guard(|| 1);
        assert_eq!(quick, 1);
        assert!(!watch.fired());
    }
}

#[test]
fn watchdog_releases_the_panel_when_the_call_never_returns() {
    let escaped = Arc::new(AtomicBool::new(false));
    let flag = escaped.clone();
    let escape = Box::new(move || flag.store(true, Ordering::Relaxed));
    let watch = Watchdog::new(
        Duration::from_millis(300),
        Duration::from_millis(300),
        Default::default(),
        escape,
    );
    watch.watch(None, "[SFTP]");
    let started = std::time::Instant::now();
    watch.guard(|| {
        while !escaped.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    assert!(escaped.load(Ordering::Relaxed));
    assert!(watch.gone());
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn stalls_are_recognised() {
    assert!(timed_out("[Session(-9)] Timed out waiting on socket"));
    assert!(timed_out("Resource temporarily unavailable (os error 11)"));
    assert!(timed_out(
        "Попытка установить соединение была безуспешной (os error 10060)"
    ));
    assert!(!timed_out("[SFTP(2)] no such file"));
}

#[cfg(unix)]
#[test]
#[ignore]
fn live_stalled_server_reconnects_quickly() {
    let profile = Profile {
        name: "p".into(),
        host: "127.0.0.1".into(),
        port: 2222,
        user: "sftpu".into(),
        password: "test123".into(),
        ..Default::default()
    };
    let conn = connect(&profile, None, || {});
    loop {
        match conn.rx.recv_timeout(Duration::from_secs(20)).unwrap() {
            Event::HostKey { .. } => conn.tx.send(Cmd::TrustHost(true)).unwrap(),
            Event::Connected { .. } => break,
            _ => {}
        }
    }
    let signal = |sig: &str| {
        let found = std::process::Command::new("pgrep")
            .args(["-u", "sftpu"])
            .output()
            .unwrap();
        for pid in String::from_utf8_lossy(&found.stdout).split_whitespace() {
            std::process::Command::new("kill")
                .args([sig, pid])
                .status()
                .unwrap();
        }
    };
    signal("-STOP");
    let started = std::time::Instant::now();
    conn.tx.send(Cmd::List("/home/sftpu/www".into())).unwrap();
    let event = loop {
        match conn.rx.recv_timeout(Duration::from_secs(120)).unwrap() {
            Event::Log(..) | Event::Progress { .. } => {}
            event => break event,
        }
    };
    signal("-CONT");
    assert!(matches!(event, Event::Listing { .. }));
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[test]
#[ignore]
fn live_dropbear_saves_a_large_file() {
    let target = "/home/sftponly/rw/big.php";
    std::fs::write(target, "old\n").unwrap();
    let profile = Profile {
        name: "dropbear".into(),
        host: "127.0.0.1".into(),
        port: 2224,
        user: "sftponly".into(),
        password: "test123".into(),
        ..Default::default()
    };
    let conn = connect(&profile, None, || {});
    let next = || loop {
        match conn
            .rx
            .recv_timeout(Duration::from_secs(12))
            .expect("ответ сервера")
        {
            Event::Log(..) | Event::Progress { .. } => {}
            event => break event,
        }
    };
    loop {
        match next() {
            Event::HostKey { .. } => conn.tx.send(Cmd::TrustHost(true)).unwrap(),
            Event::Connected { .. } => break,
            Event::Closed(e) | Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    let sizes = [
        120_000u32, 26_096, 26_096, 5_000, 26_096, 11_000, 300_000, 26_096, 12_345, 26_096, 700,
        26_096,
    ];
    for (round, size) in sizes.into_iter().chain(sizes).enumerate() {
        let data: Vec<u8> = (0..size + round as u32)
            .map(|i| b"abcdefghij\n"[(i % 11) as usize])
            .collect();
        conn.tx.send(Cmd::Download(target.into())).unwrap();
        assert!(matches!(next(), Event::Downloaded { .. }));
        conn.tx.send(Cmd::List("/home/sftponly/rw".into())).unwrap();
        assert!(matches!(next(), Event::Listing { .. }));
        let started = std::time::Instant::now();
        conn.tx
            .send(Cmd::Upload {
                path: target.into(),
                data: data.clone(),
                doc: None,
                expect: None,
            })
            .unwrap();
        let event = next();
        if let Event::Failed { error, .. } | Event::Error(error) | Event::Closed(error) = &event {
            panic!("{error}");
        }
        assert!(matches!(event, Event::Uploaded { .. }));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "round {round}: {:?}",
            started.elapsed()
        );
        assert_eq!(std::fs::read(target).unwrap(), data);
    }
}

#[cfg(unix)]
#[test]
#[ignore]
fn live_dropbear_disconnect_closes_the_session() {
    let established = || {
        std::fs::read_to_string("/proc/net/tcp")
            .unwrap()
            .lines()
            .filter(|l| l.contains(":08B0 ") && l.split_whitespace().nth(3) == Some("01"))
            .count()
    };
    let before = established();
    let profile = Profile {
        name: "dropbear".into(),
        host: "127.0.0.1".into(),
        port: 2224,
        user: "sftponly".into(),
        password: "test123".into(),
        ..Default::default()
    };
    let conn = connect(&profile, Some(String::new()), || {});
    loop {
        match conn
            .rx
            .recv_timeout(Duration::from_secs(12))
            .expect("ответ сервера")
        {
            Event::HostKey { .. } => conn.tx.send(Cmd::TrustHost(true)).unwrap(),
            Event::Connected { .. } => break,
            Event::Closed(e) | Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    assert!(established() > before);
    drop(conn);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(established(), before);
}

#[cfg(unix)]
#[test]
#[ignore]
fn live_dropbear_disconnect_interrupts_a_stuck_operation() {
    let established = || {
        std::fs::read_to_string("/proc/net/tcp")
            .unwrap()
            .lines()
            .filter(|l| l.contains(":08B0 ") && l.split_whitespace().nth(3) == Some("01"))
            .count()
    };
    let before = established();
    let profile = Profile {
        name: "dropbear".into(),
        host: "127.0.0.1".into(),
        port: 2224,
        user: "sftponly".into(),
        password: "test123".into(),
        ..Default::default()
    };
    let conn = connect(&profile, Some(String::new()), || {});
    loop {
        match conn
            .rx
            .recv_timeout(Duration::from_secs(12))
            .expect("ответ сервера")
        {
            Event::HostKey { .. } => conn.tx.send(Cmd::TrustHost(true)).unwrap(),
            Event::Connected { .. } => break,
            Event::Closed(e) | Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    let child = std::process::Command::new("pgrep")
        .args(["-n", "-f", "dropbear -p 2224"])
        .output()
        .unwrap();
    let child = String::from_utf8_lossy(&child.stdout).trim().to_owned();
    std::process::Command::new("kill")
        .args(["-STOP", &child])
        .status()
        .unwrap();
    conn.tx.send(Cmd::List("/home/sftponly".into())).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    drop(conn);
    std::thread::sleep(Duration::from_millis(1500));
    let left = established();
    std::process::Command::new("kill")
        .args(["-CONT", &child])
        .status()
        .unwrap();
    assert_eq!(left, before);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(established(), before);
}

#[cfg(unix)]
#[test]
#[ignore]
fn live_forced_sftp_account_saves_without_hanging() {
    let target = "/home/sftponly/www/a.txt";
    std::fs::write(target, "old\n").unwrap();
    let profile = Profile {
        name: "only".into(),
        host: "127.0.0.1".into(),
        port: 2223,
        user: "sftponly".into(),
        password: "test123".into(),
        ..Default::default()
    };
    let conn = connect(&profile, None, || {});
    let next = || loop {
        match conn
            .rx
            .recv_timeout(Duration::from_secs(20))
            .expect("ответ сервера")
        {
            Event::Log(..) | Event::Progress { .. } => {}
            event => break event,
        }
    };
    loop {
        match next() {
            Event::HostKey { .. } => conn.tx.send(Cmd::TrustHost(true)).unwrap(),
            Event::Connected { .. } => break,
            Event::Closed(e) | Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    let started = std::time::Instant::now();
    conn.tx
        .send(Cmd::Upload {
            path: target.into(),
            data: b"new content".to_vec(),
            doc: None,
            expect: None,
        })
        .unwrap();
    let event = next();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(matches!(event, Event::Uploaded { .. }));
    assert_eq!(std::fs::read_to_string(target).unwrap(), "new content");
    let left: Vec<_> = std::fs::read_dir("/home/sftponly/www")
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
}

#[cfg(unix)]
#[test]
#[ignore]
fn live_sftp_upload_overwrites_in_place() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let base = std::env::temp_dir().join("tror-upload-test");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o777)).unwrap();
    let target = base.join("index.php");
    std::fs::write(&target, "old").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o666)).unwrap();
    let profile = Profile {
        name: "test".into(),
        host: "127.0.0.1".into(),
        port: 2222,
        user: "jozef".into(),
        password: "secret".into(),
        ..Default::default()
    };
    let conn = connect(&profile, None, || {});
    let next = || loop {
        match conn
            .rx
            .recv_timeout(Duration::from_secs(20))
            .expect("ответ сервера")
        {
            Event::Log(..) | Event::Progress { .. } => {}
            event => break event,
        }
    };
    loop {
        match next() {
            Event::HostKey { .. } => conn.tx.send(Cmd::TrustHost(true)).unwrap(),
            Event::Connected { .. } => break,
            Event::Closed(e) | Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    conn.tx
        .send(Cmd::Upload {
            path: target.to_string_lossy().into_owned(),
            data: b"new content".to_vec(),
            doc: None,
            expect: None,
        })
        .unwrap();
    let _ = next();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new content");
    assert_eq!(
        std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o666
    );
    let left: Vec<_> = std::fs::read_dir(&base)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
    let before = std::fs::metadata(&target).unwrap();
    let link = base.join("linked.php");
    std::os::unix::fs::symlink("index.php", &link).unwrap();
    conn.tx.send(Cmd::Upload {
        path: link.to_string_lossy().into_owned(),
        data: b"edited via link".to_vec(),
        doc: Some((11, 2)),
        expect: Some(crate::text::document::content_hash(b"new content")),
    }).unwrap();
    assert!(matches!(next(), Event::Uploaded { .. }));
    assert!(link.is_symlink());
    assert_eq!(std::fs::read(&target).unwrap(), b"edited via link");
    let after = std::fs::metadata(&target).unwrap();
    assert_eq!(after.ino(), before.ino());
    assert_eq!(after.mode(), before.mode());
    assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
    assert_eq!(std::fs::read_dir(&base).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
#[ignore]
fn live_sftp_delete_keeps_symlink_targets() {
    let base = std::env::temp_dir().join("tror-link-test");
    let _ = std::fs::remove_dir_all(&base);
    let doomed = base.join("doomed");
    let keep = base.join("keep");
    std::fs::create_dir_all(&doomed).unwrap();
    std::fs::create_dir_all(&keep).unwrap();
    std::fs::write(keep.join("data.txt"), "important").unwrap();
    std::fs::write(doomed.join("a.txt"), "x").unwrap();
    std::os::unix::fs::symlink(&keep, doomed.join("link")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    for dir in [&base, &doomed, &keep] {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    }
    let profile = Profile {
        name: "test".into(),
        host: "127.0.0.1".into(),
        port: 2222,
        user: "jozef".into(),
        password: "secret".into(),
        ..Default::default()
    };
    let conn = connect(&profile, None, || {});
    let next = || loop {
        match conn
            .rx
            .recv_timeout(Duration::from_secs(20))
            .expect("ответ сервера")
        {
            Event::Log(..) | Event::Progress { .. } => {}
            event => break event,
        }
    };
    loop {
        match next() {
            Event::HostKey { .. } => conn.tx.send(Cmd::TrustHost(true)).unwrap(),
            Event::Connected { .. } => break,
            Event::Closed(e) | Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    conn.tx
        .send(Cmd::Delete {
            path: doomed.to_string_lossy().into_owned(),
            dir: true,
        })
        .unwrap();
    let _ = next();
    assert!(!doomed.exists(), "папка не удалена");
    assert!(
        keep.join("data.txt").exists(),
        "удалено содержимое по ссылке"
    );
}

#[test]
#[ignore]
fn live_sftp_runs_a_command_and_returns_its_output() {
    let profile = Profile {
        name: "test".into(),
        host: "127.0.0.1".into(),
        port: 2222,
        user: "jozef".into(),
        password: "secret".into(),
        ..Default::default()
    };
    let (session, _) = open_session(&profile, None, &|_, _| true).unwrap();
    let mut backend = Backend::sftp(session, None).unwrap();
    let (code, out, err) = backend
        .run("echo hi; echo oops >&2; exit 3", "test")
        .unwrap();
    assert_eq!((code, out.trim(), err.trim()), (3, "hi", "oops"));
    let (code, out, _) = backend
        .run("head -c 3000000 /dev/zero | tr '\\0' a", "test")
        .unwrap();
    assert_eq!((code, out.len()), (0, 1 << 20));
}

#[test]
#[ignore]
fn live_sftp_server() {
    exercise(Protocol::Sftp, 2222);
}

#[test]
#[ignore]
fn live_ftp_server() {
    exercise(Protocol::Ftp, 2121);
}

#[test]
#[ignore]
fn live_ftp_behind_nat_lists_folders() {
    let mut profile = Profile::new("x".into());
    profile.protocol = Protocol::Ftp;
    profile.host = "198.51.100.7".into();
    profile.port = 2125;
    profile.user = "jozef".into();
    profile.password = "secret".into();
    let (mut backend, home) = connect_ftp(&profile).unwrap();
    assert!(backend.list(&home).is_ok());
    assert!(test(&profile, None).is_ok());
}

#[test]
fn internal_data_addresses_are_replaced() {
    let at = |text: &str| text.parse::<std::net::SocketAddr>().unwrap();
    let public = at("80.78.246.145:21");
    assert_eq!(
        data_address(at("192.168.0.87:41975"), public),
        at("80.78.246.145:41975")
    );
    assert_eq!(
        data_address(at("10.0.0.5:5000"), public),
        at("80.78.246.145:5000")
    );
    assert_eq!(
        data_address(at("100.64.1.2:5000"), public),
        at("80.78.246.145:5000")
    );
    assert_eq!(
        data_address(at("0.0.0.0:5000"), at("192.168.1.10:21")),
        at("192.168.1.10:5000")
    );
    assert_eq!(
        data_address(at("192.168.1.10:5000"), at("192.168.1.11:21")),
        at("192.168.1.10:5000")
    );
    assert_eq!(
        data_address(at("80.78.246.146:5000"), public),
        at("80.78.246.146:5000")
    );
}

#[test]
#[ignore]
fn live_ftps_server() {
    exercise(Protocol::Ftps, 2122);
    let mut profile = Profile::new("x".into());
    profile.protocol = Protocol::Ftps;
    profile.host = "127.0.0.1".into();
    profile.port = 2122;
    profile.user = "jozef".into();
    profile.password = "secret".into();
    let error = connect_ftp(&profile)
        .err()
        .expect("самоподписанный сертификат принят");
    assert!(error.contains("защищённое соединение"), "{error}");
}

#[test]
#[ignore]
fn live_sftp_rejects_wrong_password_and_changed_key() {
    let mut profile = Profile::new("x".into());
    profile.host = "127.0.0.1".into();
    profile.port = 2222;
    profile.user = "jozef".into();
    profile.password = "wrong".into();
    let conn = connect(&profile, Some("00".repeat(32)), || {});
    let next = || loop {
        match conn.rx.recv_timeout(Duration::from_secs(20)) {
            Ok(Event::Log(..)) | Ok(Event::Progress { .. }) => {}
            other => break other,
        }
    };
    let Ok(Event::HostKey { changed, .. }) = next() else {
        panic!("нет запроса ключа")
    };
    assert!(changed);
    conn.tx.send(Cmd::TrustHost(true)).unwrap();
    assert!(matches!(next(), Ok(Event::Closed(_))));
}

fn names_params() -> SearchParams {
    SearchParams {
        root: "/w".into(),
        query: String::new(),
        content: false,
        excludes: Vec::new(),
        case: false,
        word: false,
        regex: false,
        files_only: false,
        mask: String::new(),
    }
}

#[test]
fn extract_commands() {
    assert_eq!(
        extract_command("/w/it's.tar.gz", None).as_deref(),
        Some("cd '/w' && tar -xzf 'it'\\''s.tar.gz'")
    );
    assert_eq!(
        extract_command("/w/a.sql.GZ", None).as_deref(),
        Some("cd '/w' && gzip -dc 'a.sql.GZ' > 'a.sql'")
    );
    assert!(
        extract_command("/w/a.zip", None)
            .unwrap()
            .contains("unzip -oq 'a.zip'")
    );
    assert_eq!(
        extract_command("/w/a.tar.gz", Some("/w/a")).as_deref(),
        Some("mkdir -p '/w/a' && cd '/w/a' && tar -xzf '/w/a.tar.gz'")
    );
    assert_eq!(archive_stem("/w/site.backup.tar.xz"), Some("site.backup"));
    assert!(is_archive("/w/b.TGZ"));
    assert!(!is_archive("/w/b.php"));
}

#[test]
fn search_command_and_grep_parsing() {
    let params = SearchParams {
        root: "/var/www/site".into(),
        query: "it's $x".into(),
        content: true,
        excludes: vec![
            "bitrix/cache".into(),
            " node_modules ".into(),
            String::new(),
        ],
        case: false,
        word: false,
        regex: false,
        files_only: false,
        mask: String::new(),
    };
    let cmd = search_command(&params);
    assert!(cmd.contains("find -H '/var/www/site' \\( -path '*/bitrix/cache' -o -name 'node_modules' \\) -prune -o -type f"));
    assert!(cmd.contains("grep -InH -i -F -e 'it'\\''s $x' --"));
    let names = search_command(&SearchParams {
        content: false,
        query: "a*b".into(),
        excludes: Vec::new(),
        ..params
    });
    assert!(names.contains("find -H '/var/www/site' -iname '*a\\*b*' -print"));
    let filtered = search_command(&SearchParams {
        mask: ".php, *.css".into(),
        content: true,
        ..names_params()
    });
    assert!(filtered.contains("-iname '*.php' -o -iname '*.css'"));
    let strict = search_command(&SearchParams {
        content: true,
        query: "x".into(),
        case: true,
        word: true,
        regex: true,
        ..names_params()
    });
    assert!(strict.contains("grep -InH -w -E -e 'x' --"));
    let named = search_command(&SearchParams {
        content: false,
        query: "Index.PHP".into(),
        word: true,
        ..names_params()
    });
    assert!(named.contains("RE='(^|[^[:alnum:]_])(index\\.php)([^[:alnum:]_]|$)' awk -F/ 'tolower($NF) ~ ENVIRON[\"RE\"]'"));

    assert_eq!(
        parse_grep_line("/www/a:b.php:12:  echo $x; // 3:4"),
        Some(("/www/a:b.php".into(), 12, "echo $x; // 3:4".into()))
    );
    assert_eq!(parse_grep_line("no line number here"), None);
    assert!(excluded(
        "/www/bitrix/cache",
        "cache",
        &["bitrix/cache".into()]
    ));
    assert!(!excluded(
        "/www/local/cache",
        "cache",
        &["bitrix/cache".into()]
    ));
    assert!(excluded("/www/x/.git", ".git", &[".git".into()]));
}

fn collect(job: SearchJob) -> (Vec<(String, Option<usize>, String)>, String) {
    let mut hits = Vec::new();
    loop {
        match job.rx.recv_timeout(Duration::from_secs(30)).expect("поиск") {
            SearchEvent::Hit { path, line, text } => hits.push((path, line, text)),
            SearchEvent::Status(_) => {}
            SearchEvent::Done(note) => return (hits, note),
            SearchEvent::Failed(e) => panic!("{e}"),
        }
    }
}

fn live_search(protocol: Protocol, port: u16) -> String {
    let mut profile = Profile::new("s".into());
    profile.protocol = protocol;
    profile.host = "127.0.0.1".into();
    profile.port = port;
    profile.user = "jozef".into();
    profile.password = "secret".into();
    let known = if protocol == Protocol::Sftp {
        let conn = connect(&profile, None, || {});
        loop {
            match conn.rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                Event::HostKey { .. } => conn.tx.send(Cmd::TrustHost(true)).unwrap(),
                Event::Connected { fingerprint, .. } => break fingerprint,
                _ => {}
            }
        }
    } else {
        None
    };
    let root = "/search".to_owned();
    let text = |excludes: Vec<String>| SearchParams {
        root: root.clone(),
        query: "needle_42".into(),
        content: true,
        excludes,
        case: false,
        word: false,
        regex: false,
        files_only: false,
        mask: String::new(),
    };
    let (hits, note) = collect(search(&profile, known.clone(), text(Vec::new()), || {}));
    let mut found: Vec<_> = hits.iter().map(|h| (h.0.as_str(), h.1)).collect();
    found.sort();
    assert_eq!(
        found,
        vec![
            ("/search/a.php", Some(2)),
            ("/search/bitrix/cache/c.php", Some(1)),
            ("/search/sub/b.js", Some(1)),
        ],
        "{note}"
    );
    assert!(hits.iter().any(|h| h.2 == "echo 'NEEDLE_42';"));
    let (hits, _) = collect(search(
        &profile,
        known.clone(),
        text(vec!["bitrix/cache".into()]),
        || {},
    ));
    assert_eq!(hits.len(), 2);
    let (hits, _) = collect(search(
        &profile,
        known,
        SearchParams {
            root,
            query: "B.J".into(),
            content: false,
            excludes: Vec::new(),
            case: false,
            word: false,
            regex: false,
            files_only: false,
        mask: String::new(),
        },
        || {},
    ));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, "/search/sub/b.js");
    note
}

#[test]
#[ignore]
fn live_search_sftp_uses_server_commands() {
    assert!(live_search(Protocol::Sftp, 2222).contains("командами сервера"));
}

#[test]
#[ignore]
fn live_search_ftp_walks_directories() {
    assert!(live_search(Protocol::Ftp, 2121).contains("обход каталогов"));
}

#[test]
#[ignore]
fn live_jump_host_reaches_the_target() {
    let Some(data) = std::env::var_os("TROR_JUMP_DATA") else {
        return;
    };
    unsafe { std::env::set_var("XDG_DATA_HOME", data) };
    let store = Store::load(eframe::storage_dir("Tror").map(|dir| dir.join("connections.json")));
    let profile = store.find::<Profile>("zjump").cloned().unwrap();
    assert_eq!(profile.tune.jump, "local");
    let known = store.known_host(&profile.address());
    let (session, _) = ssh::open_session(&profile, known.as_deref(), &|_, _| true).unwrap();
    let mut channel = session.channel_session().unwrap();
    channel.exec("echo via-jump").unwrap();
    let mut out = String::new();
    std::io::Read::read_to_string(&mut channel, &mut out).unwrap();
    assert_eq!(out.trim(), "via-jump");
}

#[test]
fn reconnect_retries_reads_only() {
    let path = "/www/index.php".to_owned();
    assert!(Cmd::Download(path.clone()).retry_after_disconnect());
    assert!(Cmd::Review { path: path.clone(), doc: (1, 3) }.retry_after_disconnect());
    assert!(!Cmd::Upload {
        path: path.clone(), data: vec![1], doc: Some((1, 3)), expect: Some(4),
    }.retry_after_disconnect());
    assert!(!Cmd::Delete { path, dir: false }.retry_after_disconnect());
}

#[test]
fn reconnect_cancels_pending_editor_saves_and_keeps_reads_in_order() {
    let (tx, rx) = std::sync::mpsc::channel();
    let (events, received) = std::sync::mpsc::channel();
    let mut pending = std::collections::VecDeque::from([Cmd::List("/".into())]);
    for i in 1..=2 {
        tx.send(Cmd::Upload {
            path: format!("/{i}"), data: vec![1], doc: Some((i, 3)), expect: Some(4),
        }).unwrap();
        tx.send(Cmd::Download(format!("/{i}"))).unwrap();
    }
    after_reconnect(&mut pending, &rx, &|event| events.send(event).unwrap());
    assert!(matches!(pending.pop_front(), Some(Cmd::List(_))));
    for i in 1..=2 {
        assert!(matches!(received.try_recv(), Ok(Event::Failed { path, .. }) if path == format!("/{i}")));
        assert!(matches!(pending.pop_front(), Some(Cmd::Download(path)) if path == format!("/{i}")));
    }
    assert!(pending.is_empty());
}

#[test]
fn symbol_click_resolves_unicode_and_relative_links(){
    let path="/srv/shop/views/card.php";
    assert_eq!(symbol_at(path,"цена = formatPrice(1)",9).as_deref(),Some("formatPrice"));
    assert_eq!(symbol_at(path,"require_once __DIR__ . '/../src/Price.php';",30).as_deref(),Some("/srv/shop/src/Price.php"));
    assert_eq!(symbol_at(path,"import {foo} from './foo'",22).as_deref(),Some("/srv/shop/views/foo"));
    assert!(symbol_at(path,"include '../../../../secret.php';",25).is_none());
    assert!(symbol_at(path,"   ",0).is_none());
}
#[test]
#[ignore]
fn live_code_index(){
    for (protocol,port) in [(Protocol::Ftp,2121),(Protocol::Ftps,2122),(Protocol::Sftp,2222)]{
        let profile=Profile{name:"test".into(),host:"127.0.0.1".into(),port,user:"jozef".into(),password:"secret".into(),protocol,insecure_tls:protocol==Protocol::Ftps,..Default::default()};
        let known=if protocol==Protocol::Sftp{open_session(&profile,None,&|_,_|true).unwrap().1}else{None};
        let refresh=|index:&SourceIndex|{
            let job=index_sources(&profile,known.clone(),"/srv/shop".into(),index,||{});
            job.rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap()
        };
        let mut idx=refresh(&SourceIndex::default());
        assert_eq!(idx.count(),2,"{protocol:?}");
        assert!(!idx.partial);
        let src="/srv/shop/views/card.php";
        let def="/srv/shop/src/Price.php";
        let hits=idx.lookup("formatPrice",src,0);
        assert_eq!(hits.len(),2);
        assert_eq!((hits[0].path.as_str(),hits[0].line),(def,3));
        assert_eq!(idx.lookup("formatPrice",src,2)[0].path,src);
        assert_eq!(idx.lookup("",src,3)[0].path,def);
        assert_eq!(idx.lookup("",def,3)[0].path,src);
        assert!(idx.lookup("Price",src,1).is_empty());
        assert_eq!(idx.suggestions("price",1)[0].line,3);
        assert_eq!(idx.suggestions("card.php",0)[0].path,src);
        assert!(idx.lookup("/etc/passwd",src,0).is_empty());
        idx.invalidate(def);
        assert_eq!(idx.count(),1);
        let idx=refresh(&idx);
        assert_eq!(idx.count(),2);
    }
}
#[test]
#[ignore]
fn live_reopen_tunnel(){
    let profile=Profile{name:"shop".into(),host:"127.0.0.1".into(),port:2222,user:"jozef".into(),password:"secret".into(),..Default::default()};
    let (_,known)=open_session(&profile,None,&|_,_|true).unwrap();
    let first=tunnel(&profile,known.as_deref(),"127.0.0.1",2234).unwrap();
    let other=tunnel(&profile,known.as_deref(),"127.0.0.1",2234).unwrap();
    assert_ne!(first.port,other.port);
    for port in [first.port,other.port,first.port]{
        let mut stream=TcpStream::connect(("127.0.0.1",port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
        stream.write_all(b"hello").unwrap();
        let mut reply=[0;5];
        stream.read_exact(&mut reply).unwrap();
        assert_eq!(&reply,b"hello");
        std::thread::sleep(Duration::from_millis(220));
    }
}
