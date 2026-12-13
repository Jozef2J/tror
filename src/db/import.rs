use super::*;

const ROWS_PER_INSERT: usize = 200;

pub(super) enum Job {
    Sql(Vec<String>),
    Csv {
        table: String,
        header: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
    },
}

pub(super) struct Import {
    name: String,
    job: Job,
}

pub(super) fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1251.decode(bytes).0.into_owned(),
    }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Import {
    pub(super) fn sql(path: &std::path::Path) -> Result<Self, String> {
        let text = decode(&std::fs::read(path).map_err(|e| e.to_string())?);
        Ok(Self {
            name: file_name(path),
            job: Job::Sql(split_sql(&text)),
        })
    }

    pub(super) fn csv(path: &std::path::Path, table: &str, full: String) -> Result<Self, String> {
        let text = decode(&std::fs::read(path).map_err(|e| e.to_string())?);
        let mut rows = parse_csv(&text);
        if rows.is_empty() {
            return Err(tr!("файл пустой").into());
        }
        let header: Vec<String> = rows
            .remove(0)
            .into_iter()
            .map(|c| c.unwrap_or_default().trim().to_owned())
            .collect();
        if let Some(index) = rows.iter().position(|r| r.len() != header.len()) {
            return Err(tf!(
                "строка {}: полей {}, а в заголовке {}",
                "line {}: {} fields, the header has {}",
                index + 2,
                rows[index].len(),
                header.len()
            ));
        }
        Ok(Self {
            name: format!("{} → {table}", file_name(path)),
            job: Job::Csv {
                table: full,
                header,
                rows,
            },
        })
    }
}

pub(super) fn csv_batches(
    header: &[String],
    columns: &[String],
    rows: &[Vec<Option<String>>],
    kind: DbKind,
    table: &str,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut used = Vec::new();
    let mut names = Vec::new();
    let mut skipped = Vec::new();
    for (index, name) in header.iter().enumerate() {
        match columns
            .iter()
            .find(|c| c.to_lowercase() == name.to_lowercase())
        {
            Some(column) if !names.contains(&column) => {
                used.push(index);
                names.push(column);
            }
            _ => skipped.push(name.clone()),
        }
    }
    if used.is_empty() {
        return Err(tr!("ни один столбец файла не совпал со столбцами таблицы").into());
    }
    let names: Vec<String> = names.iter().map(|n| kind.quote(n)).collect();
    let statements = rows
        .chunks(ROWS_PER_INSERT)
        .map(|chunk| {
            let values: Vec<String> = chunk
                .iter()
                .map(|row| {
                    let cells: Vec<String> = used
                        .iter()
                        .map(|&i| kind.literal(row[i].as_deref()))
                        .collect();
                    format!("({})", cells.join(", "))
                })
                .collect();
            format!(
                "INSERT INTO {table} ({}) VALUES {}",
                names.join(", "),
                values.join(", ")
            )
        })
        .collect();
    Ok((statements, skipped))
}

pub(super) fn run(
    engine: &mut Engine,
    job: Job,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<Event, String> {
    let (statements, skipped, count) = match job {
        Job::Sql(statements) => {
            let count = statements.len();
            (statements, Vec::new(), count)
        }
        Job::Csv {
            table,
            header,
            rows,
        } => {
            let columns = engine
                .query(&format!("SELECT * FROM {table} WHERE 1=0"))?
                .columns;
            let (statements, skipped) =
                csv_batches(&header, &columns, &rows, engine.kind(), &table)?;
            (statements, skipped, rows.len())
        }
    };
    trace::client(format!("[DB] import, statements: {}", statements.len()));
    let affected = engine.import(&statements, progress)?;
    trace::server(format!("[DB] committed, {affected} rows affected"));
    Ok(Event::Imported(count, affected, skipped))
}

fn ddl(statement: &str) -> bool {
    let head = statement
        .trim_start()
        .get(..9)
        .unwrap_or_default()
        .to_ascii_uppercase();
    ["CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME"]
        .iter()
        .any(|w| head.starts_with(w))
}

impl DbPanel {
    pub(super) fn import_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(import) = &self.import else {
            return;
        };
        let mut run = false;
        let mut cancel = false;
        let kind = self.kind;
        let modal = dialog("tror_db_import", pal).show(ctx, |ui| {
            ui.set_width(560.0);
            if let Some(label) = self.production_label() {
                ui.colored_label(pal.warn, label);
            }
            crate::widgets::title(ui, pal, tf!("Импорт: {}", "Import: {}", import.name));
            let note = match &import.job {
                Job::Sql(statements) => tf!(
                    "Запросов: {}. Они выполнятся в одной транзакции: при ошибке ничего не изменится.",
                    "Statements: {}. They run in one transaction: on an error nothing changes.",
                    statements.len()
                ),
                Job::Csv { rows, .. } => tf!(
                    "Строк: {}. Столбцы сопоставляются по именам из первой строки, лишние пропускаются. Всё выполнится в одной транзакции.",
                    "Rows: {}. Columns are matched by the names in the first line, extra ones are skipped. Everything runs in one transaction.",
                    rows.len()
                ),
            };
            ui.label(RichText::new(note).color(pal.subtext).small());
            if let Job::Sql(statements) = &import.job
                && kind == DbKind::MySql
                && statements.iter().any(|s| ddl(s))
            {
                ui.label(
                    RichText::new(tr!("В MySQL команды CREATE, ALTER и DROP применяются сразу и при ошибке не отменяются."))
                        .color(pal.warn)
                        .small(),
                );
            }
            ui.add_space(6.0);
            ScrollArea::vertical().max_height(220.0).show(ui, |ui| match &import.job {
                Job::Sql(statements) => {
                    for statement in statements.iter().take(20) {
                        let short: String = statement.chars().take(300).collect();
                        ui.add(egui::Label::new(RichText::new(short).monospace().size(12.0)).wrap());
                        ui.add_space(3.0);
                    }
                    if statements.len() > 20 {
                        ui.label(
                            RichText::new(tf!("…и ещё {}", "…and {} more", statements.len() - 20)).color(pal.faint),
                        );
                    }
                }
                Job::Csv { header, rows, .. } => {
                    egui::Grid::new("tror_db_import_rows").striped(true).spacing([18.0, 2.0]).show(ui, |ui| {
                        for name in header {
                            ui.label(RichText::new(name).strong().size(12.0));
                        }
                        ui.end_row();
                        for row in rows.iter().take(8) {
                            for cell in row {
                                let text: String = cell.as_deref().unwrap_or("NULL").chars().take(40).collect();
                                ui.label(RichText::new(text).monospace().size(12.0));
                            }
                            ui.end_row();
                        }
                    });
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let empty = match &import.job {
                    Job::Sql(statements) => statements.is_empty(),
                    Job::Csv { rows, .. } => rows.is_empty(),
                };
                if !empty && dialog_button(ui, pal, tr!("Выполнить"), true) {
                    run = true;
                }
                if dialog_button(ui, pal, tr!("Отмена"), false) {
                    cancel = true;
                }
            });
        });
        if run && let Some(import) = self.import.take() {
            self.status = tr!("Идёт импорт…").into();
            self.error = false;
            self.send(Cmd::Import(import.job));
        } else if cancel || modal.should_close() {
            self.import = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_columns_match_by_name_and_rows_are_batched() {
        let header = vec!["ID".to_owned(), "extra".to_owned(), "Name".to_owned()];
        let rows: Vec<Vec<Option<String>>> = (0..450)
            .map(|i| vec![Some(i.to_string()), Some("x".into()), None])
            .collect();
        let columns = vec!["id".to_owned(), "name".to_owned()];
        let (statements, skipped) =
            csv_batches(&header, &columns, &rows, DbKind::Sqlite, "\"t\"").unwrap();
        assert_eq!(statements.len(), 3);
        assert_eq!(skipped, ["extra"]);
        assert!(
            statements[0].starts_with(
                "INSERT INTO \"t\" (\"id\", \"name\") VALUES ('0', NULL), ('1', NULL)"
            )
        );
        assert!(csv_batches(&["zzz".into()], &columns, &rows, DbKind::Sqlite, "t").is_err());
    }

    #[test]
    fn cp1251_files_are_decoded() {
        let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode("id;Имя\n1;Иван\n");
        assert_eq!(decode(&bytes), "id;Имя\n1;Иван\n");
        assert_eq!(decode("\u{feff}ok".as_bytes()), "ok");
    }

    #[test]
    fn csv_file_imports_into_sqlite_in_batches() {
        let dir = std::env::temp_dir().join(format!("tror-csv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("people.csv");
        let mut text = String::from("Name;id;junk\n");
        for i in 0..250 {
            text.push_str(&format!("\"Иван; {i}\";{i};x\n"));
        }
        std::fs::write(&file, encoding_rs::WINDOWS_1251.encode(&text).0).unwrap();
        let profile = DbProfile {
            kind: DbKind::Sqlite,
            file: dir.join("t.db").display().to_string(),
            ..Default::default()
        };
        let (mut engine, _) = open_engine(&profile, String::new(), 0).unwrap();
        engine
            .query("CREATE TABLE people (id INTEGER, name TEXT)")
            .unwrap();
        let import = Import::csv(&file, "people", "\"people\"".into()).unwrap();
        let mut seen = Vec::new();
        let event = run(&mut engine, import.job, &mut |done, total| {
            seen.push((done, total))
        })
        .unwrap();
        assert!(matches!(event, Event::Imported(250, 250, ref skipped) if skipped == &["junk"]));
        assert_eq!(seen.last(), Some(&(2, 2)));
        let check = engine
            .query("SELECT COUNT(*), MAX(name) FROM people")
            .unwrap();
        assert_eq!(check.rows[0][0].as_deref(), Some("250"));
        assert!(check.rows[0][1].as_deref().unwrap().starts_with("Иван; "));
        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn live_mysql_csv_import() {
        let port = std::env::var("TROR_MYSQL_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(3307);
        let profile = DbProfile {
            user: std::env::var("TROR_TEST_DB_USER").unwrap(),
            password: std::env::var("TROR_TEST_DB_PASSWORD").unwrap(),
            ..Default::default()
        };
        let (mut engine, _) = open_engine(&profile, "127.0.0.1".into(), port).unwrap();
        engine
            .query("DROP TABLE IF EXISTS shop.csv_people")
            .unwrap();
        engine
            .query("CREATE TABLE shop.csv_people (id INT PRIMARY KEY, name VARCHAR(40))")
            .unwrap();
        let rows: Vec<Vec<Option<String>>> = (0..450)
            .map(|i| vec![Some(format!("Иван {i}")), Some(i.to_string())])
            .collect();
        let job = Job::Csv {
            table: "`shop`.`csv_people`".into(),
            header: vec!["NAME".into(), "Id".into()],
            rows,
        };
        let event = run(&mut engine, job, &mut |_, _| {}).unwrap();
        assert!(matches!(event, Event::Imported(450, 450, _)));
        let mut broken = vec![vec![Some("a".into()), Some("1".into())]];
        broken.push(vec![Some("b".into()), Some("x".into())]);
        let job = Job::Csv {
            table: "`shop`.`csv_people`".into(),
            header: vec!["name".into(), "id".into()],
            rows: broken,
        };
        assert!(run(&mut engine, job, &mut |_, _| {}).is_err());
        let check = engine
            .query("SELECT COUNT(*) FROM shop.csv_people")
            .unwrap();
        assert_eq!(check.rows[0][0].as_deref(), Some("450"));
        engine.query("DROP TABLE shop.csv_people").unwrap();
    }
}
