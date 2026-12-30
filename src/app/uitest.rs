use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

pub(super) fn sandbox(name: &str) -> PathBuf {
    let home = std::env::temp_dir().join(format!("tror-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_DATA_HOME", home.join("data"));
        std::env::set_var("XDG_CONFIG_HOME", home.join("config"));
        std::env::set_var("LANG", "ru_RU.UTF-8");
    }
    home
}

pub(super) fn stored(state: &TrorApp) -> Option<PathBuf> {
    state.remotes[0].store.path().map(Path::to_path_buf)
}

pub(super) struct Editor<'a>(Harness<'a, Option<TrorApp>>);

impl<'a> std::ops::Deref for Editor<'a> {
    type Target = Harness<'a, Option<TrorApp>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Editor<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Editor<'_> {
    pub(super) fn state(&self) -> &TrorApp {
        self.0.state().as_ref().expect("initial UI frame")
    }

    pub(super) fn state_mut(&mut self) -> &mut TrorApp {
        self.0.state_mut().as_mut().expect("initial UI frame")
    }
}

pub(super) fn app<'a>() -> Editor<'a> {
    use eframe::App;
    let mut frame = eframe::Frame::_new_kittest();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(
            move |ui, app: &mut Option<TrorApp>| {
                let app = app.get_or_insert_with(|| {
                    TrorApp::new(&eframe::CreationContext::_new_kittest(ui.ctx().clone()))
                });
                app.logic(ui.ctx(), &mut frame);
                App::ui(app, ui, &mut frame);
            },
            None,
        );
    harness.run_steps(4);
    Editor(harness)
}

#[test]
#[ignore]
fn ui_starts_and_shows_menu() {
    sandbox("start");
    let harness = app();
    harness.get_by_label("Файл");
    harness.get_by_label("Правка");
    harness.get_by_label("Свернуть окно");
    harness.get_by_label("Развернуть окно");
    harness.get_by_label("Закрыть окно");
}

#[test]
#[ignore]
fn ui_deploy_requires_connected_hosts() {
    sandbox("deploy");
    let mut h = app();
    let ctx = h.state().ctx.clone();
    h.state_mut().run(Action::Show(Pane::Publish), &ctx);
    h.run_steps(4);
    h.get_by_label("Подключите два хоста. Выберите файлы на исходном хосте и нажмите правой кнопкой → Выкладка. На втором хосте откройте нужную папку.");
}

#[allow(dead_code)]
fn labels(harness: &Editor<'_>) -> Vec<String> {
    harness
        .query_all(egui_kittest::kittest::by())
        .filter_map(|n| {
            use egui_kittest::kittest::NodeT;
            n.accesskit_node().label()
        })
        .collect()
}

pub(super) fn wait(
    harness: &mut Editor<'_>,
    what: &str,
    done: impl Fn(&Editor<'_>) -> bool,
) {
    for _ in 0..300 {
        harness.step();
        if done(harness) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("не дождались: {what}");
}

#[test]
#[ignore]
fn ui_edit_and_save_file() {
    let home = sandbox("save");
    let file = home.join("index.php");
    std::fs::write(&file, "<?php\n").unwrap();
    let mut harness = app();
    harness.state_mut().open_path(&file, 0.0);
    harness.run_steps(3);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::End);
    harness.event(egui::Event::Text("echo 1;".into()));
    harness.run_steps(2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run_steps(3);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "<?php\necho 1;");
    let names: Vec<_> = std::fs::read_dir(&home)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(
        names
            .iter()
            .all(|n| !n.to_string_lossy().contains("trorpad-save")),
        "{names:?}"
    );
}

#[test]
#[ignore]
fn ui_database_search_finds_rows() {
    let home = sandbox("db");
    let path = home.join("shop.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE goods (id INTEGER PRIMARY KEY, title TEXT);
             INSERT INTO goods (title) VALUES ('Чайник Bosch'), ('Кружка');
             CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);
             INSERT INTO users (name) VALUES ('bosch fan');",
        )
        .unwrap();
    }
    let mut harness = app();
    {
        let state = harness.state_mut();
        let mut store = crate::remote::Store::load(stored(state));
        store
            .replace(vec![crate::db::DbProfile {
                name: "shop".into(),
                kind: crate::db::DbKind::Sqlite,
                file: path.to_string_lossy().into_owned(),
                ..Default::default()
            }])
            .unwrap();
        state.settings.show(&mut state.dock, Pane::Db);
    }
    harness.run_steps(3);
    harness.get_by_label("Подключить «shop»").click();
    wait(&mut harness, "подключение к базе", |h| {
        h.query_by_label("Новый запрос").is_some()
    });
    harness.get_by_label("Поиск по базе").click();
    harness.run_steps(2);
    let row = harness
        .get_all_by_label("Найти")
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .unwrap()
        .rect()
        .center()
        .y;
    let field = harness
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .min_by(|a, b| {
            (a.rect().center().y - row)
                .abs()
                .total_cmp(&(b.rect().center().y - row).abs())
        })
        .unwrap();
    field.click();
    harness.run_steps(1);
    harness.event(egui::Event::Text("BOSCH".into()));
    harness.run_steps(1);
    harness.key_press(egui::Key::Enter);
    wait(&mut harness, "результаты поиска", |h| {
        h.query_by_label_contains("Найдено строк").is_some()
    });
    harness.get_by_label_contains("Найдено строк: 2, таблиц: 2 из 2");
    harness.get_by_label("goods · строк: 1");
    harness.get_by_label("users · строк: 1");
    harness.get_by_label("Отключиться").click();
    wait(&mut harness, "отключение от базы", |h| h.query_by_label("Подключить «shop»").is_some());
    harness.get_by_label("Подключить «shop»").click();
    wait(&mut harness, "повторное подключение", |h| h.query_by_label("Отключиться").is_some());

}

#[test]
#[ignore]
fn ui_database_profiles_add_and_save() {
    sandbox("dbprof");
    let mut harness = app();
    {
        let state = harness.state_mut();
        state.settings.show(&mut state.dock, Pane::Db);
    }
    harness.run_steps(3);
    let databases = |h: &Editor<'_>| crate::remote::Store::load(stored(h.state())).count::<crate::db::DbProfile>();
    let before = databases(&harness);
    harness.get_all_by_label("Создать профиль")
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().click();
    harness.run_steps(3);
    harness.get_by_label(&format!("Базы данных · {}", before + 1));
    harness.get_by_label("Рабочая база (PROD)").click();
    harness.run_steps(2);
    harness.get_by_label("Только просмотр").click();
    harness.run_steps(2);
    harness.get_by_label("Сохранить").click();
    harness.run_steps(3);
    assert!(harness.query_by_label_contains("Базы данных ·").is_none());
    assert_eq!(databases(&harness), before + 1);
    let store = crate::remote::Store::load(stored(harness.state()));
    let profile = store.get::<crate::db::DbProfile>(before).unwrap();
    assert!(profile.production && profile.read_only);
}

#[test]
#[ignore]
fn ui_database_profiles_sort_filter_and_edit() {
    sandbox("db_profiles_list");
    let mut harness = app();
    {
        let state = harness.state_mut();
        let mut store = crate::remote::Store::load(stored(state));
        store.replace(vec![
            crate::db::DbProfile { name: "zeta".into(), host: "db-zeta.example".into(), ..Default::default() },
            crate::db::DbProfile { name: "Alpha".into(), host: "db-alpha.example".into(), ..Default::default() },
        ]).unwrap();
        state.settings.show(&mut state.dock, Pane::Db);
    }
    harness.run_steps(3);
    assert!(harness.get_by_label("Alpha").rect().top() < harness.get_by_label("zeta").rect().top());
    harness.get_by_label("Alpha").click();
    harness.run_steps(2);
    harness.get_by_label("Подключить «Alpha»");
    harness.get_by_label("Изменить профиль").click();
    harness.run_steps(3);
    harness.get_by_label("Сохранить");
    harness.get_by_label("Отмена").click();
    harness.run_steps(3);
    harness.get_all_by_role(egui::accesskit::Role::TextInput)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().click();
    harness.run_steps(1);
    harness.event(egui::Event::Text("DB-ZETA".into()));
    harness.run_steps(2);
    assert!(harness.query_by_label("Alpha").is_none());
    harness.get_by_label("zeta");
}

#[test]
#[ignore]
fn ui_remote_hosts_explains_empty_state() {
    sandbox("hosts");
    let mut harness = app();
    {
        let state = harness.state_mut();
        state.settings.show(&mut state.dock, Pane::Hosts);
    }
    harness.run_steps(3);
    harness.get_by_label("Создать профиль");
    harness.state_mut().remotes[0]
        .store
        .profiles
        .push(crate::remote::Profile::new("site".into()));
    harness.run_steps(3);
    harness.get_by_label("Подключить");
}

#[test]
#[ignore]
fn ui_settings_open_and_switch_page() {
    sandbox("settings");
    let mut harness = app();
    {
        let state = harness.state_mut();
        state.settings.show(&mut state.dock, Pane::Settings);
    }
    harness.run_steps(3);
    harness.get_by_label("Обновления и язык").click();
    harness.run_steps(2);
    harness.get_by_label_contains("Установлена версия");
    harness.get_all_by_role(egui::accesskit::Role::TextInput)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().click();
    harness.run_steps(2);
    harness.get_all_by_role(egui::accesskit::Role::TextInput)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().type_text("пробел");
    harness.run_steps(4);
    harness.get_by_label_contains("Редактор · ");
    harness.get_by_label_contains("Показывать пробелы и табуляции");
    assert!(harness.query_by_label_contains("Номера строк").is_none());
}

#[test]
#[ignore]
fn ui_numeric_field_filters_paste_and_clamps_on_blur() {
    let mut h = Harness::builder().build_ui_state(|ui, lanes: &mut u8| {
        let label = ui.label(tr!("Передач одновременно"));
        tror_ui::numbers::number(ui, lanes, 1..=8, 60.0, false).labelled_by(label.id);
    }, 1);
    h.run_steps(2);
    h.get_by_role(egui::accesskit::Role::TextInput).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Paste("5xй".into()));
    h.run_steps(2);
    assert_eq!(*h.state(), 5);
    h.event(egui::Event::Text("0".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert_eq!(*h.state(), 8);
}

#[test]
#[ignore]
fn ui_find_selected_line_break_and_spaces() {
    let home = sandbox("find-whitespace");
    let file = home.join("a.txt");
    std::fs::write(&file, "a\r\n  b\r\n  c").unwrap();
    let mut h = app();
    h.state_mut().open_path(&file, 0.0);
    h.run_steps(3);
    let active = h.state().active;
    h.state_mut().docs[active].sel = (4, 1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.run_steps(3);
    assert_eq!(h.state().search.query, "\n  ");
    h.get_by_label("Показать замену (Ctrl+H)").click();
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::Enter);
    h.run_steps(2);
    h.event(egui::Event::Text(" ".into()));
    h.run_steps(2);
    h.get_by_label("Заменить все").click();
    h.run_steps(3);
    assert_eq!(h.state().docs[active].text(), "a\n b\n c");
}

#[test]
#[ignore]
fn ui_find_and_replace_in_document() {
    let home = sandbox("find");
    let file = home.join("a.txt");
    std::fs::write(&file, "price price cost").unwrap();
    let mut harness = app();
    harness.state_mut().open_path(&file, 0.0);
    harness.run_steps(3);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::H);
    harness.run_steps(3);
    let query_rect = |h: &Editor<'_>| h.get_all_by_role(egui::accesskit::Role::TextInput)
        .map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
    let original = query_rect(&harness);
    let check_position = |h: &Editor<'_>| {
        let rect = query_rect(h);
        assert!((rect.top() - original.top()).abs() <= 1.0);
        assert!((rect.left() - original.left()).abs() <= 1.0);
        assert!((rect.right() - original.right()).abs() <= 1.0);
    };
    let expanded = harness.state().search.bar_height();
    for _ in 0..6 {
        harness.get_by_label("Скрыть замену").click();
        for _ in 0..3 {
            harness.run_steps(1);
            check_position(&harness);
        }
        assert!(harness.state().search.bar_height() < expanded);
        assert!(harness.query_by_label("Заменить все").is_none());
        harness.get_by_label("Показать замену (Ctrl+H)").click();
        for _ in 0..3 {
            harness.run_steps(1);
            check_position(&harness);
        }
        assert_eq!(harness.state().search.bar_height(), expanded);
        harness.get_by_label("Заменить все");
    }
    let mut inputs: Vec<_> = harness
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .map(|n| n.rect().top())
        .collect();
    inputs.sort_by(|a, b| a.total_cmp(b));
    assert!(inputs.len() >= 2, "{inputs:?}");
    let field = |harness: &Editor<'_>, top: f32| {
        harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .find(|n| n.rect().top() == top)
            .unwrap()
            .click();
    };
    field(&harness, inputs[0]);
    harness.run_steps(1);
    harness.event(egui::Event::Text("price".into()));
    field(&harness, inputs[1]);
    harness.run_steps(1);
    harness.event(egui::Event::Text("cost2".into()));
    harness.run_steps(2);
    harness.get_by_label("Заменить все").click();
    harness.run_steps(3);
    let state = harness.state();
    assert_eq!(
        state.docs[state.active].text(),
        "cost2 cost2 cost"
    );
}

#[test]
#[ignore]
fn ui_replace_one_respects_whole_word() {
    let home = sandbox("replace-whole-word");
    let file = home.join("a.txt");
    std::fs::write(&file, "concat cat").unwrap();
    let mut h = app();
    h.state_mut().open_path(&file, 0.0);
    h.run_steps(3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::H);
    h.run_steps(3);
    let inputs = h.get_all_by_role(egui::accesskit::Role::TextInput);
    let mut tops: Vec<_> = inputs.map(|n| n.rect().top()).collect();
    tops.sort_by(|a, b| a.total_cmp(b));
    for (top, value) in [(tops[0], "cat"), (tops[1], "dog")] {
        h.get_all_by_role(egui::accesskit::Role::TextInput)
            .find(|n| n.rect().top() == top).unwrap().click();
        h.run_steps(1);
        h.event(egui::Event::Text(value.into()));
        h.run_steps(2);
    }
    h.get_by_label("Слово целиком").click();
    h.run_steps(3);
    let active = h.state().active;
    h.state_mut().docs[active].jump_to(3, 6);
    h.run_steps(1);
    h.get_by_label("Заменить").click();
    h.run_steps(3);
    assert_eq!(h.state().docs[active].text(), "concat cat");
    assert_eq!(h.state().docs[active].selection(), 7..10);
    h.get_by_label("Заменить").click();
    h.run_steps(3);
    assert_eq!(h.state().docs[active].text(), "concat dog");
}

#[test]
#[ignore]
fn ui_transfer_blank_line_to_left() {
    let home = sandbox("diff-blank");
    let left = home.join("left.txt");
    let right = home.join("right.txt");
    std::fs::write(&right, "а\n\n").unwrap();
    std::fs::write(&left, "а").unwrap();
    let mut h = app();
    h.state_mut().open_path(&right, 0.0);
    h.state_mut().open_path(&left, 0.0);
    h.run_steps(3);
    let ctx = h.state().ctx.clone();
    h.state_mut().run(Action::Compare, &ctx);
    h.run_steps(3);
    let swap = h.get_by_label("Поменять местами").rect();
    let row = (h.state().settings.look.font_size * 1.5).round();
    h.hover_at(egui::pos2(swap.center().x, swap.bottom() + 6.0 + row * 1.5));
    h.run_steps(3);
    h.get_by_label("Перенести этот блок в левый файл").click();
    h.run_steps(3);
    h.get_by_label("Различий нет");
    let doc = h.state().docs.iter().find(|d| d.path.as_ref() == Some(&left)).unwrap();
    assert_eq!(doc.text(), "а\n\n");
    assert!(doc.dirty());
    assert_eq!(std::fs::read_to_string(&left).unwrap(), "а");
}

#[test]
#[ignore]
fn ui_import_filezilla_sites() {
    let home = sandbox("import");
    let dir = home.join("config").join("filezilla");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("sitemanager.xml"),
        "<FileZilla3><Servers><Server><Host>shop.example.de</Host><Port>22</Port><Protocol>1</Protocol><User>web</User><Pass encoding=\"base64\">c2VjcmV0</Pass><Name>Магазин</Name></Server></Servers></FileZilla3>",
    )
    .unwrap();
    let mut harness = app();
    {
        let state = harness.state_mut();
        state.settings.show(&mut state.dock, Pane::Hosts);
    }
    harness.run_steps(3);
    harness.get_by_label("Создать профиль").click();
    harness.run_steps(3);
    harness.get_by_label("Импорт…").hover();
    harness.run_steps(2);
    harness.get_by_label("Импорт…").click();
    harness.run_steps(4);
    harness.get_by_label("Из FileZilla").click();
    harness.run_steps(3);
    harness.get_by_label_contains("Добавлено подключений: 1");
    harness.get_by_label("Сохранить").click();
    harness.run_steps(3);
    let profiles = &harness.state().remotes[0].store.profiles;
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].host, "shop.example.de");
    assert_eq!(profiles[0].password, "secret");
}

#[test]
#[ignore]
fn ui_quick_open_and_command_palette() {
    let home = sandbox("jump");
    std::fs::create_dir_all(home.join("site/local/templates")).unwrap();
    std::fs::write(
        home.join("site/local/templates/product_card.php"),
        "<?php\n",
    )
    .unwrap();
    std::fs::write(home.join("site/index.php"), "<?php\n").unwrap();
    let mut harness = app();
    harness.state_mut().project.set_root(home.join("site"));
    harness.run_steps(2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::P);
    harness.run_steps(2);
    wait(&mut harness, "список файлов", |h| {
        h.state().jump.files.len() == 2
    });
    harness.event(egui::Event::Text("prodc".into()));
    harness.run_steps(2);
    harness.get_by_label("product_card.php");
    harness.key_press(egui::Key::Enter);
    harness.run_steps(3);
    let state = harness.state();
    assert!(!state.jump.open);
    assert_eq!(state.docs[state.active].title(), "product_card.php");
    harness.key_press(egui::Key::F1);
    harness.run_steps(2);
    harness.event(egui::Event::Text("журн".into()));
    harness.run_steps(2);
    harness.get_by_label("Журнал");
    harness.key_press(egui::Key::Enter);
    harness.run_steps(3);
    assert!(!harness.state().jump.open);
}

#[test]
#[ignore]
fn ui_tab_indents_selected_lines() {
    let home = sandbox("indent");
    let file = home.join("a.php");
    std::fs::write(&file, "<?php\none();\ntwo();\nthree();\n").unwrap();
    let mut harness = app();
    harness.state_mut().open_path(&file, 0.0);
    harness.run_steps(3);
    let text = |harness: &Editor<'_>| {
        let state = harness.state();
        state.docs[state.active].text()
    };
    harness.key_press(egui::Key::ArrowDown);
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
    harness.run_steps(2);
    harness.key_press(egui::Key::Tab);
    harness.run_steps(2);
    assert_eq!(text(&harness), "<?php\n\tone();\n\ttwo();\nthree();\n");
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    harness.run_steps(2);
    assert_eq!(text(&harness), "<?php\none();\ntwo();\nthree();\n");
    harness.key_press(egui::Key::Escape);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Home);
    harness.key_press(egui::Key::ArrowDown);
    let add = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
    harness.key_press_modifiers(add, egui::Key::ArrowDown);
    harness.key_press_modifiers(add, egui::Key::ArrowDown);
    harness.run_steps(2);
    harness.key_press(egui::Key::Tab);
    harness.run_steps(2);
    assert_eq!(text(&harness), "<?php\n\tone();\n\ttwo();\n\tthree();\n");
}

#[test]
#[ignore]
fn ui_database_structure_renames_column() {
    let home = sandbox("structure");
    let path = home.join("shop.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE goods (id INTEGER PRIMARY KEY, title TEXT, price INTEGER NOT NULL DEFAULT 0);
             INSERT INTO goods (title) VALUES ('Чайник'), ('Кружка');",
        )
        .unwrap();
    }
    let mut harness = app();
    {
        let state = harness.state_mut();
        let mut store = crate::remote::Store::load(stored(state));
        store
            .replace(vec![crate::db::DbProfile {
                name: "shop".into(),
                kind: crate::db::DbKind::Sqlite,
                file: path.to_string_lossy().into_owned(),
                ..Default::default()
            }])
            .unwrap();
        state.settings.show(&mut state.dock, Pane::Db);
    }
    harness.run_steps(3);
    harness.get_by_label("Подключить «shop»").click();
    wait(&mut harness, "подключение к базе", |h| {
        h.query_by_label("Новый запрос").is_some()
    });
    wait(&mut harness, "список таблиц", |h| {
        h.query_by_label_contains("goods").is_some()
    });
    harness.get_by_label("goods").click_secondary();
    harness.run_steps(2);
    harness.get_by_label("Структура").click();
    wait(&mut harness, "структура таблицы", |h| {
        h.query_by_label("title").is_some()
    });
    harness.get_by_label_contains("2 строки");
    harness.get_by_label("title").click();
    harness.run_steps(2);
    harness.get_by_label("Изменить…").click();
    harness.run_steps(2);
    let field = harness
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .find(|n| n.value().as_deref() == Some("title"))
        .unwrap();
    field.click();
    harness.run_steps(1);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.event(egui::Event::Text("name".into()));
    harness.run_steps(2);
    harness.get_by_label_contains("RENAME COLUMN \"title\" TO \"name\"");
    harness.get_by_label("Выполнить").hover();
    harness.run_steps(1);
    harness.get_by_label("Выполнить").click();
    wait(&mut harness, "изменение структуры", |h| {
        h.query_by_label("name").is_some() && h.query_by_label("Выполнить").is_none()
    });
    let conn = rusqlite::Connection::open(&path).unwrap();
    let names: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('goods')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(names, ["id", "name", "price"]);
}

#[test]
#[ignore]
fn ui_log_selection_survives_wheel_scroll() {
    sandbox("logscroll");
    let mut harness = app();
    harness.key_press(egui::Key::F1);
    harness.run_steps(2);
    harness.event(egui::Event::Text("журн".into()));
    harness.run_steps(2);
    harness.key_press(egui::Key::Enter);
    harness.run_steps(3);
    harness.state_mut().log = (0..400)
        .map(|i| (format!("10:00:00  line {i:03}"), crate::system::trace::Kind::Info))
        .collect();
    harness.run_steps(3);
    let top = harness.get_by_label_contains("Обмен с сервером").rect();
    let left = harness.get_by_label_contains("line 399").rect().left();
    let start = egui::pos2(left + 40.0, top.bottom() + 60.0);
    let pointer = |harness: &mut Editor<'_>, pos: egui::Pos2, pressed: Option<bool>| {
        harness.event(egui::Event::PointerMoved(pos));
        if let Some(pressed) = pressed {
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        harness.run_steps(2);
    };
    pointer(&mut harness, start, None);
    pointer(&mut harness, start, Some(true));
    let end = start + egui::vec2(60.0, 40.0);
    pointer(&mut harness, end, None);
    for _ in 0..6 {
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 3.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        harness.run_steps(2);
        pointer(&mut harness, end, None);
    }
    pointer(&mut harness, end, Some(false));
    harness.event(egui::Event::Copy);
    harness.run_steps(1);
    let copied = harness
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_default();
    assert!(copied.lines().count() > 3, "{copied:?}");
}

#[test]
#[ignore]
fn ui_plugin_update_keeps_working_version_on_cancel_or_error() {
    sandbox("plugin-update");
    let mut harness = app();
    let package = |version: &str, body: &str| {
        let mut manifest = serde_json::json!({"id":"demo","name":"Demo","version":version});
        if version == "2.0" {
            manifest["permissions"] = serde_json::json!(["network"]);
            manifest["domains"] = serde_json::json!(["sync.example.org"]);
        }
        let wasm = wat::parse_str(format!(
            r#"(module (memory (export "memory") 1)
            (func (export "trorpad_alloc") (param i32) (result i32) i32.const 64)
            (func (export "trorpad_free") (param i32 i32))
            (func (export "trorpad_handle") (param i32 i32) (result i64) {body}))"#
        ))
        .unwrap();
        plugins::Manager::pending(crate::plugins::Package::read(vec![
            ("plugin.json".into(), manifest.to_string().into_bytes()),
            ("plugin.wasm".into(), wasm),
        ]).unwrap())
    };
    for (version, body, action, expected) in [
        ("1.0", "i64.const 0", "Установить", "1.0"),
        ("2.0", "i64.const 0", "Отмена", "1.0"),
        ("2.0", "unreachable", "Обновить", "1.0"),
        ("2.0", "i64.const 0", "Обновить", "2.0"),
    ] {
        harness.state_mut().manager = Some(package(version, body));
        harness.run_steps(4);
        if version == "2.0" {
            harness.get_by_label_contains("Новое разрешение");
            harness.get_by_label("Новый адрес · sync.example.org");
        }
        harness.get_by_label(action).click();
        harness.run_steps(4);
        if body == "unreachable" {
            harness.get_by_label_contains("Не удалось установить");
        }
        harness.get_by_label(&format!("{expected} · demo"));
        harness.get_by_label("Работает");
        assert_eq!(harness.state().plugins.workers().count(), 1);
    }
    for action in ["Отмена", "Вернуть 1.0"] {
        harness.get_by_label("Вернуть 1.0…").click();
        harness.run_steps(4);
        harness.get_by_label_contains("будут потеряны");
        harness.get_by_label(action).click();
        harness.run_steps(4);
        harness.get_by_label(if action == "Отмена" { "2.0 · demo" } else { "1.0 · demo" });
    }
    harness.get_by_label("Работает");
    assert_eq!(harness.state().plugins.workers().count(), 1);
}

#[test]
#[ignore]
fn ui_plugin_catalog_filters_incompatible_entries() {
    sandbox("plugin-catalog");
    let mut h = app();
    let entries = crate::plugins::catalog::parse(r#"{"plugins":[
        {"id":"demo","name":"Demo","version":"1","download":"https://example.org","sha256":"ab","category":"Tools","min_trorpad":"0.50.0","changelog_ru":"Тестовый выпуск"},
        {"id":"later","name":"Later","version":"2","download":"https://example.org","sha256":"cd","min_trorpad":"999.0.0"}
    ]}"#).unwrap();
    h.state_mut().manager = Some(plugins::Manager::catalog_preview(entries));
    h.run_steps(4);
    h.get_by_label("Каталог").click();
    h.run_steps(4);
    h.get_by_label("Совместим");
    h.get_by_label("Нужен TrorPad 999.0.0");
    h.get_by_label_contains("Тестовый выпуск");
    h.get_by_label("Установить");
    let versions = egui_kittest::kittest::by().value("Все версии");
    h.get(versions.clone()).hover();
    h.run_steps(4);
    h.get(versions).click();
    h.run_steps(4);
    h.get_by_label("Совместимые").click();
    h.run_steps(4);
    assert!(h.query_by_label("Later").is_none());
    h.get_by_label("Demo");
    let search = egui::accesskit::Role::TextInput;
    h.get_all_by_role(search)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().hover();
    h.run_steps(3);
    h.get_all_by_role(search)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().click();
    h.run_steps(3);
    h.get_all_by_role(search)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().type_text("missing");
    h.run_steps(4);
    h.get_by_label("Ничего не найдено");
}

#[test]
#[ignore]
fn ui_plugin_confirmation_shows_action_and_returns_answer() {
    use crate::plugins::gate::{Gate, Question, Verdict};
    sandbox("ask");
    let mut harness = app();
    let (gate, asks) = Gate::new();
    let waiting = std::thread::spawn(move || {
        gate.ask(
            "Git",
            Question::Action {
                kind: "db:shop".into(),
                title: "shop".into(),
                detail: "UPDATE b_catalog_price SET PRICE = 100 WHERE ID = 7".into(),
                reason: "исправить цену".into(),
            },
            None,
        )
    });
    let ask = asks.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    harness.state_mut().plugin_ask = Some(ask);
    harness.run_steps(3);
    harness.get_by_label_contains("Git хочет выполнить запрос к shop");
    harness.get_by_label_contains("UPDATE b_catalog_price");
    harness.get_by_label_contains("исправить цену");
    harness.get_by_label("Разрешить до конца сеанса").click();
    harness.run_steps(3);
    assert_eq!(waiting.join().unwrap(), Verdict::Session);
    assert!(harness.state().plugin_ask.is_none());
    let (gate, asks) = Gate::new();
    let waiting = std::thread::spawn(move || {
        gate.ask("Git", Question::Domain("api.github.com".into()), None)
    });
    let ask = asks.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    harness.state_mut().plugin_ask = Some(ask);
    harness.run_steps(3);
    harness.get_by_label_contains("api.github.com");
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);
    assert_eq!(waiting.join().unwrap(), Verdict::Deny);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore]
fn ui_restart_after_portable_update() {
    use crate::system::update::{Event, Kind, Release};
    let exe = std::env::current_exe().unwrap();
    let Some(dir) = std::env::var_os("TROR_UPDATE_TEST_DIR").map(PathBuf::from) else {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("portable editor");
        std::fs::copy(exe, &copy).unwrap();
        let result = std::process::Command::new(&copy)
            .env("TROR_UPDATE_TEST_DIR", dir.path())
            .args(["--ignored", "--exact", "app::uitest::ui_restart_after_portable_update"])
            .status().unwrap();
        assert!(result.success());
        assert_eq!(std::fs::read_to_string(dir.path().join("started")).unwrap(), "--restart");
        return;
    };
    assert_eq!(exe, dir.join("portable editor"));
    sandbox("update-restart");
    let fresh = dir.join("portable editor.new");
    std::fs::write(&fresh, r#"#!/bin/sh
printf '%s' "$1" > "$(dirname "$0")/started"
"#).unwrap();
    let mut h = app();
    let (tx, rx) = std::sync::mpsc::channel();
    h.state_mut().update.rx = Some(rx);
    tx.send(Event::Found(Release {
        version: "0.0.0-test".into(),
        notes: Vec::new(),
        file: None,
        sums: None,
    })).unwrap();
    tx.send(Event::Ready(fresh, Kind::Portable)).unwrap();
    h.run_steps(4);
    assert!(exe.with_extension("old").exists());
    let close = |h: &mut Editor<'_>| {
        h.get_by_label("Перезапустить сейчас").click();
        h.run_steps(3);
        assert!(h.state().update.restart);
        h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap()
            .events.push(egui::ViewportEvent::Close);
        h.run_steps(3);
    };
    let ctx = h.state().ctx.clone();
    h.state_mut().run(Action::New, &ctx);
    h.state_mut().settings.keep_session = false;
    h.state_mut().docs[0].set_text("черновик");
    h.run_steps(3);
    close(&mut h);
    h.get_by_label("Отмена").click();
    h.run_steps(3);
    assert!(!h.state().update.restart);
    assert!(!dir.join("started").exists());
    assert_eq!(h.state().docs[0].text(), "черновик");
    h.state_mut().settings.keep_session = true;
    close(&mut h);
    wait(&mut h, "запуск новой копии", |_| dir.join("started").exists());
}

#[test]
#[ignore]
fn ui_update_notes_fit_in_the_card() {
    sandbox("notes");
    let mut harness = app();
    let notes = "TrorPad 0.32.0\n\nPlugin API 3: the groundwork for the Git and AI assistant plugins.\n\n- Confirmations shown by TrorPad itself. Before a plugin writes to a\n  server, runs a database query, runs a command or changes a Git\n  repository, TrorPad shows what exactly will be done and why, and waits:\n  Allow, Allow until closed, or Refuse. A plugin cannot skip this window.\n- Git (permission \"git\"): Git commands in the project folder using the\n  Git installed on the computer. Reading commands run at once; commit,\n  push, pull, merge and other changes ask first. Options that make Git\n  run other programs are refused. If Git is missing, TrorPad says how to\n  install it (new \"Installing Git\" section on the help site).\n- Commands (permission \"console\"): run a command on this computer or on a\n  host over SSH, always after confirmation, and get its output.\n- Secrets: a plugin setting of type \"secret\" (token, API key) is stored in\n  the OS credential store. The plugin never receives it; TrorPad inserts\n  it into the request itself.\n- Allowed addresses: a plugin lists the addresses it calls in plugin.json.\n  For any other address TrorPad asks once and remembers the answer; the\n  answers can be reviewed and forgotten in Plugin manager.\n- Longer network requests for plugins (up to 10 minutes).\n- SDK trorpad-plugin 1.2.0: host::git, host::exec, host::http_timeout,\n  host::because (the reason shown in the confirmation).\n\nTrorPad 0.32.0\n\nAPI плагинов 3: основа для плагинов Git и ИИ-ассистента.\n\n- Подтверждения показывает сам TrorPad. Прежде чем плагин запишет файл\n  на сервер, выполнит запрос к базе.\n- Долгие сетевые запросы плагинов (до 10 минут).\n- SDK trorpad-plugin 1.2.0: host::git, host::exec, host::http_timeout,\n  host::because (причина, которая видна в подтверждении).\n";
    harness.state_mut().update.found = Some(crate::system::update::Release {
        version: "0.32.0".into(),
        notes: vec![("0.33.0".into(), "TrorPad 0.33.0\n\nFix.\n\nTrorPad 0.33.0\n\nИсправлено отображение.\n".into()), ("0.32.0".into(), notes.into())],
        file: None,
        sums: None,
    });
    harness.run_steps(4);
    let last = harness.get_by_label_contains("API плагинов 3");
    let bottom = {
        use egui_kittest::kittest::NodeT;
        last.accesskit_node().raw_bounds().map(|b| b.y1).unwrap_or(f64::MAX)
    };
    assert!(bottom < 800.0, "{bottom}");
    let sdk = harness.get_by_label_contains("host::because (причина");
    let bottom = {
        use egui_kittest::kittest::NodeT;
        sdk.accesskit_node().raw_bounds().map(|b| b.y1).unwrap_or(f64::MAX)
    };
    assert!(bottom < 760.0, "{bottom}");
    assert!(harness.query_by_label_contains("Confirmations shown by TrorPad").is_none());
    harness.get_by_label("TrorPad 0.33.0");
    harness.get_by_label("Исправлено отображение.");
}

#[test]
#[ignore]
fn ui_session_history_and_work_log() {
    let dir = sandbox("history");
    let file = dir.join("test.php");
    std::fs::write(&file, "abc").unwrap();
    let mut h = app();
    h.state_mut().open_path(&file, 0.0);
    let ctx = h.state().ctx.clone();
    h.state_mut().docs[0].set_text("def");
    h.state_mut().run(Action::Show(Pane::FileHistory), &ctx);
    h.run_steps(4);
    h.get_by_label("Вернуть в редактор").click();
    h.run_steps(3);
    assert_eq!(h.state().docs[0].text(),"abc");
    h.state_mut().docs[0].undo();
    assert_eq!(h.state().docs[0].text(),"def");
    h.state_mut().run(Action::Show(Pane::WorkLog), &ctx);
    h.run_steps(4);
    h.get_by_label("Подключите хост для просмотра журнала.");
}

#[test]
#[ignore]
fn ui_conflicts_wait_for_each_document() {
    let _home = sandbox("conflicts");
    let mut h = app();
    let ctx = h.state().ctx.clone();
    let app = h.state_mut();
    let mut events = Vec::new();
    for path in ["/one.php", "/two.php"] {
        let id = app.next_id;
        app.next_id += 1;
        let mut d = Document::open_remote(id, "site", path, b"before".to_vec()).unwrap();
        d.set_text("mine");
        for _ in 0..2 {
            events.push(PanelEvent::Conflict {
                doc: (id, d.version),
                profile: "site".into(),
                path: path.into(),
                server: b"theirs".to_vec(),
            });
        }
        app.docs.push(d);
    }
    app.remote_events(&ctx, 0, events);
    h.run_steps(4);
    for name in ["one.php", "two.php"] {
        h.get_by_label_contains(&format!("«{name}» изменился"));
        h.get_by_label("Отмена").click();
        h.run_steps(4);
    }
    assert!(h.query_by_label("Перезаписать").is_none());
    for doc in h.state().docs.iter().filter(|d| d.remote.is_some()) {
        assert!(doc.dirty());
        assert_eq!(doc.text(), "mine");
    }
}

#[test]
#[ignore]
fn ui_server_history_restores_only_the_buffer() {
    use crate::remote::{Profile, JournalHost, backup};
    let _home = sandbox("server-history");
    let mut h = app();
    let ctx = h.state().ctx.clone();
    let app = h.state_mut();
    let path = "/www/catalog.php";
    let profile = Profile::new("Магазин".into());
    let host = JournalHost::from(&profile);
    backup(&profile, path, b"old", false).unwrap();
    let latest = backup(&profile, path, b"last", false).unwrap();
    backup(&profile, "/www/catalog.php~copy", b"unrelated", false).unwrap();
    backup(&profile, path, b"local", true).unwrap();
    let other = Profile { host: "other.example".into(), ..profile.clone() };
    assert!(JournalHost::from(&other).backups(path).unwrap().is_empty());
    assert!(host.backups("/www/../catalog.php").is_err());
    let rows = host.backups(path).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].text().unwrap(), "last");
    let mut doc = Document::open_remote(app.next_id, &profile.name, path, b"current".to_vec()).unwrap();
    let hash = doc.server_hash;
    app.next_id += 1;
    doc.set_text("unsaved");
    app.remotes[0].store.profiles.push(profile);
    app.docs.push(doc);
    app.active = app.docs.len() - 1;
    let active = app.active;
    app.run(Action::Show(Pane::FileHistory), &ctx);
    wait(&mut h, "версии с сервера", |h| h.query_by_label("Вернуть в редактор").is_some());
    h.get_by_label("Вернуть в редактор").click();
    h.run_steps(3);
    let doc = &mut h.state_mut().docs[active];
    assert_eq!(doc.text(), "last");
    assert_eq!(doc.server_hash, hash);
    assert!(doc.dirty());
    doc.undo();
    assert_eq!(doc.text(), "unsaved");
    std::fs::remove_file(latest).unwrap();
    assert!(rows[0].text().is_err());
    assert_eq!(host.backups(path).unwrap().len(), 1);
    assert_eq!(host.backups(path).unwrap()[0].text().unwrap(), "old");
    h.get_by_label("Обновить").click();
    h.run_steps(3);
    wait(&mut h, "обновлённые версии", |h| h.query_by_label("Вернуть в редактор").is_some());
    h.get_by_label("Вернуть в редактор").click();
    h.run_steps(3);
    assert_eq!(h.state().docs[active].text(), "old");
    let old = crate::remote::backups_dir().unwrap().join("Магазин/www");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("catalog.php~20250101-010203"), b"legacy").unwrap();
    let rows = host.backups(path).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[1].legacy);
    assert_eq!(rows[1].text().unwrap(), "legacy");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&old, old.join("loop")).unwrap();
        assert!(host.backups("/www/loop/catalog.php").is_err());
    }
}

#[test]
#[ignore]
fn ui_database_view_only_browses_without_editing() {
    let path = sandbox("view-only").join("shop.db");
    rusqlite::Connection::open(&path).unwrap().execute_batch(
        "CREATE TABLE goods (id INTEGER PRIMARY KEY, title TEXT);
         INSERT INTO goods (title) VALUES ('Чайник');"
    ).unwrap();
    let mut h = app();
    let state = h.state_mut();
    let mut store = crate::remote::Store::load(stored(state));
    store.replace(vec![crate::db::DbProfile {
        name: "shop".into(),
        kind: crate::db::DbKind::Sqlite,
        file: path.to_string_lossy().into_owned(),
        production: true,
        read_only: true,
        ..Default::default()
    }]).unwrap();
    state.settings.show(&mut state.dock, Pane::Db);
    h.run_steps(3);
    h.get_by_label("Подключить «shop»").click();
    wait(&mut h, "список таблиц", |h| h.query_by_label("goods").is_some());
    h.get_by_label("Поиск по базе");
    assert!(h.query_by_label("Новый запрос").is_none());
    h.get_by_label("goods").click();
    wait(&mut h, "просмотр строк", |h| h.query_by_label_contains("Строк: 1").is_some());
    assert!(h.query_by_label("Выполнить").is_none());
    assert!(h.query_by_label("Добавить строку в таблицу").is_none());
    h.get_by_label("goods").click_secondary();
    h.run_steps(2);
    assert!(h.query_by_label("Импорт CSV в эту таблицу…").is_none());
    h.get_by_label("Структура").click();
    wait(&mut h, "структура таблицы", |h| h.query_by_label("title").is_some());
    assert!(h.query_by_label("+ Столбец").is_none());
    assert!(h.query_by_label("Изменить…").is_none());
}

#[test]
#[ignore]
fn ui_database_prod_requires_confirmation_before_running_sql() {
    let path = sandbox("prod-confirm").join("shop.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE goods (id INTEGER PRIMARY KEY)").unwrap();
    let count = || db.query_row("SELECT COUNT(*) FROM goods", [], |r| r.get::<_, i64>(0)).unwrap();
    let mut h = app();
    let state = h.state_mut();
    let mut store = crate::remote::Store::load(stored(state));
    store.replace(vec![crate::db::DbProfile {
        name: "shop".into(),
        kind: crate::db::DbKind::Sqlite,
        file: path.to_string_lossy().into_owned(),
        production: true,
        ..Default::default()
    }]).unwrap();
    state.settings.show(&mut state.dock, Pane::Db);
    h.run_steps(3);
    h.get_by_label("Подключить «shop»").click();
    wait(&mut h, "список таблиц", |h| h.query_by_label("goods").is_some());
    h.get_by_role(egui::accesskit::Role::MultilineTextInput).click();
    h.run_steps(2);
    h.event(egui::Event::Text("INSERT INTO goods VALUES (123)".into()));
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
    h.run_steps(3);
    h.get_by_label("Выполнить запрос в рабочей базе?");
    assert_eq!(count(), 0);
    h.get_by_label("Отмена").click();
    h.run_steps(3);
    assert_eq!(count(), 0);
    h.get_by_label("Выполнить").click();
    h.run_steps(3);
    h.get_by_label("Выполнить запрос в рабочей базе?");
    let cancel = h.get_by_label("Отмена").rect().center();
    h.get_all_by_label("Выполнить")
        .min_by(|a, b| a.rect().center().distance(cancel).total_cmp(&b.rect().center().distance(cancel)))
        .unwrap()
        .click();
    wait(&mut h, "вставка записи", |_| count() == 1);
}

#[test]
#[ignore]
fn ui_database_editor_runs_current_selection_or_whole_script() {
    let path = sandbox("db-editor").join("shop.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE goods(id INTEGER PRIMARY KEY, price INTEGER)")
        .unwrap();
    let total = || {
        db.query_row("SELECT COALESCE(SUM(price),0) FROM goods", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    let mut h = app();
    let state = h.state_mut();
    let mut store = crate::remote::Store::load(stored(state));
    store
        .replace(vec![crate::db::DbProfile {
            name: "shop".into(),
            kind: crate::db::DbKind::Sqlite,
            file: path.to_string_lossy().into_owned(),
            ..Default::default()
        }])
        .unwrap();
    state.settings.show(&mut state.dock, Pane::Db);
    h.run_steps(3);
    h.get_by_label("Подключить «shop»").click();
    wait(&mut h, "список таблиц", |h| {
        h.query_by_label("goods").is_some()
    });
    let replace = |h: &mut Editor<'_>, sql: &str| {
        h.get_by_role(egui::accesskit::Role::MultilineTextInput)
            .click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(sql.into()));
        h.run_steps(2);
    };
    replace(
        &mut h,
        "INSERT INTO goods(price) VALUES(1);\nINSERT INTO goods(price) VALUES(10);",
    );
    h.get_by_label("Текущий запрос").click();
    wait(&mut h, "запрос под курсором", |_| {
        total() == 10
    });
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
    wait(&mut h, "весь скрипт", |_| total() == 21);
    h.run_steps(3);
    replace(
        &mut h,
        "INSERT INTO goods(price) VALUES(100);\nINSERT INTO goods(price) VALUES(2);",
    );
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Home);
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
    wait(&mut h, "выделение", |_| total() == 23);
    h.run_steps(3);
    replace(&mut h, "insert into goods(price) values(:price)");
    h.get_by_label("Формат").click();
    h.run_steps(2);
    assert!(
        h.get_by_role(egui::accesskit::Role::MultilineTextInput)
            .value()
            .unwrap()
            .starts_with("INSERT")
    );
    h.get_by_label("Выполнить").click();
    h.run_steps(3);
    h.get_by_label("Параметры запроса");
    h.get_by_label(":price");
    h.get_by_label("Отмена").click();
    h.run_steps(3);
    assert_eq!(total(), 23);
    replace(&mut h, "SELECT * FROM goods ORDER BY pr");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Space);
    wait(&mut h, "имя столбца", |h| {
        h.query_by_label("price").is_some()
    });
    h.get_by_label("price").click();
    h.run_steps(2);
    assert!(
        h.get_by_role(egui::accesskit::Role::MultilineTextInput)
            .value()
            .unwrap()
            .ends_with("price")
    );
}

#[test]
#[ignore]
fn ui_database_editor_stops_and_resumes() {
    let path = sandbox("db-cancel").join("shop.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE goods(id INTEGER PRIMARY KEY)")
        .unwrap();
    let mut h = app();
    let state = h.state_mut();
    let mut store = crate::remote::Store::load(stored(state));
    store
        .replace(vec![crate::db::DbProfile {
            name: "shop".into(),
            kind: crate::db::DbKind::Sqlite,
            file: path.to_string_lossy().into_owned(),
            ..Default::default()
        }])
        .unwrap();
    state.settings.show(&mut state.dock, Pane::Db);
    h.run_steps(3);
    h.get_by_label("Подключить «shop»").click();
    wait(&mut h, "список таблиц", |h| {
        h.query_by_label("goods").is_some()
    });
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    h.run_steps(2);
    h.event(egui::Event::Text("WITH RECURSIVE seq(n) AS (SELECT 0 UNION ALL SELECT n+1 FROM seq WHERE n<100000000) SELECT sum(n) FROM seq".into()));
    h.run_steps(2);
    h.get_by_label("Выполнить").click();
    wait(&mut h, "запуск", |h| {
        h.query_by_label("Остановить").is_some()
    });
    h.get_by_label("Остановить").click();
    wait(&mut h, "остановка", |h| {
        h.query_by_label("Выполнить").is_some()
    });
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("INSERT INTO goods VALUES (:id)".into()));
    h.run_steps(2);
    h.get_by_label("Выполнить").click();
    h.run_steps(3);
    let row = h.get_by_label(":id").rect().center();
    h.get_all_by_role(egui::accesskit::Role::TextInput)
        .min_by(|a, b| {
            a.rect()
                .center()
                .distance(row)
                .total_cmp(&b.rect().center().distance(row))
        })
        .unwrap()
        .click();
    h.run_steps(2);
    h.event(egui::Event::Text("42".into()));
    h.run_steps(2);
    let cancel = h.get_by_label("Отмена").rect().center();
    h.get_all_by_label("Выполнить")
        .min_by(|a, b| {
            a.rect()
                .center()
                .distance(cancel)
                .total_cmp(&b.rect().center().distance(cancel))
        })
        .unwrap()
        .click();
    wait(&mut h, "вставка значения", |_| {
        db.query_row("SELECT id FROM goods", [], |r| r.get::<_, i64>(0))
            .ok()
            == Some(42)
    });
}

#[test]
#[ignore]
fn ui_database_pages_keep_view_only_and_reset_position() {
    let path = sandbox("db-pages").join("pages.db");
    rusqlite::Connection::open(&path).unwrap().execute_batch(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, title TEXT);
         WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<103)
         INSERT INTO items SELECT n, 'Чай' FROM seq;"
    ).unwrap();
    let mut h = app();
    let state = h.state_mut();
    let mut store = crate::remote::Store::load(stored(state));
    store.replace(vec![crate::db::DbProfile {
        name: "pages".into(),
        kind: crate::db::DbKind::Sqlite,
        file: path.to_string_lossy().into_owned(),
        read_only: true,
        ..Default::default()
    }]).unwrap();
    state.settings.show(&mut state.dock, Pane::Db);
    h.run_steps(3);
    h.get_by_label("Подключить «pages»").click();
    wait(&mut h, "список таблиц", |h| h.query_by_label("items").is_some());
    h.get_by_label("items").click();
    wait(&mut h, "первая страница", |h| h.query_by_label("1–100").is_some());
    h.run_steps(3);
    h.get_by_label("Далее").click();
    wait(&mut h, "последняя страница", |h| h.query_by_label("101–103").is_some());
    h.run_steps(3);
    h.get_by_label("Сбросить").click();
    wait(&mut h, "сброс страницы", |h| h.query_by_label("1–100").is_some());
    assert!(h.query_by_label("Добавить строку в таблицу").is_none());
}

#[test]
#[ignore]
fn ui_database_compares_tables_across_view_only_profiles() {
    let home = sandbox("compare-structures");
    let mut h = app();
    let state = h.state_mut();
    let mut store = crate::remote::Store::load(stored(state));
    let mut profiles = Vec::new();
    for (name, fields) in [("Alpha", "id INTEGER"), ("Beta", "id INTEGER, note TEXT")] {
        let path = home.join(format!("{name}.db"));
        rusqlite::Connection::open(&path).unwrap()
            .execute_batch(&format!("CREATE TABLE orders ({fields})")).unwrap();
        profiles.push(crate::db::DbProfile {
            name: name.into(), kind: crate::db::DbKind::Sqlite,
            file: path.to_string_lossy().into_owned(), read_only: true, ..Default::default()
        });
    }
    store.replace(profiles).unwrap();
    state.settings.show(&mut state.dock, Pane::Db);
    h.run_steps(3);
    for name in ["Alpha", "Beta"] {
        h.get_by_label(name).click();
        h.run_steps(2);
        h.get_by_label(&format!("Подключить «{name}»")).click();
        wait(&mut h, "orders", |h| h.query_by_label("orders").is_some());
        h.run_steps(3);
        h.get_by_label("orders").click_secondary();
        h.run_steps(3);
        h.get_by_label("Экспорт данных в SQL…");
        if name == "Alpha" {
            h.get_by_label("Запомнить структуру").click();
            wait(&mut h, "снимок структуры", |h| h.query_by_label_contains("Структура сохранена").is_some());
            h.get_by_label("Отключиться").click();
            wait(&mut h, "выбор профиля", |h| h.query_by_label("Beta").is_some());
        } else {
            h.get_by_label("Сравнить структуру…").click();
            wait(&mut h, "сравнение", |h| h.query_by_label("Сравнение структуры").is_some());
            h.run_steps(4);
            h.set_size(egui::vec2(480.0, 320.0));
            h.run_steps(5);
            h.get_by_label("Alpha / main.orders");
            h.get_by_label("Beta / main.orders");
            for label in ["Левая таблица…", "Правая таблица…"] {
                let rect = h.get_by_label(label).rect();
                assert!(rect.left() >= 0.0 && rect.right() <= 480.0 && rect.bottom() <= 320.0);
            }
            h.get_by_label("note");
            h.get_by_label("TEXT");
            h.key_press(egui::Key::Escape);
            h.run_steps(3);
            assert!(h.query_by_label("Сравнение структуры").is_none());
            h.get_all_by_label("Ещё").find(|node| node.rect().top() < 32.0).unwrap().click();
            h.run_steps(3);
            h.get(egui_kittest::kittest::by().role(egui::accesskit::Role::Button).label("Подключения"));
            h.get_by_label("Плагины");
            h.get_by_label("Справка");
        }
    }
}

#[test]
#[ignore]
fn ui_reopen_skips_missing_files_and_restores_only_compatible_views() {
    let home = sandbox("reopen");
    let mut h = app();
    let file = home.join("a.rs");
    let missing = home.join("b.rs");
    std::fs::write(&file, "fn test() {\n    work();\n}\nend").unwrap();
    std::fs::write(&missing, "b").unwrap();
    {
        let state = h.state_mut();
        state.open_path(&file, 0.0);
        let doc = &mut state.docs[state.active];
        doc.toggle_pin();
        doc.toggle_mark_at(3);
        assert!(doc.toggle_fold(0));
        doc.select(26,29);
        state.remove_doc(state.active);
        state.open_path(&missing, 0.0);
        state.remove_doc(state.active);
    }
    std::fs::remove_file(&missing).unwrap();
    h.run_steps(3);
    let reopen = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    h.key_press_modifiers(reopen, egui::Key::T);
    h.run_steps(4);
    {
        let state = h.state_mut();
        let doc = &state.docs[state.active];
        assert!(doc.pinned && doc.is_folded(0) && doc.has_mark(3));
        assert_eq!(doc.selected_text(), "end");
        state.remove_doc(state.active);
    }
    std::fs::write(&file, "fn next() {\n    work();\n}\nend").unwrap();
    h.run_steps(2);
    h.key_press_modifiers(reopen, egui::Key::T);
    h.run_steps(4);
    let state = h.state();
    let doc = &state.docs[state.active];
    assert!(doc.pinned && !doc.is_folded(0) && !doc.has_mark(3));
    assert_eq!(doc.cursor_line_col(), (1, 1));
}

#[test]
#[ignore]
fn ui_plugin_source_navigation_rechecks_project_and_path() {
    let home = sandbox("source-navigation");
    let root = home.join("theme");
    let other = home.join("other");
    for folder in [&root, &other] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("page.php"), "<?php\nget_header();\n").unwrap();
    }
    let mut harness = app();
    let jump = || Action::OpenSource(root.clone(), "page.php".into(), 2);
    harness.state_mut().project.set_root(other);
    harness.state_mut().queued.push(jump());
    harness.run_steps(3);
    assert!(harness.state().docs.iter().all(|doc| doc.path.is_none()));
    harness.state_mut().project.set_root(root.clone());
    harness.state_mut().queued.push(Action::OpenSource(
        root.clone(),
        "../other/page.php".into(),
        2,
    ));
    harness.run_steps(3);
    assert!(harness.state().docs.iter().all(|doc| doc.path.is_none()));
    harness.state_mut().queued.push(jump());
    harness.run_steps(3);
    let state = harness.state();
    let doc = &state.docs[state.active];
    assert_eq!(doc.path.as_ref().unwrap().canonicalize().unwrap(), root.join("page.php").canonicalize().unwrap());
    assert_eq!(doc.cursor_line_col(), (2, 1));
    assert!(!doc.dirty());
}

#[test]
#[ignore]
fn ui_conflict_keeps_my_edits_when_taking_the_server_file() {
    let _home = sandbox("conflict-take");
    let mut h = app();
    let ctx = h.state().ctx.clone();
    let app = h.state_mut();
    let id = app.next_id;
    app.next_id += 1;
    let mut doc = Document::open_remote(id, "site", "/test.php", b"base".to_vec()).unwrap();
    doc.set_text("mine");
    let event = PanelEvent::Conflict {
        doc: (id, doc.version),
        profile: "site".into(),
        path: "/test.php".into(),
        server: b"theirs".to_vec(),
    };
    app.docs.push(doc);
    app.remote_events(&ctx, 0, vec![event]);
    h.run_steps(4);
    h.get_by_label("Сохранить копию…");
    h.get_by_label("Взять с сервера").click();
    h.run_steps(4);
    let app = h.state_mut();
    let server = &app.docs[app.active];
    assert_eq!(server.remote, Some(("site".into(), "/test.php".into())));
    assert_eq!(server.text(), "theirs");
    assert!(!server.dirty());
    assert_eq!(server.server_hash, Some(crate::text::document::content_hash(b"theirs")));
    let mine = app.docs.iter_mut().find(|d| d.id == id).unwrap();
    assert!(mine.dirty() && mine.is_new() && mine.server_hash.is_none());
    assert_eq!(mine.text(), "mine");
    mine.undo();
    assert_eq!(mine.text(), "base");
}

#[test]
#[ignore]
fn ui_navigation_opens_without_a_server(){
    sandbox("navigation");
    let mut h=app();
    let ctx=h.state().ctx.clone();
    h.state_mut().run(Action::Navigate(String::new(),false),&ctx);
    h.run_steps(5);
    h.get_by_label("Навигация");
    assert!(dock::has(&h.state().dock,Pane::Navigation));
}

#[test]
#[ignore]
fn ui_switch_layout_keeps_documents_and_tools() {
    sandbox("switch-layout");
    let mut h = app();
    let state = h.state_mut();
    assert_eq!(state.settings.layout, dock::Preset::Focus);
    state.new_doc();
    state.new_doc();
    h.run_steps(4);
    let state = h.state_mut();
    let first = Pane::Doc(state.docs[0].id);
    let next = Pane::Doc(state.docs[1].id);
    let pos = state.dock.find_tab(&first).unwrap().node;
    dock::hide(&mut state.dock, next);
    state.dock.main_surface_mut().split_below(pos, 0.5, vec![next]);
    state.settings.show(&mut state.dock, Pane::Settings);
    h.run_steps(4);
    h.get_by_label("Вкладки и сеанс").click();
    h.run_steps(4);
    for (name, preset) in [
        ("Холст", dock::Preset::Canvas),
        ("Сервер", dock::Preset::Server),
        ("Фокус", dock::Preset::Focus),
        ("Фокус", dock::Preset::Focus),
    ] {
        h.get_by_label(name).click();
        h.run_steps(5);
        let state = h.state();
        assert_eq!(state.settings.layout, preset);
        let dock = &state.dock;
        let rect = |pane| dock.main_surface()[dock.find_tab(&pane).unwrap().node].rect().unwrap();
        assert_ne!(rect(first), rect(next));
        assert_eq!(rect(first).left(), rect(next).left());
        assert_eq!(rect(first).right(), rect(next).right());
        let hosts = rect(Pane::Hosts);
        let term = rect(Pane::Console);
        match preset {
            dock::Preset::Focus => assert!(hosts.left() > rect(first).right() && hosts.left() == term.left()),
            dock::Preset::Canvas => assert!(hosts.right() < rect(first).left() && term.left() == rect(first).left()),
            dock::Preset::Server => assert!(hosts.left() > rect(first).right() && term.width() > rect(first).width()),
        }
    }
}

#[test]
#[ignore]
fn ui_minimap_keeps_the_grab_point_and_selection() {
    sandbox("minimap");
    let mut h = app();
    let state = h.state_mut();
    state.new_doc();
    let doc = &mut state.docs[state.active];
    let id = crate::text::editor::editor_id(doc.id).with("minimap");
    h.run_steps(4);
    assert!(h.ctx.read_response(id).is_none());
    let doc = &mut h.state_mut().docs[0];
    doc.set_text(&"const greeting = 'Привет';\n".repeat(300));
    doc.select(0, 5);
    h.run_steps(5);
    let map = h.ctx.read_response(id).unwrap().rect;
    let pointer = |h: &mut Editor<'_>, pos, pressed| {
        h.event(egui::Event::PointerMoved(pos));
        if let Some(pressed) = pressed {
            h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.run_steps(2);
    };
    let start = map.center();
    pointer(&mut h, start, None);
    pointer(&mut h, start, Some(true));
    pointer(&mut h, start, Some(false));
    let offset = h.state().docs[0].scroll_y;
    assert!(offset > 1000.0);
    let grab = start - egui::vec2(0.0, 20.0);
    pointer(&mut h, grab, None);
    pointer(&mut h, grab, Some(true));
    pointer(&mut h, grab, Some(false));
    assert_eq!(h.state().docs[0].scroll_y, offset);
    pointer(&mut h, grab, Some(true));
    let end = grab + egui::vec2(0.0, 8.0);
    pointer(&mut h, end, None);
    pointer(&mut h, end, Some(false));
    let moved = h.state().docs[0].scroll_y - offset;
    assert!(moved > 0.0 && moved < 150.0);
    pointer(&mut h, map.center_bottom(), None);
    pointer(&mut h, map.center_bottom() - egui::vec2(0.0, 1.0), Some(true));
    pointer(&mut h, map.center_bottom() - egui::vec2(0.0, 1.0), Some(false));
    assert!(h.state().docs[0].scroll_y > offset * 1.8);
    assert_eq!(h.state().docs[0].sel, (0, 5));
    let state = h.state_mut();
    state.settings.show(&mut state.dock, Pane::Settings);
    h.run_steps(4);
    h.get_by_label("Редактор").click();
    h.run_steps(4);
    h.get_by_label("Мини-карта кода").click();
    h.run_steps(4);
    assert!(!h.state().settings.edit.minimap);
}

#[test]
#[ignore]
fn ui_large_file_async_open_save_and_edit() {
    let home = sandbox("large-open");
    let path = home.join("offers.xml");
    let text = "<offer>массив</offer>\n".repeat(90000);
    std::fs::write(&path, &text).unwrap();
    let mut h = app();
    h.state_mut().open_interactive(&path, 1.0);
    h.state_mut().open_interactive(&path, 1.0);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !h.state().docs.iter().any(|d| d.path.as_ref() == Some(&path)) {
        assert!(std::time::Instant::now() < until);
        h.run_steps(2);
    }
    let app = h.state_mut();
    let index = app.active;
    assert_eq!(app.docs.iter().filter(|d| d.path.as_ref() == Some(&path)).count(), 1);
    app.docs[index].insert_text("A");
    assert!(!app.save(index, 2.0));
    app.docs[index].insert_text("B");
    while !h.state().file_jobs.has_notice(h.state().docs[index].id) {
        assert!(std::time::Instant::now() < until);
        h.run_steps(2);
    }
    h.run_steps(3);
    assert!(h.state().docs[index].dirty());
    assert!(std::fs::read_to_string(path).unwrap().starts_with("A<offer>"));
    assert!(h.state().docs[index].text().starts_with("AB<offer>"));
}

#[test]
#[ignore]
fn ui_network_access_dock_and_domain_prompt() {
    use crate::plugins::gate::{Gate, Question, Verdict};
    sandbox("network");
    let mut h = app();
    let ctx = h.state().ctx.clone();
    h.state_mut().run(Action::Show(Pane::PluginAccess), &ctx);
    h.run_steps(6);
    h.get_by_label("Сетевой доступ");
    for (select, button, expected) in [
        ("До закрытия приложения", "Разрешить на сеанс", Verdict::Session),
        ("", "Разрешить один раз", Verdict::Allow),
        ("Всегда", "Разрешить всегда", Verdict::Always),
        ("", "Запретить адрес", Verdict::Block),
        ("", "Отмена", Verdict::Deny),
    ] {
        let (gate, asks) = Gate::new();
        let waiting = std::thread::spawn(move || {
            gate.ask("Demo", Question::Domain("sample.example".into()), None)
        });
        let ask = asks.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        h.state_mut().plugin_ask = Some(ask);
        h.run_steps(4);
        h.get_by_label("sample.example");
        if !select.is_empty() {
            h.get_by_label(select).click();
            h.run_steps(4);
        }
        h.get_by_label(button).click();
        h.run_steps(3);
        assert!(h.state().plugin_ask.is_none());
        assert_eq!(waiting.join().unwrap(), expected);
    }
}

#[test]
#[ignore]
fn ui_log_drag_tracks_pointer_and_tail_in_each_frame() {
    sandbox("logdrag");
    let mut h = app();
    dock::show(&mut h.state_mut().dock, Pane::Log, dock::Preset::Canvas);
    h.state_mut().log = (0..400)
        .map(|i| (format!("10:00:00  line {i:03}"), crate::system::trace::Kind::Info))
        .collect();
    h.run_steps(4);
    let bounds = |h: &Editor<'_>| {
        let dock = &h.state().dock;
        dock.main_surface()[dock.find_tab(&Pane::Log).unwrap().node].rect().unwrap()
    };
    let tail = |h: &Editor<'_>| h.get_by_label_contains("line 399").rect().bottom();
    let bottom = tail(&h);
    let rect = bounds(&h);
    let press = egui::pos2(rect.center().x, rect.top() - 2.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
    };
    h.hover_at(press);
    h.step();
    h.event(button(press, true));
    h.step();
    for delta in [-100., -215., -15., -172., -54.] {
        h.hover_at(press + egui::vec2(0., delta));
        h.step();
        assert!((bounds(&h).top() - rect.top() - delta).abs() <= 1., "{delta} {:?}", bounds(&h));
        assert!((tail(&h) - bottom).abs() <= 1., "{delta} {} vs {bottom}", tail(&h));
    }
    let end = press - egui::vec2(0., 130.);
    h.event(button(end, false));
    for _ in 0..3 {
        h.step();
        assert!((bounds(&h).top() - rect.top() + 130.).abs() <= 1.);
        assert!((tail(&h) - bottom).abs() <= 1.);
    }

    let view = bounds(&h);
    h.hover_at(view.center());
    h.step();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0., 8.),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    h.run_steps(25);
    let scrolled = tail(&h);
    assert!(scrolled > bottom + 30.);
    let press = view.center_top() - egui::vec2(0., 4.);
    h.hover_at(press);
    h.step();
    h.event(button(press, true));
    h.step();
    let pos = press + egui::vec2(0., 80.);
    h.hover_at(pos);
    h.step();
    assert!((tail(&h) - scrolled - 80.).abs() <= 1.);
    h.event(button(pos, false));
    h.run_steps(2);
    let rect = bounds(&h);
    let grip = rect.left_center() - egui::vec2(4., 0.);
    h.hover_at(grip);
    h.step();
    h.event(button(grip, true));
    h.step();
    for dx in [-65., 55., -186., -70.] {
        h.hover_at(grip + egui::vec2(dx, 0.));
        h.step();
        assert!((bounds(&h).left() - rect.left() - dx).abs() <= 1.);
    }
    h.event(button(grip - egui::vec2(70., 0.), false));
    h.run_steps(2);
    assert!((bounds(&h).left() - rect.left() + 70.).abs() <= 1.);
}

#[test]
#[ignore]
fn ui_search_transparency_setting() {
    sandbox("search_transparency");
    let mut harness = app();
    let state = harness.state_mut();
    state.settings.show(&mut state.dock, Pane::Settings);
    harness.run_steps(3);
    let role = egui::accesskit::Role::TextInput;
    harness.get_all_by_role(role).min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().click();
    harness.run_steps(2);
    harness.get_all_by_role(role).min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).unwrap().type_text("прозрачность");
    harness.run_steps(4);
    harness.get_by_label_contains("Прозрачность окна поиска");
    for (before, input, alpha) in [("72.5", "50", 128), ("50", "0", 255), ("0", "72,5", 70), ("72.5", "100", 26)] {
        harness.get_all_by_role(role).find(|n| n.value().as_deref() == Some(before)).unwrap().click();
        harness.run_steps(2);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run_steps(2);
        harness.event(egui::Event::Paste(input.into()));
        harness.run_steps(2);
        harness.key_press(egui::Key::Enter);
        harness.run_steps(3);
        let transparency = harness.state().settings.search_transparency;
        assert_eq!(FindWindow::window_alpha(false, transparency), alpha);
        assert_eq!(FindWindow::window_alpha(true, transparency), 255);
    }
}

#[test]
#[ignore]
fn ui_snippets_tab_in_editor_and_dock() {
    let home = sandbox("snippets");
    let file = home.join("header.twig");
    std::fs::write(&file, "").unwrap();
    let mut h = app();
    h.state_mut().open_path(&file, 0.0);
    h.run_steps(4);
    let i = h.state().active;
    let ctx = h.state().ctx.clone();
    h.state_mut().run(Action::Show(Pane::Snippets), &ctx);
    h.run_steps(3);
    h.get_by_label("Поиск сниппетов");
    let id = editor::editor_id(h.state().docs[i].id);
    ctx.memory_mut(|m| m.request_focus(id));
    h.run_steps(2);
    h.event(egui::Event::Text("ocif".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().docs[i].selected_text(), "telephone");
    h.event(egui::Event::Text("phone".into()));
    h.run_steps(2);
    assert_eq!(h.state().docs[i].text().matches("phone").count(), 2);
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert_eq!(h.state().docs[i].selected_text(), "text_contact");
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    h.run_steps(2);
    assert_eq!(h.state().docs[i].selected_text(), "phone");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    h.get_by_label("Поиск сниппетов");
    h.get_by_label("Вставить в редактор").click();
    h.run_steps(4);
    assert_eq!(h.state().docs[i].selected_text(), "telephone");
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert_eq!(h.state().docs[i].selected_text(), "text_contact");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "");
}

#[test]
#[ignore]
fn live_open_uploaded_files_in_remote_tabs() {
    use crate::remote::{Profile, Protocol};
    let home = sandbox("uploaded-files");
    let mut h = app();
    let ctx = h.state().ctx.clone();
    let panel = &mut h.state_mut().remotes[0];
    panel.store.profiles.push(Profile {
        protocol: Protocol::Ftp,
        host: "127.0.0.1".into(),
        port: std::env::var("TROR_TEST_UPLOAD_PORT").unwrap().parse().unwrap(),
        user: "jozef".into(),
        password: "secret".into(),
        ..Profile::new("upload".into())
    });
    panel.connect_named(&ctx, "upload");
    wait(&mut h, "подключение FTP", |h| h.state().remotes[0].connected());
    let style = format!("tror-{}-style.css", std::process::id());
    let twig = format!("tror-{}-шаблон.twig", std::process::id());
    let first = home.join(&style);
    let second = home.join(&twig);
    std::fs::write(&first, "body {}").unwrap();
    std::fs::write(&second, "{{ text }}").unwrap();
    h.state_mut().remotes[0].upload_local_to(vec![first.clone(), second.clone()], "/www");
    wait(&mut h, "завершение загрузки", |h| h.query_by_label("Открыть").is_some());
    h.run_steps(3);
    std::fs::remove_file(first).unwrap();
    std::fs::remove_file(second).unwrap();
    h.get_by_label("Открыть").click();
    wait(&mut h, "две удалённые вкладки", |h| h.state().docs.iter().filter(|d| d.remote.is_some()).count() == 2);
    for (name, body) in [(style, "body {}"), (twig, "{{ text }}")] {
        let path = format!("/www/{name}");
        let doc = h.state().docs.iter().find(|d| {
            d.remote.as_ref().is_some_and(|(host, p)| host == "upload" && p == &path)
        }).unwrap();
        assert_eq!(doc.text(), body);
    }
}
