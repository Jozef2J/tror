use super::*;

impl DbPanel {
    pub(super) fn search_view(&mut self, ui: &mut Ui, pal: &Palette) {
        use crate::widgets::{FORM_ROW, form_field, form_row, toggle};
        let mut start = false;
        ui.spacing_mut().item_spacing.y = 8.0;
        form_row(ui, pal, tr!("Найти"), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let width = crate::widgets::field_width(ui, 2.0 * 32.0 + 8.0);
            let field = ui.add(
                form_field(&mut self.find.needle, tr!("значение в любом столбце"))
                    .desired_width(width),
            );
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                start = true;
            }
            ui.add_space(6.0);
            toggle(ui, pal, &mut self.find.case, "Aa", tr!("Учитывать регистр"));
            toggle(ui, pal, &mut self.find.exact, "=", tr!("Значение целиком"));
        });
        let what = match self.kind {
            DbKind::Postgres => tr!("Схема"),
            _ => tr!("База"),
        };
        let schemas: Vec<String> = self.schemas.iter().map(|s| s.name.clone()).collect();
        if self.find.schema.is_empty() || !schemas.contains(&self.find.schema) {
            self.find.schema = if schemas.contains(&self.current) {
                self.current.clone()
            } else {
                schemas.first().cloned().unwrap_or_default()
            };
        }
        let tables: Vec<String> = self
            .schemas
            .iter()
            .find(|s| s.name == self.find.schema)
            .and_then(|s| s.tables.clone())
            .unwrap_or_default();
        let mut load = None;
        form_row(ui, pal, what, |ui| {
            egui::ComboBox::from_id_salt("tror_db_find_schema")
                .width(crate::widgets::field_width(ui, 2.0 * 32.0 + 8.0))
                .selected_text(&self.find.schema)
                .show_ui(ui, |ui| {
                    for name in &schemas {
                        if ui
                            .selectable_label(self.find.schema == *name, name)
                            .clicked()
                        {
                            self.find.schema = name.clone();
                            self.find.table = None;
                        }
                    }
                });
        });
        form_row(ui, pal, tr!("Таблица"), |ui| {
            let all = tr!("все таблицы");
            let response = egui::ComboBox::from_id_salt("tror_db_find_table")
                .width(crate::widgets::field_width(ui, 2.0 * 32.0 + 8.0))
                .selected_text(self.find.table.as_deref().unwrap_or(all))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.find.table.is_none(), all)
                        .clicked()
                    {
                        self.find.table = None;
                    }
                    for name in &tables {
                        if ui
                            .selectable_label(self.find.table.as_deref() == Some(name), name)
                            .clicked()
                        {
                            self.find.table = Some(name.clone());
                        }
                    }
                });
            if response.response.clicked() && tables.is_empty() {
                load = Some(self.find.schema.clone());
            }
        });
        if let Some(schema) = load {
            self.send(Cmd::Tables(schema));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let size = egui::vec2(0.0, FORM_ROW);
            if ui
                .add_enabled(
                    !self.find.needle.is_empty() && !self.busy && !self.find.schema.is_empty(),
                    crate::widgets::primary(tr!("Найти"), pal).min_size(size),
                )
                .lit(ui)
                .clicked()
            {
                start = true;
            }
            if self.busy && self.searching {
                ui.spinner();
            }
        });
        if start && !self.busy && !self.find.needle.is_empty() {
            self.found = None;
            self.searching = true;
            self.status = tr!("Поиск…").into();
            self.error = false;
            self.send(Cmd::Search(self.find.clone()));
        }
        let Some((schema, found)) = &self.found else {
            return;
        };
        if found.is_empty() {
            return;
        }
        ui.add_space(4.0);
        ui.separator();
        let mut open = None;
        let row_h = crate::widgets::RESULT_ROW;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .id_salt("tror_db_found")
            .auto_shrink([false, true])
            .show_rows(ui, row_h, found.len(), |ui, rows| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for row in rows {
                    let (table, count, sql) = &found[row];
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_h),
                        Sense::click(),
                    );
                    let rows_label = tf!("строк: {count}", "rows: {count}");
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{table} · {rows_label}"))
                    });
                    let painter = ui.painter_at(rect);
                    if response.hovered() {
                        painter.rect_filled(rect, 4.0, pal.crust);
                    }
                    let placed = painter.text(
                        egui::pos2(rect.left() + 6.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        table,
                        egui::FontId::proportional(12.5),
                        pal.accent,
                    );
                    painter.text(
                        egui::pos2(placed.right() + 12.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        rows_label,
                        egui::FontId::proportional(12.0),
                        pal.subtext,
                    );
                    if response
                        .on_hover_text(tr!("Открыть найденные строки"))
                        .clicked()
                    {
                        open = Some((table.clone(), sql.clone()));
                    }
                }
            });
        if let Some((table, sql)) = open {
            let schema = schema.clone();
            self.searching = false;
            self.mode = Mode::Query;
            self.sql = sql.clone();
            self.current = schema.clone();
            self.run_on(sql, Some(Source { schema, table }));
        }
    }
}

use std::sync::{Arc, atomic::AtomicBool};

pub(super) fn tables(engine: &mut Engine, find: &Find, stop: Option<&AtomicBool>) -> Result<(Hits, usize), String> {
    trace::client(format!("[DB] search in {}", find.schema));
    let kind = engine.kind();
    let tables = match &find.table {
        Some(table) => Ok(vec![table.clone()]),
        None => engine.tables(&find.schema),
    };
    tables.map(|tables| {
        let mut found = Vec::new();
        for table in &tables {
            if stop.is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)) {
                break;
            }
            let full = match kind {
                DbKind::Sqlite => kind.quote(table),
                _ => format!("{}.{}", kind.quote(&find.schema), kind.quote(table)),
            };
            let Ok(columns) = engine.query(&format!("SELECT * FROM {full} LIMIT 0"))
            else {
                continue;
            };
            if columns.columns.is_empty() {
                continue;
            }
            let condition = find.condition(kind, &columns.columns);
            let count = engine
                .query(&format!("SELECT COUNT(*) FROM {full} WHERE {condition}"))
                .ok()
                .and_then(|t| t.rows.first()?.first()?.as_deref()?.parse::<u64>().ok())
                .unwrap_or(0);
            if count > 0 {
                found.push((
                    table.clone(),
                    count,
                    format!("SELECT * FROM {full} WHERE {condition} LIMIT 200"),
                ));
            }
        }
        trace::server(format!(
            "[DB] found in {} of {} tables",
            found.len(),
            tables.len()
        ));
        (found, tables.len())
    })
}

pub(crate) struct SiteRows {
    pub label: String,
    schema: String,
    session: Arc<()>,
    rx: Receiver<Result<Hits, String>>,
    pub hits: Hits,
    pub waiting: bool,
    pub error: String,
}

impl SiteRows {
    pub fn poll(&mut self) {
        if !self.waiting { return }
        match self.rx.try_recv() {
            Ok(Ok(hits)) => self.hits = hits,
            Ok(Err(message)) => self.error = message,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => self.error = tr!("Нет связи").into(),
        }
        self.waiting = false;
    }

}

impl DbPanel {
    pub(crate) fn rows_current(&self, rows: &SiteRows) -> bool {
        Arc::ptr_eq(&self.site_session, &rows.session) && self.site_label().as_ref() == Some(&rows.label)
    }

    pub(crate) fn open_site_rows(&mut self, rows: &SiteRows, index: usize) -> bool {
        if self.busy || self.modal_open() || !self.rows_current(rows) {
            return false;
        }
        let Some((table, _, sql)) = rows.hits.get(index) else { return false };
        self.ensure_tab();
        self.new_query_tab();
        self.mode = Mode::Query;
        self.sql = sql.clone();
        self.run_on(sql.clone(), Some(Source { schema: rows.schema.clone(), table: table.clone() }));
        true
    }

    pub(crate) fn site_label(&self) -> Option<String> {
        self.conn.as_ref()?;
        self.version.as_ref()?;
        let schema = self.site_schema()?;
        Some(format!("{} / {}", self.profile, schema))
    }

    fn site_schema(&self) -> Option<&str> {
        self.schemas.iter().find(|s| s.name == self.current)
            .or_else(|| self.schemas.first()).map(|s| s.name.as_str())
    }

    pub(crate) fn site_search(&mut self, needle: &str, case: bool, stop: Arc<AtomicBool>) -> Option<SiteRows> {
        if self.busy || self.modal_open() { return None }
        let label = self.site_label()?;
        let schema = self.site_schema()?.to_owned();
        let (tx, rx) = channel();
        let find = Find { schema: schema.clone(), needle: needle.to_owned(), case, ..Default::default() };
        self.send(Cmd::Site(find, tx, stop));
        Some(SiteRows {label, schema, session: self.site_session.clone(), rx, hits: Vec::new(), waiting: true, error: String::new()})
    }
}
