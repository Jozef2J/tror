use eframe::egui::{self, RichText, TextEdit, Ui};
use serde_json::{Map, Value, json};

use crate::plugins::wasm::SettingDef;
use crate::theme::Palette;
use crate::widgets::{FORM_ROW, Icon, icon_hint};

fn field_frame(ui: &mut Ui, pal: &Palette, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(pal.mantle)
        .stroke(egui::Stroke::new(1.0, pal.border))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, add);
}

fn line_edit(ui: &mut Ui, pal: &Palette, def: &SettingDef, value: &mut Value) {
    let secret = def.kind == "secret";
    let stored = value
        .get("stored")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut text = value.as_str().unwrap_or_default().to_owned();
    let hint = if stored {
        tr!("сохранено, введите новое для замены").to_owned()
    } else if secret && def.hint.is_empty() {
        tr!("не задан").to_owned()
    } else {
        def.hint.clone()
    };
    let shown_id = egui::Id::unique(("tror_setting_shown", &def.key));
    let mut shown = ui.data(|d| d.get_temp::<bool>(shown_id).unwrap_or(false));
    field_frame(ui, pal, |ui| {
        let size = egui::vec2(ui.available_width(), FORM_ROW - 4.0);
        ui.allocate_ui_with_layout(
            size,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let room = ui.available_width() - if secret { 30.0 } else { 0.0 };
                let edit = TextEdit::singleline(&mut text)
                    .frame(egui::Frame::NONE)
                    .password(secret && !shown)
                    .hint_text(hint)
                    .align(egui::Align2::LEFT_CENTER)
                    .min_size(egui::vec2(room, FORM_ROW - 4.0))
                    .desired_width(room);
                if ui.add(edit).changed() {
                    *value = json!(text);
                }
                if secret {
                    let icon = if shown { Icon::EyeOff } else { Icon::Eye };
                    let tip = if shown {
                        tr!("Скрыть")
                    } else {
                        tr!("Показать")
                    };
                    if icon_hint(ui, pal, icon, tip).clicked() {
                        shown = !shown;
                        ui.data_mut(|d| d.insert_temp(shown_id, shown));
                    }
                }
            },
        );
    });
}

fn titled(ui: &mut Ui, pal: &Palette, def: &SettingDef, value: &mut Value) {
    ui.vertical(|ui| {
        ui.label(RichText::new(&def.title).color(pal.text));
        ui.add_space(2.0);
        match def.kind.as_str() {
            "multiline" => {
                let mut text = value.as_str().unwrap_or_default().to_owned();
                field_frame(ui, pal, |ui| {
                    let edit = TextEdit::multiline(&mut text)
                        .frame(egui::Frame::NONE)
                        .hint_text(def.hint.as_str())
                        .desired_rows(4)
                        .margin(egui::Margin::symmetric(0, 4))
                        .desired_width(f32::INFINITY);
                    if ui.add(edit).changed() {
                        *value = json!(text);
                    }
                });
            }
            "choice" => {
                let current = value.as_str().unwrap_or_default().to_owned();
                egui::ComboBox::from_id_salt(("tror_plugin_choice", &def.key))
                    .selected_text(current.clone())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for option in &def.options {
                            if ui.selectable_label(*option == current, option).clicked() {
                                *value = json!(option);
                            }
                        }
                    });
            }
            _ => line_edit(ui, pal, def, value),
        }
    });
}

fn inline(ui: &mut Ui, pal: &Palette, def: &SettingDef, value: &mut Value) {
    ui.horizontal(|ui| {
        ui.set_min_height(FORM_ROW);
        if def.kind == "bool" {
            let mut on = value.as_bool().unwrap_or(false);
            if crate::widgets::switch(ui, pal, &mut on, &def.title) {
                *value = json!(on);
            }
            return;
        }
        ui.label(RichText::new(&def.title).color(pal.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !def.unit.is_empty() {
                ui.label(RichText::new(&def.unit).color(pal.subtext));
            }
            let mut n = value.as_f64().unwrap_or(0.0);
            if ui
                .add(
                    egui::DragValue::new(&mut n)
                        .speed(10.0)
                        .range(0.0..=f64::MAX),
                )
                .changed()
            {
                *value = json!(n);
            }
        });
    });
}

pub(super) fn form(
    ui: &mut Ui,
    pal: &Palette,
    defs: &[SettingDef],
    values: &mut Map<String, Value>,
) {
    let max = ui.ctx().content_rect().height() * 0.7;
    egui::ScrollArea::vertical().max_height(max).show(ui, |ui| {
        ui.set_max_width(ui.available_width() - 14.0);
        let mut section: Option<&str> = None;
        let mut index = 0;
        while index < defs.len() {
            let def = &defs[index];
            if section != Some(def.section.as_str()) {
                if section.is_some() {
                    ui.add_space(6.0);
                    ui.separator();
                }
                if !def.section.is_empty() {
                    ui.add_space(2.0);
                    ui.label(RichText::new(&def.section).size(12.5).color(pal.subtext));
                }
                section = Some(def.section.as_str());
            }
            ui.add_space(4.0);
            let pair = defs
                .get(index + 1)
                .filter(|next| def.half && next.half && next.section == def.section);
            if let Some(next) = pair {
                let half = (ui.available_width() - 10.0) / 2.0;
                ui.horizontal_top(|ui| {
                    for item in [def, next] {
                        ui.allocate_ui(egui::vec2(half, 0.0), |ui| {
                            ui.set_width(half);
                            let value = values.entry(item.key.clone()).or_insert(Value::Null);
                            titled(ui, pal, item, value);
                        });
                    }
                });
                index += 2;
                continue;
            }
            let value = values.entry(def.key.clone()).or_insert(Value::Null);
            if matches!(def.kind.as_str(), "bool" | "number") {
                inline(ui, pal, def, value);
            } else {
                titled(ui, pal, def, value);
            }
            index += 1;
        }
    });
}
