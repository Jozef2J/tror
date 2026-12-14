use super::*;
use DbKind::*;

#[test]
fn statement_selection_keeps_dialect_literals_and_comments() {
    for (kind, first) in [
        (
            Postgres,
            "SELECT $outer$x;y$outer$, 'a'';b' /* /* y */ ; */",
        ),
        (Postgres, r"SELECT E'a\';b'"),
        (MySql, "SELECT `a;b` # test;\n FROM t"),
        (Sqlite, "SELECT [a;b], 'путь\\'"),
    ] {
        let sql = format!("{first};\nSELECT 'Я'; -- end;");
        assert_eq!(current(kind, &sql, 3), Some(first));
        assert_eq!(current(kind, &sql, first.len()), Some(first));
        assert_eq!(current(kind, &sql, first.len() + 5), Some("SELECT 'Я'"));
        assert_eq!(current(kind, &sql, sql.len()), None);
    }
    assert_eq!(current(Sqlite, "-- empty;\n", 0), None);
}

#[test]
fn current_avoids_partial_triggers_and_adjacent_statements() {
    let trigger = "CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; DELETE FROM b; END;";
    assert_eq!(
        current(Sqlite, trigger, trigger.find("DELETE").unwrap()),
        None
    );
    assert_eq!(
        current(
            MySql,
            "DELIMITER //\nCREATE PROCEDURE p() BEGIN SELECT 1; END//",
            42
        ),
        None
    );
    assert_eq!(
        current(Sqlite, "SELECT 1; DELETE FROM b", 9),
        Some("SELECT 1")
    );
    assert_eq!(current(Sqlite, "SELECT 1; -- comment", 14), None);
}

#[test]
fn formatting_protects_whitespace_in_literals_and_comments() {
    assert_eq!(format_sql(Sqlite, " select a  "), " SELECT a  ");
    let sql = "select 'a  from b', :name from t /* limit   */ where id = 3 order by id";
    let expected = "SELECT 'a  from b', :name\nFROM t /* limit   */\nWHERE id = 3\nORDER BY id";
    assert_eq!(format_sql(Sqlite, sql), expected);
    assert_eq!(format_sql(Sqlite, expected), expected);
    assert_eq!(
        format_sql(Postgres, "select $$where; from$$ --  where\nfrom t"),
        "SELECT $$where; from$$ --  where\nFROM t"
    );
}

#[test]
fn parameter_tokens_skip_casts_comments_and_quotes() {
    let text = "SELECT :item::int, ':val', $$:test$$, :item, :other /* :skip */";
    assert_eq!(names(Postgres, text), ["item", "other"]);
    assert_eq!(
        names(Sqlite, "SELECT ':value', :name, :name -- :comment"),
        ["name"]
    );
    assert_eq!(
        names(MySql, "SELECT @v := :test, `:name`, :id"),
        ["test", "id"]
    );
}

#[test]
fn guard_checks_every_statement_and_ignores_non_code() {
    assert!(risky(Postgres, "SELECT 1; /* where */ DELETE FROM items"));
    assert!(risky(MySql, "UPDATE goods SET title='where'"));
    assert!(risky(
        Sqlite,
        "WITH x AS (SELECT id FROM t WHERE id=1) DELETE FROM goods"
    ));
    assert!(!risky(
        Postgres,
        "SELECT 'delete'; UPDATE t SET name=:name WHERE id=:id"
    ));
}

fn bindings(engine: &mut crate::db::Engine, text: &str) {
    let attack = "Тест ' ; -- :name";
    let values = vec![
        ("word".into(), Some(attack.to_owned())),
        ("empty".into(), None),
        ("n".into(), Some("42".into())),
    ];
    let table = engine.bound(text, &values).unwrap();
    assert_eq!(
        table.rows[0],
        [
            Some(attack.to_owned()),
            None,
            Some(attack.to_owned()),
            Some("42".to_owned())
        ]
    );
    assert!(engine.bound("SELECT :word; SELECT 2", &values).is_err());
    assert!(engine.bound("SELECT :missing", &values).is_err());
}

#[test]
fn sqlite_bindings_use_the_driver() {
    let mut engine =
        crate::db::Engine::Lite(Box::new(rusqlite::Connection::open_in_memory().unwrap()));
    bindings(
        &mut engine,
        "SELECT :word, :empty, :word, CAST(:n AS integer)",
    );
    engine
        .query("CREATE TABLE docs (name TEXT UNIQUE)")
        .unwrap();
    let values = [("name".into(), Some("value-to-mask".to_owned()))];
    let sql = "INSERT INTO docs (name) VALUES (:name)";
    assert_eq!(engine.bound(sql, &values).unwrap().affected, 1);
    assert!(
        !engine
            .bound(sql, &values)
            .err()
            .unwrap()
            .contains("value-to-mask")
    );
}

#[test]
#[ignore]
fn live_sql_editor_bindings() {
    for (kind, port) in [(MySql, 3307), (Postgres, 5432)] {
        let profile = crate::db::DbProfile {
            kind,
            port,
            user: std::env::var("TROR_TEST_DB_USER").unwrap(),
            password: std::env::var("TROR_TEST_DB_PASSWORD").unwrap(),
            database: "shop".into(),
            ..Default::default()
        };
        let (mut engine, _) = crate::db::open_engine(&profile, profile.host.clone(), port).unwrap();
        if kind == Postgres {
            bindings(
                &mut engine,
                "SELECT :word::text, :empty::text, :word::text, :n::int",
            );
            let t = engine
                .bound(
                    "SELECT price FROM goods WHERE id=:id",
                    &[("id".into(), Some("1".to_owned()))],
                )
                .unwrap();
            assert_eq!(t.rows[0][0].as_deref(), Some("990.5"));
        } else {
            bindings(
                &mut engine,
                "SELECT :word, :empty, :word, CAST(:n AS SIGNED)",
            );
        }
    }
}

fn interrupt(profile: crate::db::DbProfile, sql: &str) {
    let (mut engine, _) =
        crate::db::open_engine(&profile, profile.host.clone(), profile.port).unwrap();
    let request = Execution::default();
    let handle = request.handle();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(240));
            handle.request();
        });
        let start = std::time::Instant::now();
        let result = request.execute(&mut engine, &profile, &None, sql);
        assert!(start.elapsed().as_secs() < 5);
        assert!(result.is_err());
    });
    assert_eq!(
        engine.query("SELECT 1").unwrap().rows[0][0].as_deref(),
        Some("1")
    );
}

#[test]
fn sqlite_stop_is_limited_to_one_request() {
    interrupt(
        crate::db::DbProfile {
            kind: Sqlite,
            file: ":memory:".into(),
            ..Default::default()
        },
        "WITH RECURSIVE seq(n) AS (SELECT 0 UNION ALL SELECT n+1 FROM seq WHERE n<100000000) SELECT sum(n) FROM seq",
    );
}

#[test]
#[ignore]
fn live_sql_editor_stop() {
    for (kind, port, sql) in [
        (MySql, 3307, "SELECT SLEEP(10) UNION SELECT 1"),
        (Postgres, 5432, "SELECT pg_sleep(10)"),
    ] {
        interrupt(
            crate::db::DbProfile {
                kind,
                port,
                user: std::env::var("TROR_TEST_DB_USER").unwrap(),
                password: std::env::var("TROR_TEST_DB_PASSWORD").unwrap(),
                database: "shop".into(),
                ..Default::default()
            },
            sql,
        );
    }
}

#[test]
fn hints_ignore_literals_and_complete_only_the_identifier_at_the_caret() {
    let sql = "SELECT 'текст', prx FROM goods WHERE title = 'x'";
    let at = sql.find("prx").unwrap() + 2;
    let tables = vec!["products".to_owned(), "goods".to_owned()];
    let mut hints = Hints::new(Sqlite, sql, at, "main", &tables).unwrap();
    let src = hints.table.clone().unwrap();
    assert_eq!(src.table, "goods");
    hints.columns(
        src,
        vec!["price".into(), "product code".into(), "name".into()],
    );
    assert!(hints.items.iter().any(|v| v == "price"));
    assert!(hints.items.iter().any(|v| v == "products"));
    assert!(!hints.items.iter().any(|v| v == "name"));
    let mut result = sql.to_owned();
    hints.insert(&mut result, "product code", Sqlite);
    assert!(result.contains(", \"product code\" FROM"));
    assert!(Hints::new(Sqlite, sql, sql.find('т').unwrap(), "main", &tables).is_none());
    assert!(Hints::new(Sqlite, "SELECT -- x", 11, "main", &tables).is_none());
}

#[test]
fn production_parameters_need_confirmation_and_do_not_enter_history() {
    use crate::db::*;
    let (tx, cmds) = channel();
    let (_, rx) = channel();
    let mut panel = DbPanel {
        production: true,
        conn: Some(Conn { tx, rx }),
        history: Some(History::default()),
        ..Default::default()
    };
    panel.run("SELECT :name".into());
    assert!(panel.risky.is_none() && panel.modal_open());
    panel.values[0].1 = Some("private-input".into());
    let sql = panel.parameters.take().unwrap();
    panel.confirm_sql(sql);
    assert!(cmds.try_recv().is_err());
    let sql = panel.risky.take().unwrap();
    panel.run_now(sql);
    assert!(panel.values.is_empty());
    assert!(matches!(cmds.try_recv(), Ok(Cmd::Query(_, None, _))));
    assert_eq!(
        panel.history.unwrap().recent("").next(),
        Some("SELECT :name")
    );
}
