use super::*;

impl Cmd {
    pub(super) fn allowed_in_view(&self) -> bool {
        matches!(
            self,
            Self::Browse(..) | Self::Page(..) | Self::Field(..)
                | Self::Databases
                | Self::Tables(_)
                | Self::Search(_)
                | Self::Site(..)
                | Self::Snapshot(..)
                | Self::Export(..)
                | Self::Structure(_)
        )
    }
}

pub(super) fn scope(profile: &DbProfile) -> String {
    use sha2::{Digest, Sha256};
    let endpoint = match profile.kind {
        DbKind::Sqlite => profile.file.clone(),
        _ => format!(
            "{:?}",
            (
                &profile.host,
                profile.port,
                &profile.user,
                &profile.database,
                &profile.tunnel
            )
        ),
    };
    let key = format!("{:?}", (&profile.name, profile.kind, endpoint));
    let hash: String = Sha256::digest(key)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("db:{hash}")
}

impl DbPanel {
    pub(super) fn production_label(&self) -> Option<String> {
        if !self.production {
            return None;
        }
        let target = if self.kind == DbKind::Postgres && !self.database.is_empty() {
            format!("{} / {}", self.database, self.current)
        } else {
            self.current.clone()
        };
        Some(format!("PROD  ·  {}    {target}", self.profile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> (DbPanel, Receiver<Cmd>, Sender<Event>) {
        let (tx, cmds) = channel();
        let (events, rx) = channel();
        let mut panel = DbPanel {
            conn: Some(Conn { tx, rx }),
            history: Some(History::default()),
            ..Default::default()
        };
        panel.ensure_tab();
        (panel, cmds, events)
    }

    #[test]
    fn profile_flags_are_independent_and_old_connections_stay_writable() {
        let mut profile: DbProfile = serde_json::from_str(r#"{"name":"old"}"#).unwrap();
        assert!(!profile.production && !profile.read_only);
        for (production, read_only) in [(true, false), (false, true), (true, true)] {
            profile.production = production;
            profile.read_only = read_only;
            let json = serde_json::to_string(&profile).unwrap();
            assert_eq!(serde_json::from_str::<DbProfile>(&json).unwrap(), profile);
        }
    }

    #[test]
    fn production_confirms_manual_sql_but_browsing_stays_available() {
        let (mut panel, cmds, _) = panel();
        panel.production = true;
        panel.run("SELECT 1;".into());
        assert!(cmds.try_recv().is_err());
        assert_eq!(panel.risky.as_deref(), Some("SELECT 1"));
        let sql = panel.risky.take().unwrap();
        panel.run_now(sql);
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Query(sql, _, _)) if sql == "SELECT 1"));
        panel.read_only = true;
        panel.run("SELECT 2".into());
        panel.run_now("UPDATE goods SET price=12".into());
        panel.send(Cmd::Import(Job::Csv { table: String::new(), header: vec![], rows: vec![] }));
        assert!(cmds.try_recv().is_err() && panel.risky.is_none());
        panel.open_table_tab(Source::default(), "SELECT * FROM goods".into());
        assert!(matches!(cmds.try_recv(), Ok(Cmd::Page(_, _))));
    }

    #[test]
    fn drafts_and_history_follow_endpoint_and_never_restore_results_or_prompts() {
        let (mut panel, _cmds, _) = panel();
        let mut profile = DbProfile {
            name: "shop".into(),
            ..Default::default()
        };
        panel.enter_profile(&profile);
        panel.sql = "SELECT 1".into();
        panel.run(panel.sql.clone());
        panel.new_query_tab();
        panel.sql = "SELECT 2".into();
        panel.result = Some(Table::empty());
        panel.risky = Some("DELETE FROM demo".into());
        panel.found = Some((String::new(), vec![]));
        panel.search_open = true;
        panel.disconnect();
        assert!(panel.risky.is_none() && !panel.search_open && panel.found.is_none());
        assert!(panel.source.is_none() && panel.sql.is_empty() && panel.tabs.is_empty());
        profile.host = "another".into();
        panel.enter_profile(&profile);
        assert!(panel.sql.is_empty());
        assert!(
            panel
                .history
                .as_ref()
                .unwrap()
                .recent(&panel.session_key)
                .next()
                .is_none()
        );
        panel.disconnect();
        profile.host = "127.0.0.1".into();
        panel.enter_profile(&profile);
        assert_eq!(panel.sql, "SELECT 2");
        assert!(panel.result.is_none() && panel.pending.is_empty());
        panel.switch_tab(0);
        assert_eq!(panel.sql, "SELECT 1");
        assert_eq!(
            panel
                .history
                .as_ref()
                .unwrap()
                .recent(&panel.session_key)
                .next(),
            Some("SELECT 1")
        );
    }

    #[test]
    fn incomplete_primary_key_never_makes_grid_editable() {
        let mut panel = DbPanel::default();
        let mut table = Table::empty();
        table.columns = vec!["id".into(), "name".into()];
        panel.show_result(
            table,
            Some(Source::default()),
            vec!["site".into(), "id".into()],
            0.0,
        );
        assert!(!panel.editable());
        assert!(source_of("SELECT * FROM t WHERE id=2; DELETE FROM t", "main").is_none());
    }

    #[test]
    fn pending_responses_follow_tabs_across_closes_and_progress() {
        let (mut panel, _cmds, events) = panel();
        panel.run("SELECT 1".into());
        panel.send(Cmd::Databases);
        panel.new_query_tab();
        panel.run("SELECT 2".into());
        panel.close_tab(0);
        events
            .send(Event::Result(Table::empty(), None, vec![]))
            .unwrap();
        events.send(Event::Progress(1, 3)).unwrap();
        events.send(Event::Databases(vec![])).unwrap();
        panel.poll();
        assert!(panel.busy && panel.result.is_none());
        panel.run("SELECT 3".into());
        events
            .send(Event::Result(Table::empty(), None, vec![]))
            .unwrap();
        panel.poll();
        assert!(panel.busy && panel.result.is_none());
        events
            .send(Event::Result(Table::empty(), None, vec![]))
            .unwrap();
        panel.poll();
        assert!(!panel.busy && panel.result.is_some());
    }

    #[test]
    fn missing_tunnel_never_falls_back_to_direct_connection() {
        let profile = DbProfile {
            tunnel: "missing".into(),
            ..Default::default()
        };
        assert!(test_profile(profile, None).unwrap_err().contains("missing"));
    }

    #[test]
    fn sqlite_view_is_enforced_by_driver_worker_and_one_shot() {
        let path = std::env::temp_dir().join(format!("tror-view-{}.db", std::process::id()));
        let profile = DbProfile {
            name: "view".into(),
            kind: DbKind::Sqlite,
            file: path.to_string_lossy().into_owned(),
            read_only: true,
            ..Default::default()
        };
        assert!(test_profile(profile.clone(), None).is_err() && !path.exists());
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE goods(id INTEGER PRIMARY KEY); INSERT INTO goods VALUES (1);",
            )
            .unwrap();
        let mut store = Store::default();
        store.databases.push(profile.clone());
        assert!(one_shot(&store, "view", "SELECT 1").is_err());
        let (mut engine, _) = open_engine(&profile, String::new(), 0).unwrap();
        assert!(engine.query("DELETE FROM goods").is_err());
        drop(engine);
        let (tx, cmds) = channel();
        let (events, rx) = channel();
        let worker = std::thread::spawn(move || serve(profile, None, cmds, events, &|| {}));
        let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(next(), Event::Connected(_)));
        for sql in [
            "SELECT 1",
            "SELECT 1; DELETE FROM goods",
            "WITH x AS (SELECT 1) DELETE FROM goods",
            "CALL change_price()",
        ] {
            tx.send(Cmd::Query(sql.into(), None, Default::default())).unwrap();
            assert!(matches!(next(), Event::Error(e) if e == tr!("Только просмотр")));
        }
        for cmd in [
            Cmd::Batch(vec![], String::new(), Source::default(), None, vec![]),
            Cmd::Alter(vec![], Source::default()),
            Cmd::PreviewSql("test.sql".into()),
            Cmd::Import(Job::Csv { table: String::new(), header: vec![], rows: vec![] }),
        ] {
            tx.send(cmd).unwrap();
            assert!(matches!(next(), Event::Error(e) if e == tr!("Только просмотр")));
        }
        let source = Source { schema: "main".into(), table: "goods".into() };
        tx.send(Cmd::Snapshot(source.clone(), false)).unwrap();
        assert!(matches!(next(), Event::Snapshot(_, false)));
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("goods.sql");
        tx.send(Cmd::Export(source, output.clone())).unwrap();
        assert!(matches!(next(), Event::Exported(1)));
        assert!(std::fs::read_to_string(&output).unwrap().contains("VALUES (1)"));
        tx.send(Cmd::Import(Job::Sql(Box::new(dump::Script::open(&output, DbKind::Sqlite).unwrap())))).unwrap();
        assert!(matches!(next(), Event::Error(e) if e == tr!("Только просмотр")));
        tx.send(Cmd::Search(Find {
            schema: "main".into(),
            needle: "1".into(),
            ..Default::default()
        }))
        .unwrap();
        assert!(matches!(next(), Event::Found(_, hits, 1) if hits.len() == 1));
        tx.send(Cmd::Browse("SELECT * FROM goods".into(), None))
            .unwrap();
        assert!(matches!(next(), Event::Result(t, _, _) if t.rows.len() == 1));
        drop(tx);
        worker.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore]
    fn live_profile_view() {
        for (kind, port, schema) in [
            (DbKind::MySql, 3307, "shop"),
            (DbKind::Postgres, 5432, "public"),
        ] {
            let profile = DbProfile {
                kind,
                port,
                user: std::env::var("TROR_TEST_DB_USER").unwrap(),
                password: std::env::var("TROR_TEST_DB_PASSWORD").unwrap(),
                database: "shop".into(),
                read_only: true,
                ..Default::default()
            };
            let (mut engine, _) = open_engine(&profile, profile.host.clone(), port).unwrap();
            assert!(engine.tables(schema).unwrap().iter().any(|t| t == "goods"));
            let source = Source {
                schema: schema.into(),
                table: "goods".into(),
            };
            engine.structure(&source).unwrap();
            assert!(!engine.query("SELECT * FROM goods").unwrap().rows.is_empty());
            assert!(engine.query("UPDATE goods SET id=id WHERE id=2").is_err());
        }
    }
}
