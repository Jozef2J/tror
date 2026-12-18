use super::*;

impl Match {
    fn label(self) -> &'static str {
        match self {
            Self::Contains => tr!("Содержит"),
            Self::Equal => tr!("Равно"),
            Self::Null => "NULL",
            Self::Empty => tr!("Пустая строка"),
        }
    }
}

impl Page {
    fn controls(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        columns: &[String],
        count: usize,
    ) -> Option<Browse> {
        let mut next = None;
        let width = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 5.0);
            let column = egui::ComboBox::from_id_salt("db_column")
                .width((width * 0.2).clamp(85.0, 155.0))
                .selected_text(&self.draft.column)
                .truncate()
                .show_ui(ui, |ui| {
                    for col in columns {
                        ui.selectable_value(&mut self.draft.column, col.clone(), col);
                    }
                });
            egui::ComboBox::from_id_salt("db_match")
                .width(130.0)
                .selected_text(self.draft.op.label())
                .show_ui(ui, |ui| {
                    for op in [Match::Contains, Match::Equal, Match::Null, Match::Empty] {
                        ui.selectable_value(&mut self.draft.op, op, op.label());
                    }
                });
            let input = ui
                .add_enabled(
                    matches!(self.draft.op, Match::Contains | Match::Equal),
                    TextEdit::singleline(&mut self.draft.text)
                        .desired_width((width - 716.0).clamp(98.0, 500.0))
                        .hint_text(tr!("Значение")),
                )
                .labelled_by(column.response.id);
            if ui
                .add(crate::widgets::primary(tr!("Найти"), pal))
                .lit(ui)
                .clicked()
                || input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
            {
                next = Some(Browse {
                    offset: 0,
                    filter: self.draft.clone(),
                    order: self.spec.order.clone(),
                });
            }
            if ui.button(tr!("Сбросить")).clicked() {
                next = Some(Browse::default());
            }
            let start = self.spec.offset;
            ui.label(
                RichText::new(if count == 0 {
                    "0".into()
                } else {
                    format!("{}–{}", start + 1, start + count)
                })
                .color(pal.subtext),
            );
            if ui
                .add_enabled(start > 0, egui::Button::new(tr!("Назад")))
                .clicked()
            {
                next = Some(Browse {
                    offset: start.saturating_sub(PAGE_SIZE),
                    ..self.spec.clone()
                });
            }
            if ui
                .add_enabled(self.more, egui::Button::new(tr!("Далее")))
                .clicked()
            {
                next = Some(Browse {
                    offset: start + PAGE_SIZE,
                    ..self.spec.clone()
                });
            }
        });
        next
    }
}

impl Field {
    fn validate(&mut self) {
        self.problem = if self.json {
            serde_json::from_str::<serde::de::IgnoredAny>(&self.text)
                .err()
                .map(|e| tf!("Ошибка JSON: {e}", "JSON error: {e}"))
        } else {
            None
        };
    }

    fn hex(bytes: &str, start: usize) -> String {
        bytes
            .as_bytes()
            .chunks(16)
            .enumerate()
            .map(|(i, line)| {
                let data = line
                    .chunks(2)
                    .map(|v| String::from_utf8_lossy(v).to_ascii_uppercase())
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("{:08X}   {data}", start + i * 8)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl DbPanel {
    pub(in crate::db) fn page_bar(&mut self, ui: &mut Ui, pal: &Palette) {
        let enabled = !self.busy && self.edits.count() == 0 && self.edits.editing.is_none();
        let (Some(table), Some(source)) = (&mut self.result, &self.source) else {
            return;
        };
        let Some(page) = &mut table.page else { return };
        let count = table.rows.len();
        let action = ui
            .add_enabled_ui(enabled, |ui| page.controls(ui, pal, &table.columns, count))
            .inner;
        if let Some(spec) = action {
            self.send(Cmd::Page(source.clone(), spec));
        }
    }

    pub(in crate::db) fn open_field(&mut self, cell: (usize, usize), start: usize) {
        let (r, c) = cell;
        let (Some(table), Some(source)) = (&self.result, &self.source) else {
            return;
        };
        let added = r >= table.rows.len();
        let key = table.key_values(&self.keys, r);
        let binary = table.binary(r, c);
        let writable = self.editable() && (added || key.is_some()) && !binary;
        let json = table.types.get(c) == Some(&FieldType::Json);
        if let Some(&preview) = table.previews.get(&cell)
            && !self.edits.originals.contains_key(&cell)
        {
            self.send(Cmd::Field(Box::new(FieldRequest {
                cell,
                source: source.clone(),
                column: table.columns[c].clone(),
                preview,
                start,
                key: key.unwrap_or_default(),
                spec: table.page.as_ref().map(|page| page.spec.clone()),
            })));
            return;
        }
        let current = if added {
            &self.edits.added[r - table.rows.len()][c]
        } else {
            self.edits.cells.get(&cell).unwrap_or(&table.rows[r][c])
        };
        let text = current.clone().unwrap_or_default();
        if writable
            && !json
            && !text.contains(['\n', '\r'])
            && text.len() < SAMPLE
            && !table.previews.contains_key(&cell)
        {
            self.edits.editing = Some((r, c, text));
        } else {
            let mut field = Field {
                cell,
                text,
                original: None,
                binary: None,
                json,
                writable,
                problem: None,
            };
            field.validate();
            self.edits.field = Some(field);
        }
    }

    pub(in crate::db) fn field_loaded(&mut self, request: FieldRequest, value: String) {
        let Some(table) = &self.result else { return };
        let (r, c) = request.cell;
        if self.source.as_ref() != Some(&request.source)
            || table.previews.get(&(r, c)) != Some(&request.preview)
        {
            return;
        }
        let binary = match request.preview {
            Preview::Binary(size) => Some((request.start, size)),
            Preview::Text => None,
        };
        let writable = binary.is_none() && self.editable() && !request.key.is_empty();
        let mut field = Field {
            cell: (r, c),
            text: if binary.is_some() {
                Field::hex(&value, request.start)
            } else {
                value
            },
            original: None,
            binary,
            json: table.types.get(c) == Some(&FieldType::Json),
            writable,
            problem: None,
        };
        if writable {
            field.original = Some(field.text.clone());
        }
        field.validate();
        self.edits.field = Some(field);
    }

    pub(in crate::db) fn field_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(field) = &mut self.edits.field else {
            return;
        };
        let Some(name) = self
            .result
            .as_ref()
            .and_then(|t| t.columns.get(field.cell.1))
        else {
            return;
        };
        let mut close = false;
        let mut save = false;
        let mut page = None;
        let cell = field.cell;
        let modal = dialog("db_field", pal).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 64.0).clamp(205.0, 625.0));
            let caption = ui
                .horizontal(|ui| {
                    let title = ui
                        .add(egui::Label::new(RichText::new(name).strong()).truncate())
                        .on_hover_text(name);
                    if field.json {
                        ui.colored_label(pal.accent, "JSON");
                    }
                    if field.binary.is_some() {
                        ui.colored_label(pal.accent, "BLOB");
                    }
                    title
                })
                .inner;
            ui.add_space(6.0);
            ScrollArea::vertical()
                .id_salt(("field", cell, field.binary))
                .max_height((ctx.content_rect().height() - 205.0).clamp(60.0, 380.0))
                .show(ui, |ui| {
                    if field.writable {
                        if ui
                            .add(
                                TextEdit::multiline(&mut field.text)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(8),
                            )
                            .labelled_by(caption.id)
                            .changed()
                        {
                            field.validate();
                        }
                    } else {
                        ui.add(
                            egui::Label::new(RichText::new(&field.text).monospace())
                                .wrap()
                                .selectable(true),
                        );
                    }
                });
            ui.add_space(8.0);
            if let Some(message) = &field.problem {
                ui.colored_label(pal.warn, message);
            }
            ui.horizontal_wrapped(|ui| {
                if let Some((start, size)) = field.binary {
                    if ui
                        .add_enabled(!self.busy && start > 0, egui::Button::new(tr!("Назад")))
                        .clicked()
                    {
                        page = Some(start.saturating_sub(BLOCK));
                    }
                    if ui
                        .add_enabled(
                            !self.busy && start + BLOCK < size,
                            egui::Button::new(tr!("Далее")),
                        )
                        .clicked()
                    {
                        page = Some(start + BLOCK);
                    }
                }
                if field.writable {
                    if field.json && field.problem.is_none() {
                        ui.colored_label(pal.smart, tr!("JSON корректен"));
                    }
                    close = dialog_button(ui, pal, tr!("Отмена"), false);
                    save = ui
                        .add_enabled_ui(field.problem.is_none(), |ui| {
                            dialog_button(ui, pal, tr!("Готово"), true)
                        })
                        .inner;
                } else {
                    ui.colored_label(pal.subtext, tr!("Только просмотр"));
                    close = dialog_button(ui, pal, tr!("Закрыть"), false);
                }
            });
        });
        if save && let Some(field) = self.edits.field.take() {
            if let Some(old) = field.original {
                self.edits.originals.insert(cell, old);
            }
            self.set_cell(cell.0, cell.1, Some(field.text));
        } else if close || modal.should_close() {
            self.edits.field = None;
        } else if let Some(start) = page {
            self.open_field(cell, start);
        }
    }
}
