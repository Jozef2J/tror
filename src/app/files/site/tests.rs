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
    assert_eq!(h.state().find.scope, SITE_SCOPE);
    h.state_mut().find_files.show(Some("phone".into()));
    h.run_steps(2);
    h.get_by_label("Найти").click();
    wait(&mut h, "site search", |h| {
        let r = &h.state().site.results;
        r.db.is_some() && !r.busy()
    });
    h.run_steps(3);
    let r = &h.state().site.results;
    assert_eq!(r.rows.len(), 1);
    assert_eq!(r.rows[0].line, 2);
    assert!(r.selection().is_empty());
    assert_eq!(r.db.as_ref().unwrap().hits[0].1, 1);
    h.get_by_label_contains("settings   ·").click();
    h.run_steps(5);
    assert!(dock::has(&h.state().dock, Pane::Db));
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::H);
    h.run_steps(3);
    assert!(h.state().site.replace);
    h.get_by_label("Проверить замену");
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

#[test]
#[ignore]
fn live_site_ftp_search_and_preview() {
    check_preview(remote::Protocol::Ftp, 2121);
}

#[test]
#[ignore]
fn live_site_sftp_search_and_preview() {
    check_preview(remote::Protocol::Sftp, 2222);
}

fn check_preview(protocol: remote::Protocol, port: u16) {
    sandbox("site_host");
    let mut h = app();
    let ctx = h.state().ctx.clone();
    let panel = &mut h.state_mut().remotes[0];
    panel.store.profiles.push(remote::Profile {
        name: "shop".into(),
        host: "127.0.0.1".into(),
        port,
        user: "jozef".into(),
        password: "secret".into(),
        protocol,
        directory: "/www".into(),
        production: true,
        ..Default::default()
    });
    if protocol == remote::Protocol::Sftp {
        panel
            .trust(
                format!("127.0.0.1:{port}"),
                std::env::var("TROR_TEST_SITE_KEY").unwrap(),
            )
            .unwrap();
    }
    panel.reopen(&ctx, "shop", "/www/site.php").unwrap();
    wait(&mut h, "site.php", |h| {
        h.state()
            .docs
            .iter()
            .any(|d| d.remote.as_ref().is_some_and(|r| r.1 == "/www/site.php"))
    });
    let state = h.state_mut();
    state.run(Action::SiteReplace, &ctx);
    state.find_files.show(Some("price".into()));
    state.site.replacement = "amount".into();
    state.start_site(&ctx);
    wait(&mut h, "host search", |h| !h.state().site.results.busy());
    let r = &h.state().site.results;
    assert_eq!(r.rows.len(), 1, "{}", r.status);
    assert_eq!(r.rows[0].line, 2);
    assert_eq!(r.rows[0].path, "/www/site.php");
    h.run_steps(3);
    h.get_by_label("Проверить замену").click();
    wait(&mut h, "preview", |h| {
        h.state().site.review.is_some() || !h.state().site.message.is_empty()
    });
    h.run_steps(2);
    assert_eq!(h.state().site.review.as_ref().unwrap().count, 2);
    h.get_by_label("Подтвердить замену");
    h.get_by_label("К результатам").click();
    h.run_steps(2);
    assert!(h.state().site.review.is_none());
}
