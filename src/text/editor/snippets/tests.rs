use super::*;

fn document(s: &str) -> Document {
    let mut doc = Document::empty(14, 1);
    doc.set_text(s);
    doc.set_syntax("HTML (Twig)".into());
    doc.move_to(doc.len(), false);
    doc
}

fn press(lib: &mut Library, doc: &mut Document, key: Key, shift: bool) -> bool {
    lib.event(
        &egui::Context::default(),
        doc,
        &Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                shift,
                ..Default::default()
            },
        },
    )
}

#[test]
fn shortcuts_respect_language_boundaries_selections_and_extra_cursors() {
    let mut lib = Library::load(None);
    for text in ["", "  ", "anotherocif", "oc", "ocif2", "obj.ocif"] {
        assert!(!press(&mut lib, &mut document(text), Key::Tab, false))
    }
    let mut d = document("ocifmore");
    d.move_to(4, false);
    assert!(!lib.claims_tab(&d));
    let mut d = document("  ocif");
    assert!(!press(&mut lib, &mut d, Key::Tab, true));
    d.set_syntax("PHP".into());
    assert!(!lib.claims_tab(&d));
    d.set_syntax("HTML (Twig)".into());
    d.select_all();
    assert!(!lib.claims_tab(&d));
    d.set_cursors(vec![(0, 0), (6, 6)], 1);
    assert!(!lib.claims_tab(&d));
    d.move_to(6, false);
    assert!(press(&mut lib, &mut d, Key::Tab, false));
    assert!(d.text().starts_with("  {% if telephone %}\n      <a"));
    d.undo();
    assert_eq!(d.text(), "  ocif");
    assert!(!lib.editing(&d));
}

#[test]
fn linked_unicode_fields_reindex_in_document_order_and_cancel_safely() {
    let mut lib = Library::load(None);
    let mut d = document("π ocif");
    lib.items[0].body = "${2:b}/${1:дом}/${2:b}/${1:дом}".into();
    let ctx = egui::Context::default();
    assert!(press(&mut lib, &mut d, Key::Tab, false));
    assert_eq!(d.selected_text(), "дом");
    lib.event(&ctx, &mut d, &Event::Text("мир🌳".into()));
    assert_eq!(d.text(), "π b/мир🌳/b/мир🌳");
    press(&mut lib, &mut d, Key::Backspace, false);
    assert!(press(&mut lib, &mut d, Key::Tab, false));
    assert_eq!(d.selected_text(), "b");
    lib.event(&ctx, &mut d, &Event::Paste("А\r\nБ".into()));
    assert_eq!(d.text(), "π А\nБ/мир/А\nБ/мир");
    press(&mut lib, &mut d, Key::Tab, true);
    assert_eq!(d.selected_text(), "мир");
    press(&mut lib, &mut d, Key::Tab, false);
    press(&mut lib, &mut d, Key::Tab, false);
    assert_eq!(d.sel, (d.len(), d.len()));
    assert!(!lib.editing(&d));
    d.undo();
    assert_eq!(d.text(), "π b/мир/b/мир");
}

#[test]
fn variables_are_literal_and_clipboard_is_lazy() {
    let mut d = document("    один\n    два");
    d.remote = Some(("магазин".into(), "/www/шаблон.twig".into()));
    d.move_to(4, false);
    d.move_to(d.len(), true);
    let mut sn = Item {
        body: "$HOST $FILENAME $FILEPATH $DATE\n$SELECTION\n$HOSTNAME $data".into(),
        ..Default::default()
    };
    let (body, _) = sn.expand(&d, 4, || panic!()).unwrap();
    assert!(body.starts_with("магазин шаблон.twig /www/шаблон.twig "));
    assert!(body.ends_with("\n    один\n    два\n    $HOSTNAME $data"));
    assert!(!body.contains("$DATE"));
    sn.body = "<div>\n    $SELECTION\n</div>".into();
    let (wrapped, _) = sn.expand(&d, 4, || panic!()).unwrap();
    assert_eq!(wrapped, "<div>\n        один\n        два\n    </div>");
    sn.body = "$CLIPBOARD $CLIPBOARD".into();
    let (body, s) = sn.expand(&d, 4, || Ok("${1:foo}$HOST".into())).unwrap();
    assert_eq!(body, "${1:foo}$HOST ${1:foo}$HOST");
    assert!(s.fields.is_empty());
    assert!(sn.expand(&d, 4, || Err("empty".into())).is_err());
}

#[test]
fn imports_are_bounded_and_do_not_replace_existing_items() {
    let mut lib = Library::load(None);
    let json = serde_json::to_vec(&lib.items).unwrap();
    let mut incoming = store::read(&json[..]).unwrap();
    let count = lib.items.len();
    incoming[0].body = "no".into();
    let mut more = incoming[0].clone();
    more.trigger = "new".into();
    incoming.push(more.clone());
    lib.merge(incoming).unwrap();
    assert_eq!(lib.items.len(), count + 1);
    assert_ne!(lib.items[0].body, "no");
    assert!(lib.commit(None, more).is_err());
    assert!(store::read(&b"{}"[..]).is_err());
    assert!(store::read(std::io::repeat(b' ')).is_err());
    let mut invalid = lib.items[0].clone();
    invalid.trigger = "x y".into();
    assert!(lib.commit(None, invalid).is_err());
}

#[test]
fn escaped_or_stale_session_cannot_change_another_file() {
    let mut lib = Library::load(None);
    let mut d = document("ocif");
    press(&mut lib, &mut d, Key::Tab, false);
    assert!(press(&mut lib, &mut d, Key::Escape, false));
    assert!(!lib.editing(&d));
    let mut d = document("ocif");
    press(&mut lib, &mut d, Key::Tab, false);
    d.move_to(0, false);
    assert!(!press(&mut lib, &mut d, Key::Tab, false));
    assert!(!lib.editing(&d));
}

#[test]
fn ui_snippets_fit_narrow_and_wide() {
    use egui_kittest::kittest::Queryable;
    for (width, dark) in [(264., false), (820., true)] {
        let pal = crate::theme::palette(dark, 0, &Default::default());
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(width + 16., 355.))
            .build_ui_state(
                |ui, lib: &mut Library| {
                    crate::theme::apply(ui.ctx(), &pal, dark, 6, 13.);
                    let mut d = document("test");
                    d.select_all();
                    lib.ui(ui, &pal, Some(&mut d), &["PHP".into()]);
                },
                Library::load(None),
            );
        h.run_steps(3);
        h.get_by_label(tr!("Из выделения")).click();
        h.run_steps(3);
        assert_eq!(h.state().form.as_ref().unwrap().1.body, "test");
        h.get_by_label(tr!("Отмена")).click();
        h.run_steps(3);
        assert!(h.state().form.is_none());
        assert!(
            h.output()
                .shapes
                .iter()
                .all(|s| s.clip_rect.right() <= width + 17.)
        );
    }
}

#[test]
fn save_preserves_empty_libraries_and_only_persists_templates() {
    #[derive(Default)]
    struct Memory(std::collections::HashMap<String, String>);
    impl eframe::Storage for Memory {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }
    let mut storage = Memory::default();
    let mut lib = Library::load(None);
    lib.items.clear();
    lib.save(&mut storage);
    assert!(Library::load(Some(&storage)).items.is_empty());
    let item = Item {
        name: "Путь".into(),
        category: "Сайт".into(),
        trigger: "path".into(),
        body: "$HOST ${1:поле}".into(),
        favorite: true,
        ..Default::default()
    };
    lib.commit(None, item).unwrap();
    let mut doc = document("path");
    doc.remote = Some(("private-host".into(), "/a.twig".into()));
    assert!(press(&mut lib, &mut doc, Key::Tab, false));
    assert_eq!(doc.text(), "private-host поле");
    lib.save(&mut storage);
    assert!(!storage.0.values().any(|v| v.contains("private-host")));
    let loaded = Library::load(Some(&storage));
    assert_eq!(loaded.items.len(), 1);
    assert!(loaded.items[0].favorite);
    assert_eq!(loaded.items[0].body, "$HOST ${1:поле}");
    assert!(loaded.active.is_none());
}
