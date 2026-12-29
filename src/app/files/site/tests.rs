use super::*;
use crate::app::uitest::{app, sandbox, stored, wait};
use egui_kittest::kittest::Queryable;

#[test]
#[ignore]
fn ui_site_tabs_and_read_only_database_share_query() {
    let dir = sandbox("site_db");
    let file = dir.join("header.twig");
    std::fs::write(&file, "shop\nPhone 42\n").unwrap();
    let path = dir.join("store.sqlite");
    rusqlite::Connection::open(&path).unwrap().execute_batch("CREATE TABLE settings (id INTEGER PRIMARY KEY, title TEXT); INSERT INTO settings VALUES (1, 'phone 42'), (2,'fax');").unwrap();
    let mut h = app();
    let ctx = h.state().ctx.clone();
    {
        let state = h.state_mut();
        state.open_path(&file, 0.0);
        let mut store = remote::Store::load(stored(state));
        store
            .replace(vec![remote::DbProfile {
                name: "shop".into(),
                kind: remote::DbKind::Sqlite,
                file: path.to_string_lossy().into_owned(),
                read_only: true,
                ..Default::default()
            }])
            .unwrap();
        state.db.connect_named(&ctx, "shop");
    }
    wait(&mut h, "site database", |h| {
        h.state().db.site_label().is_some()
    });
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    h.run_steps(3);
    assert_eq!(h.state().find.scope, 0);
    assert!(h.query_by_label("Сайт").is_none());
    h.state_mut().find_files.show(Some("phone".into()));
    h.get_by_label("Открытые вкладки").click();
    h.run_steps(3);
    h.get_by_label("Найти").click();
    h.run_steps(3);
    assert!(h.state().find_files.has_hits());
    h.get_by_label("БД").click();
    h.run_steps(3);
    assert_eq!(h.state().find.scope, DB_SCOPE);
    assert_eq!(h.state().find_files.query(), "phone");
    assert!(h.query_by_label("Заменить все").is_none());
    h.get_by_label("Найти").click();
    wait(&mut h, "database search", |h| {
        h.state().site.rows.as_ref().is_some_and(|r| !r.waiting)
    });
    h.run_steps(3);
    assert_eq!(h.state().site.rows.as_ref().unwrap().hits[0].1, 1);
    h.get_by_label_contains("settings   ·").click();
    h.run_steps(5);
    assert!(dock::has(&h.state().dock, Pane::Db));
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::H);
    h.run_steps(3);
    assert!(h.query_by_label("Проверить замену").is_none());
    assert_eq!(h.state().find.scope, DB_SCOPE);
    h.get_by_label("Документ").click();
    h.run_steps(3);
    assert!(h.state().search.open);
    assert_eq!(h.state().search.query, "phone");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "shop\nPhone 42\n");
}

#[test]
#[ignore]
fn ui_site_related_files_open_only_existing_local_files() {
    let dir = sandbox("site_related");
    let source = dir.join("index.php");
    let included = dir.join("nav.php");
    std::fs::write(
        &source,
        "<?php require __DIR__ . '/nav.php'; include 'absent.php';",
    )
    .unwrap();
    std::fs::write(&included, "links").unwrap();
    let mut h = app();
    let ctx = h.state().ctx.clone();
    let state = h.state_mut();
    state.open_path(&source, 0.0);
    state.run(Action::Related(state.docs[state.active].id), &ctx);
    wait(&mut h, "linked files", |h| {
        h.state()
            .site
            .links
            .as_ref()
            .is_some_and(|links| links.rx.is_none())
    });
    h.run_steps(3);
    assert_eq!(h.state().site.links.as_ref().unwrap().names.len(), 1);
    h.get_by_label_contains("nav.php   ·").click();
    h.run_steps(4);
    let state = h.state();
    assert_eq!(state.docs[state.active].path.as_ref(), Some(&included));
}
