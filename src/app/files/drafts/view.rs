use super::*;

fn label(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate())
        .on_hover_text(text);
}

fn action(ui: &mut Ui, pal: &Palette, title: &str, task: Task, actions: &mut Vec<Action>) {
    if ui
        .add(crate::widgets::primary(title, pal).corner_radius(5.))
        .clicked()
    {
        actions.push(Action::Draft(task));
    }
}

fn line(rope: &Rope, n: usize) -> String {
    let Some(value) = rope.get_line(n) else {
        return String::new();
    };
    let mut s = value.chars().take(1000).collect::<String>();
    if value.len_chars() > 1000 {
        s.push('…');
    }
    format!("{:>4}   {}", n + 1, s.trim_end_matches(['\r', '\n']))
}

impl Drafts {
    pub(in crate::app) fn original(&self, ui: &mut Ui, pal: &Palette, id: u64) {
        let Some(row) = self.find(id) else { return };
        let Some(review) = &row.review else { return };
        ui.horizontal(|ui| {
            ui.colored_label(pal.accent, tr!("Только чтение"));
            label(ui, &row.origin(), pal.subtext);
        });
        ui.separator();
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        ScrollArea::both()
            .id_salt(("original", id))
            .auto_shrink(false)
            .show_rows(ui, height, review.source.len_lines(), |ui, range| {
                for n in range {
                    let s = review.source.line(n).to_string();
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{:>4}   {}",
                                n + 1,
                                s.trim_end_matches(['\r', '\n'])
                            ))
                            .monospace(),
                        )
                        .extend()
                        .selectable(true),
                    );
                }
            });
    }

    fn sidebar(&self, ui: &mut Ui, pal: &Palette, actions: &mut Vec<Action>) {
        ui.add_space(9.);
        ui.weak(tr!("После перезапуска"));
        let count = self.items.len();
        if ui
            .selectable_label(
                self.selected.is_none() && self.result.is_none(),
                tf!("Все черновики  ·  {count}", "All drafts  ·  {count}"),
            )
            .clicked()
        {
            actions.push(Action::Draft(Task::List));
        }
        for (i, d) in self.items.iter().enumerate() {
            let on = self.selected == Some(i);
            let name = &d.title;
            let frame = Frame::new()
                .fill(if on { pal.selection } else { pal.mantle })
                .inner_margin(7.)
                .corner_radius(5.);
            let rect = frame
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    label(ui, name, pal.text);
                    let sub = d
                        .entry
                        .remote
                        .as_ref()
                        .map_or(tr!("Локально"), |(s, _)| s.as_str());
                    label(ui, &format!("{}  ·  {}", sub, d.time), pal.subtext);
                })
                .response
                .rect;
            if ui
                .interact(
                    rect,
                    ui.make_persistent_id(("draft_item", d.id)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(d.origin())
                .clicked()
            {
                actions.push(Action::Draft(Task::Check(i)));
            }
        }
    }

    fn overview(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        remotes: &[RemotePanel],
        actions: &mut Vec<Action>,
    ) {
        ui.strong(tr!("Несохранённые изменения"));
        if self.items.is_empty() {
            ui.weak(tr!("В этом сеансе нет восстановленных черновиков"));
            return;
        }
        ui.weak(tr!(
            "Проверьте отличия перед сохранением. Здесь показаны снимки на момент восстановления."
        ));
        ui.add_space(4.);
        for (i, row) in self.items.iter().enumerate() {
            ui.separator();
            let remote = row.entry.remote.is_some();
            let offline = remote && row.server(remotes).is_none();
            let (status, color) = if row.pending.is_some() {
                (tr!("Проверка…"), pal.subtext)
            } else if row.review.as_ref().is_some_and(|r| r.changed == Some(true))
                || (row.protect_local && row.entry.base.is_some())
            {
                (tr!("Конфликт версий"), pal.warn)
            } else if offline {
                (tr!("Нет связи"), pal.subtext)
            } else if row.entry.path.is_none() && !remote {
                (tr!("Новый файл"), pal.subtext)
            } else {
                (tr!("Черновик"), pal.accent)
            };
            let wide = ui.available_width() >= 495.;
            let button = if offline || (!remote && row.entry.path.is_none()) {
                tr!("Открыть")
            } else {
                tr!("Сравнить")
            };
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(button).clicked() {
                        actions.push(Action::Draft(Task::Check(i)));
                    }
                    if wide {
                        ui.weak(&row.time);
                        ui.colored_label(color, status);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        label(ui, &row.title, pal.text);
                    });
                });
            });
            label(ui, &row.origin(), pal.subtext);
            if !wide {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(color, status);
                    ui.weak(&row.time);
                });
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            action(
                ui,
                pal,
                tr!("Открыть копии всех файлов"),
                Task::Copy(None),
                actions,
            );
        });
    }

    fn details(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        i: usize,
        docs: &[Document],
        actions: &mut Vec<Action>,
    ) {
        let row = &self.items[i];
        let remote = row.entry.remote.is_some();
        label(ui, &row.title, pal.text);
        label(ui, &row.origin(), pal.subtext);
        let doc = docs.iter().find(|doc| doc.id == row.id);
        if doc.is_none() {
            ui.weak(tr!("Вкладка закрыта. Черновик можно открыть как копию."));
        } else if doc.is_some_and(|d| d.version != row.version) {
            ui.colored_label(
                pal.warn,
                tr!("Вкладка уже изменена. Сравнение показывает снимок при запуске."),
            );
        }
        if row.protect_local {
            ui.weak(tr!("При сохранении выберите путь для копии."));
        }
        if row.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr!("Проверка…"));
            });
        } else if let Some(review) = &row.review {
            let (note, color) = match review.changed {
                Some(true) => (
                    tr!("Конфликт версий. Исходный файл изменился с момента открытия."),
                    pal.warn,
                ),
                Some(false) => (tr!("Исходный файл не изменился."), pal.subtext),
                None => (
                    tr!("Нет данных об исходной версии. Сравните текст вручную."),
                    pal.warn,
                ),
            };
            ui.colored_label(color, note);
            if review.limited {
                ui.weak(tr!(
                    "Показана только часть различий. Откройте обе версии для полного просмотра."
                ));
            }
            if review.rows.is_empty() && !review.limited {
                ui.weak(tr!("Текст совпадает"));
            } else if !review.rows.is_empty() {
                ui.add_space(5.);
                let titles = [
                    if remote {
                        tr!("На сервере")
                    } else {
                        tr!("На диске")
                    },
                    tr!("Ваш черновик"),
                ];
                let width = ui.available_width();
                if width >= 440. {
                    ui.columns(2, |cols| {
                        for (n, title) in titles.iter().enumerate() {
                            cols[n].weak(*title);
                        }
                    });
                }
                let h = ui.text_style_height(&egui::TextStyle::Monospace);
                let row_height = if width >= 440. {
                    h
                } else {
                    h * 2. + ui.spacing().item_spacing.y
                };
                ScrollArea::vertical()
                    .id_salt(("draft_changes", i))
                    .max_height(172.)
                    .auto_shrink([false, true])
                    .show_rows(ui, row_height, review.rows.len(), |ui, range| {
                        for idx in range {
                            let draw = |ui: &mut Ui, n: usize| {
                                let (sign, text, color) = if n == 0 {
                                    ("−", &review.source, pal.warn)
                                } else {
                                    ("+", &row.text, pal.smart)
                                };
                                let value = review.rows[idx][n].map_or_else(String::new, |l| {
                                    format!("{sign} {}", line(text, l))
                                });
                                let tint = theme::blend(pal.base, color, 0.12);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&value)
                                            .monospace()
                                            .background_color(tint)
                                            .color(color),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(value);
                            };
                            if width >= 440. {
                                ui.columns(2, |cols| {
                                    draw(&mut cols[0], 0);
                                    draw(&mut cols[1], 1);
                                });
                            } else {
                                draw(ui, 0);
                                draw(ui, 1);
                            }
                        }
                    });
            }
        } else {
            if let Some(e) = &row.error {
                ui.colored_label(pal.warn, e);
            }
            if remote {
                ui.weak(tr!(
                    "Подключитесь к хосту и повторите проверку. Черновик доступен без сети."
                ));
            }
            ui.weak(tr!("Ваш черновик"));
            for n in 0..row.text.len_lines().min(5) {
                let s = line(&row.text, n);
                ui.add(egui::Label::new(RichText::new(&s).monospace()).truncate())
                    .on_hover_text(s);
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if row.review.is_some() && doc.is_some() {
                if row
                    .review
                    .as_ref()
                    .is_some_and(|r| r.changed == Some(false))
                {
                    action(ui, pal, tr!("Оставить черновик"), Task::Keep(i), actions);
                }
                action(ui, pal, tr!("Открыть обе версии"), Task::Both(i), actions);
            } else if row.pending.is_none()
                && (remote || row.entry.path.is_some())
                && ui.button(tr!("Проверить ещё раз")).clicked()
            {
                actions.push(Action::Draft(Task::Check(i)));
            }
            if ui.button(tr!("Открыть локальную копию")).clicked() {
                actions.push(Action::Draft(Task::Copy(Some(i))));
            }
        });
    }

    fn result(&self, ui: &mut Ui, pal: &Palette, out: &Outcome, actions: &mut Vec<Action>) {
        ui.colored_label(pal.smart, out.title);
        ui.weak(tr!(
            "Исходные файлы не изменились. Сохраните нужный вариант вручную."
        ));
        for (pane, title) in &out.tabs {
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(tr!("Показать")).clicked() {
                    actions.push(Action::Draft(Task::Show(*pane)));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    label(ui, title, pal.text)
                });
            });
        }
        if ui.button(tr!("Отменить действие")).clicked() {
            actions.push(Action::Draft(Task::Undo));
        }
    }

    pub(in crate::app) fn ui(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        docs: &[Document],
        remotes: &[RemotePanel],
        actions: &mut Vec<Action>,
    ) {
        for row in &mut self.items {
            row.poll();
        }
        let size = ui.available_size();
        let body = |ui: &mut Ui, actions: &mut Vec<Action>| {
            ScrollArea::vertical()
                .id_salt(("draft_view", self.selected, self.result.is_some()))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(8.);
                    if self.selected.is_some() || self.result.is_some() {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(tr!("К списку")).clicked() {
                                actions.push(Action::Draft(Task::List));
                            }
                            ui.weak(tr!("Без записи на сервер"));
                        });
                    }
                    if let Some(message) = &self.message {
                        ui.colored_label(pal.warn, message);
                    }
                    if let Some(out) = &self.result {
                        self.result(ui, pal, out, actions);
                    } else if let Some(i) = self.selected {
                        self.details(ui, pal, i, docs, actions);
                    } else {
                        self.overview(ui, pal, remotes, actions);
                    }
                    ui.add_space(6.);
                });
        };
        if size.x >= 770. && !self.items.is_empty() {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(210., size.y),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt("draft_list")
                            .auto_shrink(false)
                            .show(ui, |ui| self.sidebar(ui, pal, actions));
                    },
                );
                ui.separator();
                ui.vertical(|ui| body(ui, actions));
            });
        } else {
            body(ui, actions);
        }
    }
}
