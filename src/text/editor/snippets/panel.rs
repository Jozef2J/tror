use super::{Item, LIMIT, Library};
use crate::text::document::Document;
use crate::{
    theme::Palette,
    widgets::{self, Icon},
};
use eframe::egui::{self, ScrollArea, TextEdit, Ui};

fn lang(name: &str) -> &str {
    match name {
        "" => tr!("Все языки"),
        "HTML (Twig)" => "Twig",
        _ => name,
    }
}

fn languages(ui: &mut Ui, current: &mut String, names: &[String], width: f32) {
    egui::ComboBox::from_id_salt("snippet_language")
        .width(width)
        .truncate()
        .selected_text(lang(current))
        .show_ui(ui, |ui| {
            ui.selectable_value(current, String::new(), tr!("Все языки"));
            for name in names {
                ui.selectable_value(current, name.clone(), lang(name));
            }
        })
        .response
        .accessible_name(tr!("Язык"));
}

fn label(ui: &mut Ui, s: &str) -> egui::Response {
    ui.add(egui::Label::new(s).truncate()).on_hover_text(s)
}

fn field(ui: &mut Ui, name: &str, s: &mut String, width: f32) {
    ui.vertical(|ui| {
        ui.set_width(width);
        let tag = ui.label(name);
        ui.add(
            TextEdit::singleline(s)
                .id_salt(name)
                .char_limit(100)
                .desired_width(width),
        )
        .labelled_by(tag.id);
    });
}

fn preview(ui: &mut Ui, pal: &Palette, body: &str) {
    let mut job = egui::text::LayoutJob::default();
    let mut end = 0;
    let plain = egui::TextFormat {
        font_id: egui::FontId::monospace(13.),
        color: pal.text,
        ..Default::default()
    };
    let variable = egui::TextFormat {
        color: pal.accent,
        background: pal.surface_hover,
        ..plain.clone()
    };
    let max = body.char_indices().nth(4096).map_or(body.len(), |(i, _)| i);
    for m in super::tokens().find_iter(&body[..max]) {
        job.append(&body[end..m.start()], 0., plain.clone());
        job.append(m.as_str(), 0., variable.clone());
        end = m.end();
    }
    job.append(&body[end..max], 0., plain);
    if max < body.len() {
        job.append("…", 0., variable)
    }
    ui.add(egui::Label::new(job).wrap());
}

impl Library {
    pub fn take_selection(&mut self, ctx: &egui::Context, doc: &Document) -> bool {
        let key = super::super::editor_id(doc.id).with("new_snippet");
        if ctx.data_mut(|d| d.remove_temp::<bool>(key)).is_some() {
            self.create(Some(doc), true);
            return true;
        }
        false
    }

    fn create(&mut self, doc: Option<&Document>, selection: bool) {
        self.active = None;
        self.note.clear();
        let mut item = Item {
            category: self
                .category
                .clone()
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| tr!("Мои сниппеты").into()),
            ..Item::default()
        };
        if let Some(doc) = doc {
            item.language = doc.syntax.clone();
            if selection {
                if doc.slice(doc.selection()).len_bytes() > LIMIT {
                    self.note = tr!("Сниппет слишком большой").into();
                    return;
                }
                item.body = doc.selected_text();
            }
        }
        self.form = Some((None, item));
        self.deleting = false;
    }

    fn form_ui(&mut self, ui: &mut Ui, pal: &Palette, names: &[String]) {
        let Some((edit, item)) = &mut self.form else {
            return;
        };
        let w = ui.available_width();
        let wide = w >= 575.;
        let mut save = false;
        let mut cancel = false;
        ui.horizontal_wrapped(|ui|{
            save=ui.add(widgets::primary(tr!("Сохранить"),pal)).clicked();
            cancel=ui.add(widgets::secondary(tr!("Отмена"),pal)).clicked();
            ui.menu_button(tr!("Переменные"),|ui|{
                ui.set_max_width(320.);
                ui.label(tr!("Одинаковые номера связывают поля. Tab и Shift+Tab переключают их, Esc завершает ввод."));
                for (token,meaning) in [
                    ("${1:value}",tr!("Редактируемое поле")),
                    ("$SELECTION",tr!("Выделенный текст")),
                    ("$FILENAME",tr!("Имя файла")),
                    ("$FILEPATH",tr!("Путь к файлу")),
                    ("$HOST",tr!("Профиль хоста")),
                    ("$DATE",tr!("Дата")),
                    ("$CLIPBOARD",tr!("Текст из буфера обмена")),
                ]{
                    if ui.button(format!("{token} · {meaning}")).clicked(){item.body.push_str(token);ui.close()}
                }
            });
        });
        if !self.note.is_empty() {
            ui.colored_label(pal.warn, &self.note);
        }
        ScrollArea::vertical()
            .id_salt("snippet_form")
            .show(ui, |ui| {
                let width = if wide { (w - 60.) / 4. } else { (w - 32.) / 2. };
                egui::Grid::new("snippet_metadata")
                    .num_columns(if wide { 4 } else { 2 })
                    .min_col_width(0.)
                    .show(ui, |ui| {
                        field(ui, tr!("Название"), &mut item.name, width);
                        field(ui, tr!("Сокращение"), &mut item.trigger, width);
                        if !wide {
                            ui.end_row();
                        }
                        field(ui, tr!("Категория"), &mut item.category, width);
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.label(tr!("Язык"));
                            languages(ui, &mut item.language, names, width - 6.);
                        });
                    });
                ui.add_space(6.);
                ui.add(
                    TextEdit::multiline(&mut item.body)
                        .id_salt("snippet_code")
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(5)
                        .char_limit(LIMIT),
                )
                .accessible_name(tr!("Код сниппета"));
            });
        if cancel {
            self.form = None;
            self.note.clear()
        } else if save {
            let (edit, item) = (*edit, item.clone());
            if let Err(e) = self.commit(edit, item) {
                self.note = e
            }
        }
    }

    fn groups(&self) -> Vec<(Option<String>, String)> {
        let mut cats = vec![
            (None, tr!("Все").into()),
            (Some(String::new()), tr!("Избранное").into()),
        ];
        let labels = self
            .items
            .iter()
            .map(|s| &s.category)
            .collect::<std::collections::BTreeSet<_>>();
        cats.extend(labels.into_iter().map(|n| (Some(n.clone()), n.clone())));
        cats
    }

    fn list(&mut self, ui: &mut Ui, pal: &Palette, indices: &[usize], height: f32) {
        if indices.is_empty() {
            ui.weak(tr!("Сниппетов не найдено"));
            return;
        }
        ScrollArea::vertical()
            .id_salt("snippet_list")
            .max_height(height)
            .auto_shrink([false, false])
            .show_rows(ui, 42., indices.len(), |ui, range| {
                for &index in &indices[range] {
                    let item = &self.items[index];
                    let (r, response) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 42.),
                        egui::Sense::click(),
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::Button,
                            true,
                            index == self.selected,
                            &item.name,
                        )
                    });
                    if response.clicked() {
                        self.selected = index;
                        self.deleting = false;
                        self.note.clear()
                    }
                    if self.selected == index || ui.rect_contains_pointer(r) {
                        ui.painter().rect_filled(
                            r,
                            5.,
                            if self.selected == index {
                                pal.accent.gamma_multiply(0.20)
                            } else {
                                pal.surface_hover
                            },
                        );
                    }
                    let mut top = r.shrink2(egui::vec2(8., 1.));
                    top.max.y = top.min.y + 20.;
                    let mut code = top;
                    let mut bottom = top.translate(egui::vec2(0., 19.));
                    code.min.x = top.right() - (top.width() * 0.32).min(100.);
                    top.max.x = code.left() - 4.;
                    widgets::row_name(ui, top, &item.name, pal.text);
                    widgets::row_name(ui, code, &item.trigger, pal.accent);
                    bottom.max.y -= 1.;
                    widgets::row_name(
                        ui,
                        bottom,
                        &format!("{} · {}", lang(&item.language), item.category),
                        pal.faint,
                    );
                    response.on_hover_text(format!("{} · {}", item.name, item.trigger));
                }
            });
    }

    fn details(&mut self, ui: &mut Ui, pal: &Palette, doc: Option<&mut Document>) -> bool {
        let Some(item) = self.items.get_mut(self.selected) else {
            return false;
        };
        let mut insert = false;
        let mut remove = false;
        ui.horizontal_wrapped(|ui| {
            let available = doc
                .as_deref()
                .is_some_and(|d| item.accepts(d) && !d.multi() && !d.has_block());
            insert = ui
                .add_enabled(available, widgets::primary(tr!("Вставить в редактор"), pal))
                .on_disabled_hover_text(tr!(
                    "Откройте текстовый файл подходящего языка с одним курсором"
                ))
                .clicked();
            if widgets::icon_hint(ui, pal, Icon::Pencil, tr!("Изменить")).clicked() {
                self.form = Some((Some(self.selected), item.clone()));
                self.note.clear();
                self.deleting = false;
            }
            if widgets::icon_hint(ui, pal, Icon::Trash, tr!("Удалить")).clicked() {
                self.deleting = true
            }
            if widgets::chip(ui, pal, item.favorite, None, tr!("Избранное")).clicked() {
                item.favorite = !item.favorite
            }
        });
        if self.deleting {
            ui.label(tf!("Удалить «{}»?", "Delete “{}”?", item.name));
            ui.horizontal(|ui| {
                remove = ui.add(widgets::danger(tr!("Удалить"), pal)).clicked();
                if ui.add(widgets::secondary(tr!("Отмена"), pal)).clicked() {
                    self.deleting = false
                }
            });
        } else {
            label(ui, &format!("{}  ·  {} + Tab", item.name, item.trigger));
            ScrollArea::vertical()
                .id_salt("snippet_preview")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(pal.crust)
                        .inner_margin(9.)
                        .corner_radius(6.)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            preview(ui, pal, &item.body)
                        });
                });
        }
        if remove {
            self.items.remove(self.selected);
            if self
                .category
                .as_ref()
                .is_some_and(|c| !c.is_empty() && !self.items.iter().any(|i| i.category == *c))
            {
                self.category = None;
            }
            self.selected = 0;
            self.deleting = false;
        } else if insert && let Some(doc) = doc {
            return self.insert(doc, self.selected, doc.selection());
        }
        false
    }

    fn parameters(&mut self, ui: &mut Ui, pal: &Palette, doc: &mut Document) -> bool {
        let Some(s) = self.active.as_mut() else {
            return false;
        };
        let mut finish = false;
        let mut focus = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(tf!(
                "Поле {} из {}",
                "Field {} of {}",
                s.step + 1,
                s.order.len()
            ));
            if ui.add(widgets::secondary("Shift+Tab", pal)).clicked() {
                s.step = s.step.saturating_sub(1);
                focus = true
            }
            if ui.add(widgets::secondary("Tab", pal)).clicked() {
                s.step += 1;
                focus = true
            }
            finish =
                ui.add(widgets::primary(tr!("Готово"), pal)).clicked() || s.step >= s.order.len();
        });
        ui.separator();
        let mut fields = |ui: &mut Ui| {
            ScrollArea::vertical().id_salt("snippet_fields").show(ui,|ui|{
            for (i,key) in s.order.iter().enumerate(){
                if let Some((_,r))=s.fields.iter().find(|(k,_)|k==key){
                    let name:String=doc.slice(r.clone()).chars().take(80).collect();
                    let n=s.fields.iter().filter(|(k,_)|k==key).count();
                    if ui.add(egui::Button::selectable(s.step==i,format!("{key}   {name}   ×{n}")).truncate()).clicked(){
                        s.step=i;focus=true;
                    }
                }
            }
            ui.weak(tr!("Одинаковые номера связывают поля. Tab и Shift+Tab переключают их, Esc завершает ввод."));
        });
        };
        if ui.available_width() >= 560. {
            let live: String = doc.slice(s.start..s.end).chars().take(4096).collect();
            ui.columns(2, |cols| {
                fields(&mut cols[0]);
                cols[1].strong(tr!("Предпросмотр"));
                ScrollArea::vertical()
                    .id_salt("snippet_live")
                    .show(&mut cols[1], |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(live).monospace()).wrap());
                    });
            });
        } else {
            fields(ui);
        }
        if finish {
            doc.move_to(s.end, false);
            self.active = None;
            return true;
        }
        if focus {
            s.select(doc)
        }
        focus
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        mut doc: Option<&mut Document>,
        names: &[String],
    ) -> bool {
        ui.add_space(5.);
        if let Some(d) = doc.as_deref_mut()
            && self.editing(d)
        {
            return self.parameters(ui, pal, d);
        }
        self.active = None;
        if self.form.is_some() {
            self.form_ui(ui, pal, names);
            return false;
        }
        let width = ui.available_width();
        let wide = width >= 760.;
        let list_height = (ui.available_height() - 181.).clamp(48., 106.);
        ui.horizontal_wrapped(|ui| {
            if widgets::icon_hint(ui, pal, Icon::Plus, tr!("Создать сниппет")).clicked()
            {
                self.create(doc.as_deref(), false)
            }
            let selection = doc
                .as_deref()
                .is_some_and(|d| d.has_selection() && !d.multi() && !d.has_block());
            if ui
                .add_enabled(selection, widgets::secondary(tr!("Из выделения"), pal))
                .clicked()
            {
                self.create(doc.as_deref(), true)
            }
            ui.add_enabled_ui(self.io.is_none(), |ui| {
                if widgets::icon_hint(ui, pal, Icon::Open, tr!("Импорт сниппетов из JSON"))
                    .clicked()
                {
                    self.transfer(true, ui.ctx())
                }
                if widgets::icon_hint(ui, pal, Icon::Upload, tr!("Экспорт сниппетов в JSON"))
                    .clicked()
                {
                    self.transfer(false, ui.ctx())
                }
            });
        });
        if !self.note.is_empty() {
            label(ui, &self.note);
        }
        let groups = self.groups();
        let mut focus = false;
        let mut browse = |ui: &mut Ui| {
            if wide {
                ui.allocate_ui_with_layout(
                    egui::vec2(140., ui.available_height()),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(140.);
                        ScrollArea::vertical()
                            .id_salt("snippet_categories")
                            .show(ui, |ui| {
                                for (key, name) in &groups {
                                    if ui
                                        .add(
                                            egui::Button::selectable(*key == self.category, name)
                                                .truncate(),
                                        )
                                        .clicked()
                                    {
                                        self.category = key.clone();
                                        self.deleting = false;
                                    }
                                }
                            });
                    },
                );
                ui.separator();
            } else {
                egui::ComboBox::from_id_salt("snippet_group")
                    .width(ui.available_width() - 12.)
                    .truncate()
                    .selected_text(
                        groups
                            .iter()
                            .find(|(k, _)| k == &self.category)
                            .map_or(tr!("Все"), |(_, n)| n.as_str()),
                    )
                    .show_ui(ui, |ui| {
                        for (k, name) in &groups {
                            ui.selectable_value(&mut self.category, k.clone(), name);
                        }
                    })
                    .response
                    .accessible_name(tr!("Категория"));
            }
            let w = if wide {
                (width * 0.32).min(324.)
            } else {
                ui.available_width() - 12.
            };
            let height = if wide {
                ui.available_height()
            } else {
                list_height + 32.
            };
            let mut ids = Vec::new();
            ui.allocate_ui_with_layout(
                egui::vec2(w, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(w);
                    ui.horizontal(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut self.filter)
                                .id_salt("snippet_find")
                                .desired_width((w - 142.).max(60.))
                                .hint_text(tr!("Поиск сниппетов")),
                        )
                        .accessible_name(tr!("Поиск сниппетов"));
                        languages(ui, &mut self.language, names, 112.);
                    });
                    let q = self.filter.trim().to_lowercase();
                    for (i, item) in self.items.iter().enumerate() {
                        if self.category.as_ref().is_none_or(|c| {
                            if c.is_empty() {
                                item.favorite
                            } else {
                                c == &item.category
                            }
                        }) && (self.language.is_empty()
                            || item.language.is_empty()
                            || item.language == self.language)
                            && (q.is_empty()
                                || [&item.name, &item.trigger, &item.category]
                                    .iter()
                                    .any(|s| s.to_lowercase().contains(&q)))
                        {
                            ids.push(i)
                        }
                    }
                    if !ids.contains(&self.selected)
                        && let Some(i) = ids.first()
                    {
                        self.selected = *i;
                        self.deleting = false
                    }
                    self.list(
                        ui,
                        pal,
                        &ids,
                        if wide {
                            ui.available_height()
                        } else {
                            list_height
                        },
                    );
                },
            );
            if !ids.is_empty() {
                ui.separator();
                ui.vertical(|ui| {
                    focus = self.details(ui, pal, doc.take());
                });
            }
        };
        if wide {
            ui.horizontal_top(browse);
        } else {
            ScrollArea::vertical()
                .id_salt("snippet_narrow")
                .show(ui, |ui| browse(ui));
        }
        focus
    }
}
