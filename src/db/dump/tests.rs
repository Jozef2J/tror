use super::*;
use std::io::Write;

fn split(kind: DbKind, text: &str) -> Vec<String> {
    let mut reader = Statements::new(BufReader::with_capacity(1, text.as_bytes()), kind, false);
    let mut sql = Vec::new();
    while let Some(s) = reader.next_sql().unwrap() {
        sql.push(s)
    }
    sql
}

#[test]
fn custom_delimiter_quotes_and_comments() {
    let input = "-- comment; here\nCREATE TABLE t (a TEXT); /* x; */\nINSERT INTO t VALUES ('a;b', \"c\\\";d\");\n/*!40101 SET NAMES utf8 */;\nDELIMITER //\nCREATE TRIGGER x BEGIN SELECT 1; END//\nDELIMITER ;\nSELECT 2;";
    assert_eq!(
        split(DbKind::MySql, input),
        [
            "CREATE TABLE t (a TEXT)",
            "INSERT INTO t VALUES ('a;b', \"c\\\";d\")",
            "/*!40101 SET NAMES utf8 */",
            "CREATE TRIGGER x BEGIN SELECT 1; END",
            "SELECT 2"
        ]
    );
    assert_eq!(
        split(
            DbKind::Postgres,
            "SELECT $abc$тест;--;$abc$;/* a /* b */ c */ SELECT E'it\\'s';"
        ),
        ["SELECT $abc$тест;--;$abc$", "SELECT E'it\\'s'"]
    );
    assert_eq!(
        split(DbKind::Sqlite, "SELECT [a;b], 'c'';d', 'x\\';SELECT 3"),
        ["SELECT [a;b], 'c'';d', 'x\\'", "SELECT 3"]
    );
}

fn sqlite() -> Engine {
    Engine::Lite(Box::new(rusqlite::Connection::open_in_memory().unwrap()))
}
fn src(schema: &str) -> Source {
    Source {
        schema: schema.into(),
        table: "dump_test".into(),
    }
}

#[test]
fn rollback_on_late_parse_error_and_reject_modified_file() {
    let mut db = sqlite();
    db.query("CREATE TABLE t (name TEXT)").unwrap();
    let mut f = tempfile::NamedTempFile::new().unwrap();
    writeln!(
        f,
        "{}INSERT INTO t VALUES('oops",
        "INSERT INTO t VALUES('ok');".repeat(50)
    )
    .unwrap();
    let plan = Script::open(f.path(), DbKind::Sqlite).unwrap();
    assert_eq!(plan.preview.len(), 20);
    assert!(execute(plan, &mut db, &mut |_, _| {}).is_err());
    assert!(db.query("SELECT * FROM t").unwrap().rows.is_empty());
    let plan = Script::open(f.path(), DbKind::Sqlite).unwrap();
    writeln!(f, "');").unwrap();
    assert!(execute(plan, &mut db, &mut |_, _| {}).is_err());
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(
        &encoding_rs::WINDOWS_1251
            .encode("INSERT INTO t VALUES('Привет');")
            .0,
    )
    .unwrap();
    let plan = Script::open(f.path(), DbKind::Sqlite).unwrap();
    assert!(plan.legacy);
    execute(plan, &mut db, &mut |_, _| {}).unwrap();
    assert_eq!(
        db.query("SELECT * FROM t").unwrap().rows[0][0].as_deref(),
        Some("Привет")
    );
}

#[test]
fn sqlite_dump_round_trip_over_row_and_cell_limits() {
    let mut db = sqlite();
    db.query("CREATE TABLE dump_test(id INT, note TEXT, data BLOB, n REAL, derived INT GENERATED ALWAYS AS(id+1)); WITH RECURSIVE t(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM t WHERE n<5010) INSERT INTO dump_test(id,note,data,n) SELECT n,CASE n WHEN 2 THEN NULL WHEN 1 THEN printf('%05000d',n) ELSE 'а'';б\\' END,X'00ff',1.25 FROM t").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dump.sql");
    assert_eq!(
        save(&mut db, &src("main"), &path, &mut |_| {}).unwrap(),
        5010
    );
    db.query("DELETE FROM dump_test").unwrap();
    assert!(save(&mut db, &src("main"), &path, &mut |_| {}).is_err());
    let plan = Script::open(&path, DbKind::Sqlite).unwrap();
    assert_eq!(plan.preview.len(), 20);
    let mut last = 0;
    execute(plan, &mut db, &mut |n, _| {
        assert!(n > last);
        last = n
    })
    .unwrap();
    let sql = "SELECT count(*),max(length(note)),sum(note IS NULL),hex(min(data)),max(derived),min(n) FROM dump_test";
    assert_eq!(
        db.query(sql).unwrap().rows[0],
        ["5010", "5000", "1", "00FF", "5011", "1.25"].map(|s| Some(s.into()))
    );
}

#[test]
#[ignore]
fn live_sql_dump() {
    for (kind, port, schema, binary) in [
        (DbKind::MySql, 3307, "shop", "BLOB"),
        (DbKind::Postgres, 5432, "public", "BYTEA"),
    ] {
        let profile = DbProfile {
            kind,
            user: std::env::var("TROR_TEST_DB_USER").unwrap(),
            password: std::env::var("TROR_TEST_DB_PASSWORD").unwrap(),
            database: "shop".into(),
            ..Default::default()
        };
        let (mut db, _) = open_engine(&profile, "127.0.0.1".into(), port).unwrap();
        db.query(&format!(
            "CREATE TABLE dump_test(id INT PRIMARY KEY,note TEXT, data {binary},v TEXT)"
        ))
        .unwrap();
        let (bytes, check) = if kind == DbKind::MySql {
            ("X'00ff'", "HEX(data)")
        } else {
            ("decode('00ff','hex')", "upper(encode(data,'hex'))")
        };
        let text = "Привет;'\\\n".repeat(800);
        db.query(&format!(
            "INSERT INTO dump_test VALUES(1,{},{bytes},NULL)",
            kind.data(Some(&text))
        ))
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dump.sql");
        let result = (|| -> Result<(), String> {
            save(&mut db, &src(schema), &path, &mut |_| {})?;
            db.query("DELETE FROM dump_test")?;
            execute(Script::open(&path, kind)?, &mut db, &mut |_, _| {})?;
            let rows = db
                .read_sql(&format!("SELECT note,{check},v FROM dump_test"), true)?
                .rows;
            assert_eq!(rows[0], [Some(text), Some("00FF".into()), None]);
            Ok(())
        })();
        db.query("DROP TABLE dump_test").unwrap();
        result.unwrap();
    }
}

#[test]
fn utf8_crosses_buffer_and_export_errors_are_atomic() {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write!(file, "-- {}🚀\nSELECT 'пример';", "x".repeat(65532)).unwrap();
    let script = Script::open(file.path(), DbKind::Sqlite).unwrap();
    assert!(!script.legacy);
    assert_eq!(script.preview, ["SELECT 'пример'"]);
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("missing.sql");
    assert!(save(&mut sqlite(), &src("main"), &target, &mut |_| {}).is_err());
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
#[ignore]
fn large_script_uses_a_bounded_preview() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.sql");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    let value = "x".repeat(4096);
    for _ in 0..16384 {
        writeln!(out, "INSERT INTO sample VALUES('{}');", value).unwrap();
    }
    out.flush().unwrap();
    drop(out);
    let mut db = Engine::Lite(Box::new(
        rusqlite::Connection::open(dir.path().join("data.db")).unwrap(),
    ));
    db.query("CREATE TABLE sample (v TEXT)").unwrap();
    let plan = Script::open(&path, DbKind::Sqlite).unwrap();
    assert!(plan.size > 64 * 1024 * 1024);
    assert_eq!(plan.preview.len(), 20);
    assert!(plan.preview.iter().all(|s| s.chars().count() <= 301));
    let event = execute(plan, &mut db, &mut |_, _| {}).unwrap();
    assert_eq!(event, (16384, 16384));
    assert_eq!(
        db.query("SELECT sum(length(v)) FROM sample").unwrap().rows[0][0].as_deref(),
        Some("67108864")
    );
}

#[test]
fn outer_transaction_is_applied_once_and_incomplete_dump_is_rolled_back() {
    let mut db = sqlite();
    db.query("CREATE TABLE t(id INT)").unwrap();
    for (end, ok) in [
        ("COMMIT;", true),
        ("", false),
        ("COMMIT; INSERT INTO t VALUES(2);", false),
    ] {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        writeln!(
            f,
            "\u{feff}BEGIN TRANSACTION; INSERT INTO t VALUES(1);{end}"
        )
        .unwrap();
        let plan = Script::open(f.path(), DbKind::Sqlite).unwrap();
        assert_eq!(execute(plan, &mut db, &mut |_, _| {}).is_ok(), ok);
        assert_eq!(db.query("SELECT * FROM t").unwrap().rows.len(), 1);
    }
}

fn plan(kind: DbKind, sql: &str) -> Result<Script, String> {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(sql.as_bytes()).unwrap();
    Script::open(file.path(), kind)
}

#[test]
fn statement_locations_skip_comments_and_count_quoted_newlines() {
    let sql = "# x\r\nDELIMITER //\r\nSELECT 'one\r\ntwo'//\rDELIMITER ;\r/* three\nlines */\n-- x\nSELECT 'oops";
    let error = plan(DbKind::MySql, sql).err().unwrap();
    assert!(error.contains('2') && error.contains('9'), "{error}");
    let mut db = sqlite();
    db.query("CREATE TABLE t (v TEXT)").unwrap();
    let script = plan(DbKind::Sqlite, "\u{feff}BEGIN;\nINSERT INTO t VALUES('a\nb');\r\n-- x\r\n/*x*/\rINSERT INTO missing VALUES (1);\nCOMMIT;").unwrap();
    let error = execute(script, &mut db, &mut |_, _| {}).unwrap_err();
    assert!(error.contains('3') && error.contains('6'), "{error}");
    assert!(error.contains(tr!("Транзакция отменена.")), "{error}");
    assert!(db.query("SELECT * FROM t").unwrap().rows.is_empty());
}

#[test]
fn stop_between_statements_or_just_before_commit_rolls_back() {
    let mut db = sqlite();
    db.query("CREATE TABLE t (v TEXT)").unwrap();
    for limit in [0, 1, 2] {
        let script = plan(
            DbKind::Sqlite,
            "INSERT INTO t VALUES('one');\nINSERT INTO t VALUES('two');",
        )
        .unwrap();
        let stop = script.handle();
        if limit == 0 {
            stop.request();
        }
        let mut calls = 0;
        let error = execute(script, &mut db, &mut |_, _| {
            calls += 1;
            if calls == limit {
                stop.request();
            }
        })
        .unwrap_err();
        assert_eq!(calls, limit);
        assert!(error.contains(tr!("Импорт остановлен.")));
        assert!(db.query("SELECT * FROM t").unwrap().rows.is_empty());
    }
}

#[test]
fn failed_rollback_or_commit_does_not_claim_success() {
    let mut db = sqlite();
    db.query("PRAGMA foreign_keys=ON;CREATE TABLE t(id INTEGER PRIMARY KEY);CREATE TABLE child(parent INTEGER REFERENCES t DEFERRABLE INITIALLY DEFERRED)").unwrap();
    for sql in [
        "INSERT INTO t VALUES(1); INSERT OR ROLLBACK INTO t VALUES(1);",
        "INSERT INTO child VALUES(99);",
    ] {
        let error =
            execute(plan(DbKind::Sqlite, sql).unwrap(), &mut db, &mut |_, _| {}).unwrap_err();
        assert!(
            error.contains(tr!(
                "Часть изменений могла сохраниться. Проверьте таблицу перед повторным импортом."
            )),
            "{error}"
        );
        assert!(!error.contains(tr!("Транзакция отменена.")));
    }
}

#[test]
#[ignore]
fn live_sql_dump_interrupted_after_ddl() {
    for (kind, port) in [(DbKind::MySql, 3307), (DbKind::Postgres, 5432)] {
        let profile = DbProfile {
            kind,
            user: std::env::var("TROR_TEST_DB_USER").unwrap(),
            password: std::env::var("TROR_TEST_DB_PASSWORD").unwrap(),
            database: "shop".into(),
            ..Default::default()
        };
        let (mut db, _) = open_engine(&profile, "127.0.0.1".into(), port).unwrap();
        let script = plan(
            kind,
            "CREATE TABLE dump_stopped(id INT);\nINSERT INTO dump_stopped VALUES(42);",
        )
        .unwrap();
        let stop = script.handle();
        let error = execute(script, &mut db, &mut |_, _| stop.request()).unwrap_err();
        if kind == DbKind::MySql {
            let rows = db.query("SELECT * FROM dump_stopped").unwrap().rows;
            db.query("DROP TABLE dump_stopped").unwrap();
            assert!(rows.is_empty());
            assert!(
                error.contains(tr!(
                    "Часть изменений могла сохраниться. Проверьте таблицу перед повторным импортом."
                )),
                "{error}"
            );
        } else {
            assert!(db.query("SELECT * FROM dump_stopped").is_err());
            assert!(error.contains(tr!("Транзакция отменена.")), "{error}");
        }
    }
}
