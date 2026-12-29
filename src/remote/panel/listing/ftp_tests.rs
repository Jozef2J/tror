use super::*;

#[test]
fn denied_ftp_directory_links_open_the_reported_sibling() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    fn listed(panel: &mut RemotePanel, expected: &str) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            for event in panel.poll() {
                match event {
                    PanelEvent::Listed { dir, .. } => {
                        assert_eq!(dir, expected);
                        return;
                    }
                    PanelEvent::Toast(text) => panic!("{text}"),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no listing for {expected}");
    }

    for (tree, hidden, direct) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (false, true, true),
    ] {
        let folder = if hidden {
            "/сайт.рф/bitrix"
        } else {
            "/общий сайт/bitrix"
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut control, _) = listener.accept().unwrap();
            control
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let reader = BufReader::new(control.try_clone().unwrap());
            let data = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = data.local_addr().unwrap().port();
            let passive = format!("227 Passive (127,0,0,1,{},{})", port / 256, port % 256);
            control.write_all(b"220 Ready\r\n").unwrap();
            for line in reader.lines() {
                let line = line.unwrap();
                let (cmd, path) = line.split_once(' ').unwrap_or((&line, ""));
                let reply = match cmd {
                    "USER" => "230 Ready",
                    "PWD" => "257 \"/shop.рф\"",
                    "PASV" => &passive,
                    "CWD" | "SIZE" => "550 No such file or directory",
                    "MLST" => {
                        "250-Listing\r\n type=OS.unix=slink:../общий сайт/bitrix; bitrix\r\n250 End"
                    }
                    "RETR" => {
                        assert_eq!(path, format!("{folder}/index.php"));
                        control.write_all(b"150 Opening\r\n").unwrap();
                        data.accept().unwrap().0.write_all(b"ok").unwrap();
                        "226 OK"
                    }
                    "MLSD" | "LIST" => {
                        let (mut socket, _) = data.accept().unwrap();
                        assert!(!direct || path != "/shop.рф/bitrix");
                        if path == "/var/www/account/data/www/xn--80aswg.xn--p1ai/bitrix"
                            || path == "/xn--80aswg.xn--p1ai/bitrix"
                            || (path == "/shop.рф/bitrix" && cmd == "MLSD")
                        {
                            "550 No such file or directory"
                        } else {
                            control.write_all(b"150 Opening\r\n").unwrap();
                            let line = match (cmd, path) {
                                ("MLSD", "/shop.рф") => "type=OS.unix=slink;size=1; bitrix",
                                ("LIST", "/shop.рф") if hidden => {
                                    "lrwxrwxrwx 1 root root 8 Dec 01 12:00 bitrix -> /var/www/account/data/www/xn--80aswg.xn--p1ai/bitrix"
                                }
                                ("LIST", "/shop.рф") if tree => "",
                                ("LIST", "/shop.рф") => {
                                    "lrwxrwxrwx 1 root root 8 Dec 01 12:00 bitrix -> ../общий сайт/bitrix"
                                }
                                ("LIST", "/shop.рф/bitrix") => "",
                                ("MLSD", dir) if dir == folder => "type=file;size=1; index.php",
                                ("LIST", dir) if dir == folder => {
                                    "-rw-r--r-- 1 root root 1 Dec 01 12:00 index.php"
                                }
                                _ => panic!("{cmd} {path}"),
                            };
                            if !line.is_empty() {
                                writeln!(socket, "{line}\r").unwrap();
                            }
                            if path == "/shop.рф/bitrix" {
                                "450 No such file or directory"
                            } else {
                                "226 OK"
                            }
                        }
                    }
                    "QUIT" => break,
                    _ => "200 OK",
                };
                writeln!(control, "{reply}\r").unwrap();
            }
        });
        let mut profile = Profile {
            protocol: Protocol::Ftp,
            host: "127.0.0.1".into(),
            port,
            ..Default::default()
        };
        profile.tune.no_mlsd = !tree;
        let mut panel = RemotePanel::new(9);
        panel.tree = tree;
        panel.conn = Some(remote::connect(&profile, None, || {}));
        listed(&mut panel, "/shop.рф");
        let path = "/shop.рф/bitrix";
        assert!(panel.entry(path).unwrap().unresolved);
        panel.open_directory(path.into(), tree, direct);
        listed(&mut panel, folder);
        assert!(panel.loading.is_empty() && panel.expanded.is_empty());
        let file = format!("{folder}/index.php");
        assert!(panel.rows().iter().any(|row| row.path == file));
        panel.open_remote(file.clone());
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < Duration::from_secs(8));
            if panel.poll().iter().any(|event| matches!(event, PanelEvent::Open { path, data, .. } if path == &file && data == b"ok")) {
                    break;
                }
            std::thread::sleep(Duration::from_millis(10));
        }
        panel.disconnect();
        server.join().unwrap();
    }
}
