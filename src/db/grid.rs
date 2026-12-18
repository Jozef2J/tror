use super::*;

impl Table {
    pub(super) fn key_values(&self, keys: &[String], row: usize) -> Option<Vec<(String, String)>> {
        if keys.is_empty() {
            return None;
        }
        keys.iter()
            .map(|key| {
                let col = self.columns.iter().position(|c| c == key)?;
                if self.previews.contains_key(&(row, col)) {
                    return None;
                }
                let value = self.rows.get(row)?.get(col)?.as_ref()?;
                if value.contains('\0') {
                    return None;
                }
                Some((key.clone(), value.clone()))
            })
            .collect()
    }
}

impl DbPanel {
    pub(super) fn editable(&self) -> bool {
        !self.read_only
            && !self.busy
            && self.source.is_some()
            && !self.keys.is_empty()
            && self
                .result
                .as_ref()
                .is_some_and(|t| !t.columns.is_empty() && !t.truncated)
    }

    pub(super) fn statements(&self) -> Result<Vec<String>, String> {
        let Some(table) = &self.result else {
            return Ok(Vec::new());
        };
        let Some(source) = &self.source else {
            return Ok(Vec::new());
        };
        if !self.editable() {
            return Err(tr!("Нет однозначного ключа строки").into());
        }
        let kind = self.kind;
        let full = source.qualified(kind);
        let condition = |row: usize, cols: Vec<usize>| -> Result<String, String> {
            let keys = table
                .key_values(&self.keys, row)
                .ok_or_else(|| tr!("Нет однозначного ключа строки").to_owned())?;
            let mut terms = keys
                .iter()
                .map(|(k, v)| format!("{} = {}", kind.quote(k), kind.data(Some(v))))
                .collect::<Vec<_>>();
            for col in cols {
                let name = &table.columns[col];
                if self.keys.contains(name) {
                    continue;
                }
                let old = if table.previews.contains_key(&(row, col)) {
                    Some(
                        self.edits
                            .originals
                            .get(&(row, col))
                            .ok_or_else(|| {
                                tr!("Нельзя проверить исходное значение поля").to_owned()
                            })?
                            .as_str(),
                    )
                } else {
                    table.rows[row][col].as_deref()
                };
                terms.push(kind.unchanged(name, old));
            }
            Ok(terms.join(" AND "))
        };
        let checked = |col: usize, value: &Option<String>| -> Result<String, String> {
            if let Some(v) = value {
                if table.types.get(col) == Some(&FieldType::Binary) || v.contains('\0') {
                    return Err(tr!("Двоичные данные в сетке не правятся").into());
                }
                if table.types.get(col) == Some(&FieldType::Json) {
                    serde_json::from_str::<serde::de::IgnoredAny>(v)
                        .map_err(|e| tf!("Ошибка JSON: {e}", "JSON error: {e}"))?;
                }
            }
            Ok(kind.data(value.as_deref()))
        };
        let mut out = Vec::new();
        let mut by_row: BTreeMap<usize, Vec<(usize, &Option<String>)>> = BTreeMap::new();
        for ((row, col), value) in &self.edits.cells {
            if !self.edits.deleted.contains(row) {
                by_row.entry(*row).or_default().push((*col, value));
            }
        }
        for (row, changes) in by_row {
            let set = changes
                .iter()
                .map(|(col, value)| {
                    Ok(format!(
                        "{} = {}",
                        kind.quote(&table.columns[*col]),
                        checked(*col, value)?
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            out.push(format!(
                "UPDATE {full} SET {} WHERE {}",
                set.join(", "),
                condition(row, changes.iter().map(|(col, _)| *col).collect())?
            ));
        }
        for row in &self.edits.deleted {
            out.push(format!(
                "DELETE FROM {full} WHERE {}",
                condition(*row, (0..table.columns.len()).collect())?
            ));
        }
        for added in &self.edits.added {
            let pairs: Vec<(usize, &String)> = added
                .iter()
                .enumerate()
                .filter_map(|(i, v)| v.as_ref().map(|v| (i, v)))
                .collect();
            if pairs.is_empty() {
                out.push(match kind {
                    DbKind::MySql => format!("INSERT INTO {full} () VALUES ()"),
                    _ => format!("INSERT INTO {full} DEFAULT VALUES"),
                });
                continue;
            }
            let columns: Vec<String> = pairs
                .iter()
                .map(|(i, _)| kind.quote(&table.columns[*i]))
                .collect();
            let values = pairs
                .iter()
                .map(|(i, _)| checked(*i, &added[*i]))
                .collect::<Result<Vec<_>, _>>()?;
            out.push(format!(
                "INSERT INTO {full} ({}) VALUES ({})",
                columns.join(", "),
                values.join(", ")
            ));
        }
        Ok(out)
    }

    pub(super) fn grid(&mut self, ui: &mut Ui, pal: &Palette, font: &FontId, font_size: f32) {
        let editable = self.editable();
        let Some(table) = &self.result else {
            return;
        };
        if table.columns.is_empty() {
            return;
        }
        let char_w = ui.fonts_mut(|f| f.glyph_width(font, '0'));
        let row_h = (font_size * 1.7).round();
        let pad = 10.0;
        let widths: Vec<f32> = self.widths.iter().map(|w| w * char_w + pad * 2.0).collect();
        let number_w = 9.0 * char_w + pad;
        let total: f32 = number_w + widths.iter().sum::<f32>();
        let (header, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::hover());
        ui.painter().rect_filled(header, 0.0, pal.crust);
        let clip = ui.painter().with_clip_rect(header);
        let mut sort = None;
        let can_navigate = !self.busy
            && self.edits.count() == 0
            && self.edits.editing.is_none()
            && self.source.is_some();
        let page = table.page.as_deref();
        let mut x = header.left() + number_w - self.scroll_x;
        for (name, w) in table.columns.iter().zip(&widths) {
            let key = self.keys.contains(name);
            if let Some(page) = page {
                let area =
                    egui::Rect::from_min_size(egui::pos2(x, header.top()), egui::vec2(*w, row_h))
                        .intersect(header);
                let order = page
                    .spec
                    .order
                    .as_ref()
                    .filter(|(column, _)| column == name);
                if area.is_positive()
                    && can_navigate
                    && ui
                        .interact(area, ui.scope_id().with(("db_sort", name)), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tr!("Сортировать по столбцу"))
                        .clicked()
                {
                    let mut spec = page.spec.clone();
                    spec.offset = 0;
                    spec.order = Some((name.clone(), order.is_some_and(|(_, desc)| !desc)));
                    sort = Some(spec);
                }
                if let Some((_, desc)) = order {
                    clip.text(
                        egui::pos2(x + w - pad, header.center().y),
                        Align2::RIGHT_CENTER,
                        if *desc { "↓" } else { "↑" },
                        font.clone(),
                        pal.accent,
                    );
                }
            }
            let mut text_x = x + pad;
            if key {
                let cy = header.center().y;
                let stroke = egui::Stroke::new(1.4, pal.accent);
                clip.circle_stroke(egui::pos2(text_x + 3.5, cy), 3.0, stroke);
                clip.line_segment(
                    [egui::pos2(text_x + 6.5, cy), egui::pos2(text_x + 12.0, cy)],
                    stroke,
                );
                clip.line_segment(
                    [
                        egui::pos2(text_x + 10.5, cy),
                        egui::pos2(text_x + 10.5, cy + 3.0),
                    ],
                    stroke,
                );
                text_x += 16.0;
            }
            clip.text(
                egui::pos2(text_x, header.center().y),
                Align2::LEFT_CENTER,
                name.chars()
                    .take(((*w - 2.0 * pad) / char_w) as usize - 4)
                    .collect::<String>(),
                font.clone(),
                if key { pal.accent } else { pal.text },
            );
            x += w;
        }
        let base_rows = table.rows.len();
        let total_rows = base_rows + self.edits.added.len();
        let mut copy = None;
        let mut picked = self.picked;
        let mut start_edit = None;
        let mut set_null = None;
        let mut toggle_delete = None;
        let mut commit = None;
        let mut cancel_edit = false;
        let changed_color = pal.match_bg;
        ui.spacing_mut().item_spacing.y = 0.0;
        let out = ScrollArea::both()
            .id_salt(("tror_db_grid", self.active_tab, self.shown_at.to_bits()))
            .auto_shrink(false)
            .show_rows(ui, row_h, total_rows, |ui, range| {
                for index in range {
                    let added = index >= base_rows;
                    let row_values = if added {
                        &self.edits.added[index - base_rows]
                    } else {
                        &table.rows[index]
                    };
                    let writable =
                        editable && (added || table.key_values(&self.keys, index).is_some());
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(total.max(ui.available_width()), row_h),
                        Sense::click(),
                    );
                    let painter = ui.painter().clone();
                    let deleted = !added && self.edits.deleted.contains(&index);
                    if index % 2 == 1 {
                        painter.rect_filled(rect, 0.0, pal.base);
                    }
                    if added {
                        painter.rect_filled(rect, 0.0, pal.selection.gamma_multiply(0.45));
                    }
                    if response.hovered() {
                        painter.rect_filled(rect, 0.0, pal.current_line);
                    }
                    painter.text(
                        egui::pos2(rect.left() + number_w - pad, rect.center().y),
                        Align2::RIGHT_CENTER,
                        if added {
                            "+".to_owned()
                        } else {
                            (page.map_or(0, |p| p.spec.offset) + index + 1).to_string()
                        },
                        font.clone(),
                        pal.faint,
                    );
                    let pointer = response.interact_pointer_pos().or_else(|| {
                        response
                            .secondary_clicked()
                            .then(|| ui.input(|i| i.pointer.interact_pos()))
                            .flatten()
                    });
                    let mut x = rect.left() + number_w;
                    for (col, w) in widths.iter().enumerate() {
                        let cell = egui::Rect::from_min_size(
                            egui::pos2(x, rect.top()),
                            egui::vec2(*w, row_h),
                        );
                        if let Some(pos) = pointer
                            && cell.contains(pos)
                            && (response.clicked() || response.secondary_clicked())
                        {
                            picked = Some((index, col));
                        }
                        if let Some(pos) = pointer
                            && cell.contains(pos)
                            && response.double_clicked()
                            && !self.busy
                            && self.source.is_some()
                            && !deleted
                        {
                            start_edit = Some((index, col));
                        }
                        let edited = if added {
                            None
                        } else {
                            self.edits.cells.get(&(index, col))
                        };
                        if edited.is_some() {
                            painter.rect_filled(cell.shrink(1.0), 2.0, changed_color);
                        }
                        let value = match edited {
                            Some(v) => v,
                            None => &row_values[col],
                        };
                        let editing_here = self
                            .edits
                            .editing
                            .as_ref()
                            .is_some_and(|(r, c, _)| *r == index && *c == col);
                        if editing_here {
                            let mut child =
                                ui.new_child(egui::UiBuilder::new().max_rect(cell.shrink(2.0)));
                            if let Some((_, _, text)) = &mut self.edits.editing {
                                let field = child.add(
                                    TextEdit::singleline(text)
                                        .font(font.clone())
                                        .desired_width(cell.width() - 6.0)
                                        .margin(egui::Margin::symmetric(4, 2)),
                                );
                                field.request_focus();
                                if child.input(|i| i.key_pressed(Key::Enter)) {
                                    commit = Some((index, col, text.clone()));
                                } else if child.input(|i| i.key_pressed(Key::Escape)) {
                                    cancel_edit = true;
                                } else if field.lost_focus() {
                                    commit = Some((index, col, text.clone()));
                                }
                            }
                        } else {
                            if picked == Some((index, col)) {
                                painter.rect_stroke(
                                    cell.shrink(1.0),
                                    3.0,
                                    Stroke::new(1.0, pal.accent),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let (text, color) = match value {
                                Some(text) if text.is_empty() => ("\"\"", pal.subtext),
                                Some(text)
                                    if !deleted && table.previews.contains_key(&(index, col)) =>
                                {
                                    (text.as_str(), pal.accent)
                                }
                                Some(text) => {
                                    (text.as_str(), if deleted { pal.faint } else { pal.text })
                                }
                                None => (
                                    if self.null.is_empty() {
                                        "NULL"
                                    } else {
                                        self.null.as_str()
                                    },
                                    pal.faint,
                                ),
                            };
                            let shown: String = text
                                .chars()
                                .take(self.widths[col] as usize)
                                .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                                .collect();
                            let galley = painter
                                .with_clip_rect(cell.intersect(painter.clip_rect()))
                                .text(
                                    egui::pos2(x + pad, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    shown,
                                    font.clone(),
                                    color,
                                );
                            if deleted {
                                painter.line_segment(
                                    [galley.left_center(), galley.right_center()],
                                    Stroke::new(1.0, pal.warn),
                                );
                            }
                        }
                        x += w;
                    }
                    response.context_menu(|ui| {
                        if let Some((r, c)) = picked
                            && r == index
                        {
                            if !table.previews.contains_key(&(r, c))
                                && ui.button(tr!("Копировать значение")).clicked()
                            {
                                let value = if added {
                                    self.edits.added[r - base_rows][c].clone()
                                } else {
                                    self.edits
                                        .cells
                                        .get(&(r, c))
                                        .cloned()
                                        .unwrap_or_else(|| table.rows[r][c].clone())
                                };
                                copy = Some(value.unwrap_or_default());
                                ui.close();
                            }
                            if !self.busy && !deleted && self.source.is_some() {
                                let can_edit = writable && !table.binary(r, c);
                                if ui
                                    .button(if can_edit {
                                        tr!("Изменить значение")
                                    } else {
                                        tr!("Открыть значение")
                                    })
                                    .clicked()
                                {
                                    start_edit = Some((r, c));
                                    ui.close();
                                }
                                if can_edit
                                    && (!table.previews.contains_key(&(r, c))
                                        || self.edits.originals.contains_key(&(r, c)))
                                    && ui.button(tr!("Сделать NULL")).clicked()
                                {
                                    set_null = Some((r, c));
                                    ui.close();
                                }
                            }
                        }
                        if !table.previews.keys().any(|(r, _)| *r == index)
                            && ui.button(tr!("Копировать строку")).clicked()
                        {
                            copy = Some(
                                row_values
                                    .iter()
                                    .map(|c| c.as_deref().unwrap_or("NULL"))
                                    .collect::<Vec<_>>()
                                    .join("\t"),
                            );
                            ui.close();
                        }
                        if writable {
                            ui.separator();
                            let label = if added {
                                tr!("Убрать новую строку")
                            } else if deleted {
                                tr!("Не удалять строку")
                            } else {
                                tr!("Удалить строку")
                            };
                            if ui.button(label).clicked() {
                                toggle_delete = Some(index);
                                ui.close();
                            }
                        }
                    });
                }
            });
        self.scroll_x = out.state.clamped_offset().x;
        self.picked = picked;
        if let Some(spec) = sort
            && let Some(source) = &self.source
        {
            self.send(Cmd::Page(source.clone(), spec));
        } else if let Some(cell) = start_edit {
            self.open_field(cell, 0);
        }
        if cancel_edit {
            self.edits.editing = None;
        }
        if let Some((row, col, text)) = commit {
            self.edits.editing = None;
            self.set_cell(row, col, Some(text));
        }
        if let Some((row, col)) = set_null {
            self.set_cell(row, col, None);
        }
        if let Some(row) = toggle_delete {
            if row >= base_rows {
                self.edits.added.remove(row - base_rows);
            } else if let Some(i) = self.edits.deleted.iter().position(|r| *r == row) {
                self.edits.deleted.remove(i);
            } else {
                self.edits.deleted.push(row);
            }
        }
        if let Some((r, c)) = picked
            && self.edits.editing.is_none()
            && ui.memory(|m| m.focused().is_none())
            && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)))
            && let Some(table) = &self.result
            && r < table.rows.len()
            && !table.previews.contains_key(&(r, c))
        {
            copy = Some(table.rows[r][c].clone().unwrap_or_default());
        }
        if let Some(text) = copy {
            ui.ctx().copy_text(text);
        }
    }

    pub(super) fn set_cell(&mut self, row: usize, col: usize, value: Option<String>) {
        let Some(table) = &self.result else {
            return;
        };
        if row >= table.rows.len() {
            if let Some(added) = self.edits.added.get_mut(row - table.rows.len()) {
                added[col] = value;
            }
            return;
        }
        let original = self
            .edits
            .originals
            .get(&(row, col))
            .map(String::as_str)
            .or(table.rows[row][col].as_deref());
        if original == value.as_deref() {
            self.edits.cells.remove(&(row, col));
        } else {
            self.edits.cells.insert((row, col), value);
        }
    }

    pub(super) fn open_editor(&mut self, new: bool) {
        let name = if new {
            None
        } else {
            self.store
                .get::<DbProfile>(self.selected)
                .map(|p| p.name.clone())
        };
        remote::ask_editor(remote::Section::Databases, name, new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_cell_never_overwrites_another_edit() {
        let mut engine = Engine::Lite(Box::new(rusqlite::Connection::open_in_memory().unwrap()));
        engine.query("CREATE TABLE t(id INTEGER PRIMARY KEY, v TEXT COLLATE NOCASE); INSERT INTO t VALUES (1,'Tea')").unwrap();
        let mut panel = DbPanel {
            kind: DbKind::Sqlite,
            source: Some(Source {
                schema: "main".into(),
                table: "t".into(),
            }),
            keys: vec!["id".into()],
            result: Some(engine.query("SELECT * FROM t").unwrap()),
            ..Default::default()
        };
        panel.set_cell(0, 1, Some("Coffee".into()));
        engine.query("UPDATE t SET v = 'tea'").unwrap();
        assert!(engine.save_rows(&panel.statements().unwrap()).is_err());
        assert_eq!(
            engine.query("SELECT v FROM t").unwrap().rows[0][0].as_deref(),
            Some("tea")
        );
    }
}
