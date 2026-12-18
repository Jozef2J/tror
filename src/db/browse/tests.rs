use super::*;

fn sqlite() -> Engine {
    Engine::Lite(Box::new(rusqlite::Connection::open_in_memory().unwrap()))
}

fn browse(db: &mut Engine, source: &Source, spec: Browse) -> DbPanel {
    let Event::Result(table, source, keys) = db.page(source.clone(), spec).unwrap() else {
        panic!()
    };
    let mut panel = DbPanel {
        kind: db.kind(),
        ..Default::default()
    };
    panel.show_result(table, source, keys, 0.);
    panel
}

fn source(schema: &str, table: &str) -> Source {
    Source {
        schema: schema.into(),
        table: table.into(),
    }
}

#[test]
fn pages_break_sort_ties_with_the_whole_key_and_preserve_nulls() {
    let mut db = sqlite();
    db.query("CREATE TABLE t(site INT,id INT,v TEXT, PRIMARY KEY(site,id));
    WITH RECURSIVE seq(n) AS (SELECT 204 UNION ALL SELECT n-1 FROM seq WHERE n>0)
    INSERT INTO t SELECT n/100,n%100,CASE n WHEN 0 THEN NULL WHEN 1 THEN '' WHEN 2 THEN '100%_!' ELSE 'Tea' END FROM seq").unwrap();
    let s = source("main", "t");
    for (offset, first, len, more) in [(0, 0, 100, true), (100, 1, 100, true), (200, 2, 5, false)] {
        let p = browse(
            &mut db,
            &s,
            Browse {
                offset,
                order: Some(("v".into(), false)),
                ..Default::default()
            },
        );
        let t = p.result.unwrap();
        assert_eq!(t.rows.len(), len);
        assert_eq!(t.rows[0][0], Some(first.to_string()));
        assert_eq!(t.rows[0][1].as_deref(), Some("0"));
        assert_eq!(t.page.unwrap().more, more);
    }
    for (op, text, id) in [
        (Match::Null, "", "0"),
        (Match::Empty, "", "1"),
        (Match::Contains, "%_!", "2"),
    ] {
        let p = browse(
            &mut db,
            &s,
            Browse {
                filter: Filter {
                    column: "v".into(),
                    op,
                    text: text.into(),
                },
                ..Default::default()
            },
        );
        let t = p.result.unwrap();
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.rows[0][1].as_deref(), Some(id));
    }
}

#[test]
fn keyless_duplicates_and_nullable_sqlite_keys_are_read_only() {
    let mut db = sqlite();
    for key in ["", "PRIMARY KEY"] {
        db.query(&format!(
            "CREATE TABLE t(k TEXT {key},v TEXT); INSERT INTO t VALUES(NULL,'same'),(NULL,'same')"
        ))
        .unwrap();
        let mut p = browse(&mut db, &source("main", "t"), Browse::default());
        p.set_cell(0, 1, Some("different".into()));
        assert!(p.statements().is_err());
        db.query("DROP TABLE t").unwrap();
    }
}

#[test]
fn ambiguous_updates_and_stale_deletes_roll_back_every_change() {
    let mut db = sqlite();
    db.query("CREATE TABLE t(id INT PRIMARY KEY, v TEXT); INSERT INTO t VALUES(1,'x'),(2,NULL)")
        .unwrap();
    let mut p = browse(&mut db, &source("main", "t"), Browse::default());
    p.set_cell(0, 1, Some("new".into()));
    p.edits.deleted.push(1);
    db.query("UPDATE t SET v='' WHERE id=2").unwrap();
    assert!(db.save_rows(&p.statements().unwrap()).is_err());
    assert!(db.save_rows(&["UPDATE t SET v='all'".into()]).is_err());
    assert_eq!(
        db.first_column("SELECT v FROM t ORDER BY id").unwrap(),
        ["x", ""]
    );
}

fn exercise(db: &mut Engine, schema: &str) {
    let k = db.kind();
    let s = source(schema, &format!("tror_fields_{}", std::process::id()));
    let full = s.qualified(k);
    let (binary, blob, large) = match k {
        DbKind::Sqlite => (
            "BLOB",
            "zeroblob(1000000)",
            "replace(hex(zeroblob(5000)),'0','Я')",
        ),
        DbKind::MySql => ("LONGBLOB", "REPEAT(X'FF',1000000)", "REPEAT('Я',10000)"),
        DbKind::Postgres => (
            "bytea",
            "decode(repeat('ff',1000000),'hex')",
            "repeat('Я',10000)",
        ),
    };
    db.query(&format!(
        "CREATE TABLE {full}(site INT,id INT,v TEXT,opts JSON,pic {binary}, PRIMARY KEY(site,id))"
    ))
    .unwrap();
    db.query(&format!(
        "INSERT INTO {full} VALUES (1,9,{large},'{{}}',{blob}),(2,9,'second',NULL,NULL)"
    ))
    .unwrap();
    let mut p = browse(db, &s, Browse::default());
    let t = p.result.as_ref().unwrap();
    assert_eq!(p.keys, ["site", "id"]);
    assert!(t.rows[0][2].as_ref().unwrap().len() < 600);
    assert!(t.types[3] == FieldType::Json);
    assert_eq!(t.previews[&(0, 4)], Preview::Binary(1000000));
    let (tx, rx) = channel();
    p.conn = Some(Conn {
        tx,
        rx: channel().1,
    });
    for col in [4, 2] {
        p.open_field((0, col), 0);
        let Cmd::Field(req) = rx.recv_timeout(Duration::from_secs(1)).unwrap() else {
            panic!()
        };
        let Event::Field(req, value) = db.field(*req).unwrap() else {
            panic!()
        };
        p.busy = false;
        p.field_loaded(*req, value);
        let field = p.edits.field.take().unwrap();
        if col == 4 {
            assert!(!field.writable);
            assert_eq!(field.text.lines().count(), BLOCK / 8);
        } else {
            assert!(field.writable);
            assert_eq!(field.text, "Я".repeat(10000));
            p.edits.originals.insert((0, col), field.text);
        }
    }
    p.set_cell(0, 3, Some("{".into()));
    assert!(p.statements().is_err());
    p.set_cell(0, 3, Some(r#"{"a":1}"#.into()));
    p.set_cell(0, 2, Some("Tea '100%_!\\'".into()));
    db.save_table(&s, &p.keys, &p.statements().unwrap())
        .unwrap();
    let filtered = browse(
        db,
        &s,
        Browse {
            filter: Filter {
                column: "v".into(),
                op: Match::Contains,
                text: "'100%_!\\'".into(),
            },
            order: Some(("id".into(), true)),
            ..Default::default()
        },
    );
    let t = filtered.result.unwrap();
    assert_eq!(t.rows.len(), 1);
    assert_eq!(t.previews[&(0, 4)], Preview::Binary(1000000));
    assert_eq!(
        db.first_column(&format!("SELECT v FROM {full} WHERE site=2"))
            .unwrap(),
        ["second"]
    );
    assert!(db.save_rows(&p.statements().unwrap()).is_err());
    db.query(&format!("DROP TABLE {full}")).unwrap();
}

#[test]
fn sqlite_lazy_fields_and_json() {
    exercise(&mut sqlite(), "main");
}

#[test]
#[ignore]
fn live_table_fields() {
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
            ..Default::default()
        };
        let (mut db, _) = open_engine(&profile, profile.host.clone(), port).unwrap();
        exercise(&mut db, schema);
    }
}

#[test]
fn dynamic_sqlite_keys_do_not_confuse_integer_and_text() {
    let mut db = sqlite();
    db.query("CREATE TABLE t(k PRIMARY KEY, v TEXT); INSERT INTO t VALUES(1,'tea'),('1','tea')")
        .unwrap();
    let mut p = browse(&mut db, &source("main", "t"), Browse::default());
    p.set_cell(0, 1, Some("coffee".into()));
    db.save_rows(&p.statements().unwrap()).unwrap();
    assert_eq!(
        db.first_column("SELECT v FROM t ORDER BY k").unwrap(),
        ["coffee", "tea"]
    );
}
