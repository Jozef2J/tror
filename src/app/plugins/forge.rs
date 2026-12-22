use eframe::egui::{self, Color32, FontId, RichText, Sense, Stroke, TextEdit, Ui};
use serde_json::{Value, json};
use std::collections::HashSet;

use crate::theme::Palette;
use crate::widgets::{DANGER, Icon, icon_button, ok_color, paint_icon};

type Out = Vec<(String, Value)>;

fn text(node: &Value, key: &str) -> String {
    node[key].as_str().unwrap_or_default().to_owned()
}

fn list(node: &Value, key: &str) -> Vec<Value> {
    node[key].as_array().cloned().unwrap_or_default()
}

fn state_color(ui: &Ui, pal: &Palette, state: &str) -> Color32 {
    match state {
        "ok" => ok_color(ui),
        "fail" => DANGER,
        "pending" => pal.warn,
        "accent" => pal.accent,
        _ => pal.faint,
    }
}

fn line(ui: &mut Ui, text: &str, size: f32, color: Color32, width: f32) -> egui::Response {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::proportional(size),
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
    response
}

fn wrapped(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).wrap());
}

fn button(ui: &mut Ui, pal: &Palette, label: &str, primary: bool) -> bool {
    let text = if primary {
        RichText::new(label).color(pal.base).strong()
    } else {
        RichText::new(label).color(pal.text)
    };
    let mut button = egui::Button::new(text)
        .min_size(egui::vec2(0.0, 28.0))
        .corner_radius(6);
    button = if primary {
        button.fill(pal.accent)
    } else {
        button.fill(pal.mantle).stroke(Stroke::new(1.0, pal.border))
    };
    ui.add(button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn wide_button(ui: &mut Ui, pal: &Palette, label: &str, primary: bool) -> bool {
    let width = ui.available_width();
    let text = if primary {
        RichText::new(label).color(pal.base).strong()
    } else {
        RichText::new(label).color(pal.text)
    };
    let mut button = egui::Button::new(text).corner_radius(6);
    button = if primary {
        button.fill(pal.accent)
    } else {
        button
            .fill(pal.surface)
            .stroke(Stroke::new(1.0, pal.border))
    };
    ui.add_sized([width, 30.0], button)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn notice(ui: &mut Ui, pal: &Palette, node: &Value) {
    let notice = text(node, "notice");
    if !notice.is_empty() {
        ui.add_space(4.0);
        wrapped(ui, &notice, 12.0, pal.warn);
    }
}

fn busy(ui: &mut Ui, pal: &Palette, node: &Value) {
    let busy = text(node, "busy");
    if busy.is_empty() {
        return;
    }
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
        let now = ui.input(|i| i.time);
        super::chat::spark(
            ui.painter(),
            rect.center(),
            5.0,
            (now * 3.0) as f32,
            pal.accent,
        );
        ui.label(RichText::new(busy).size(12.0).color(pal.subtext));
    });
    ui.ctx().request_repaint();
}

fn menu_button(ui: &mut Ui, pal: &Palette, items: &[Value], out: &mut Out) {
    if items.is_empty() {
        return;
    }
    let more = icon_button(ui, pal, Icon::More);
    egui::Popup::menu(&more)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            ui.set_min_width(200.0);
            for item in items {
                let danger = item["danger"].as_bool().unwrap_or(false);
                if item["separator"].as_bool().unwrap_or(false) {
                    ui.separator();
                }
                let label = RichText::new(text(item, "label"));
                let label = if danger { label.color(DANGER) } else { label };
                if ui.button(label).clicked() {
                    out.push(("menu".into(), json!({"id": text(item, "id")})));
                }
            }
        });
}

pub(super) fn tabs(ui: &mut Ui, pal: &Palette, items: &[Value], current: &str, out: &mut Out) {
    if items.len() > 4 && ui.available_width() < 570.0 {
        for row in items.chunks(4) {
            tab_row(ui, pal, row, current, out);
        }
    } else {
        tab_row(ui, pal, items, current, out);
    }
}

fn tab_row(ui: &mut Ui, pal: &Palette, items: &[Value], current: &str, out: &mut Out) {
    let font = FontId::proportional(12.0);
    let gap = 4.0;
    let avail = ui.available_width();
    let measure: Vec<(f32, f32)> = items
        .iter()
        .map(|item| {
            let label = ui
                .painter()
                .layout_no_wrap(text(item, "label"), font.clone(), pal.text)
                .size()
                .x;
            let badge = match item["count"].as_u64() {
                Some(n) if n > 0 => 4.0 + (8.0 + 6.5 * n.to_string().len() as f32).max(16.0),
                _ if !text(item, "dot").is_empty() => 11.0,
                _ => 0.0,
            };
            (label, badge)
        })
        .collect();
    let pad = 10.0;
    let gaps = gap * items.len().saturating_sub(1) as f32;
    let full: f32 = measure.iter().map(|(l, b)| l + b + pad).sum::<f32>() + gaps;
    let badges = full <= avail;
    let natural = |(l, b): &(f32, f32)| l + if badges { *b } else { 0.0 } + pad;
    let wanted: f32 = measure.iter().map(natural).sum::<f32>() + gaps;
    let spare = (avail - wanted) / items.len().max(1) as f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (item, size) in items.iter().zip(&measure) {
            let (label_w, badge_w) = (size.0, if badges { size.1 } else { 0.0 });
            let id = text(item, "id");
            let on = id == current;
            let width = if spare >= 0.0 {
                natural(size) + spare
            } else {
                (natural(size) * (avail - gaps) / (wanted - gaps)).max(30.0)
            };
            let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 28.0), Sense::click());
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            let fill = if on {
                pal.surface
            } else if response.hovered() {
                pal.surface.gamma_multiply(0.6)
            } else {
                pal.crust
            };
            let border = if on { pal.accent } else { pal.border };
            ui.painter().rect_filled(rect, 6.0, fill);
            ui.painter().rect_stroke(
                rect,
                6.0,
                Stroke::new(1.0, border),
                egui::StrokeKind::Inside,
            );
            let shown_badge = if width - pad - badge_w < label_w {
                0.0
            } else {
                badge_w
            };
            let room = (width - pad - shown_badge).max(8.0);
            let color = if on { pal.text } else { pal.subtext };
            let mut job =
                egui::text::LayoutJob::simple_singleline(text(item, "label"), font.clone(), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let total = galley.size().x + shown_badge;
            let left = rect.center().x - total / 2.0;
            ui.painter().galley(
                egui::pos2(left, rect.center().y - galley.size().y / 2.0),
                galley.clone(),
                color,
            );
            if shown_badge > 0.0 {
                let x = left + galley.size().x + 4.0;
                match item["count"].as_u64() {
                    Some(n) if n > 0 => {
                        let pill = egui::Rect::from_min_size(
                            egui::pos2(x, rect.center().y - 8.0),
                            egui::vec2(shown_badge - 4.0, 16.0),
                        );
                        let (bg, fg) = if on {
                            (pal.accent, pal.base)
                        } else {
                            (pal.surface, pal.text)
                        };
                        ui.painter().rect_filled(pill, 8.0, bg);
                        ui.painter().text(
                            pill.center(),
                            egui::Align2::CENTER_CENTER,
                            n.to_string(),
                            FontId::proportional(10.5),
                            fg,
                        );
                    }
                    _ => {
                        ui.painter().circle_filled(
                            egui::pos2(x + 3.5, rect.center().y),
                            3.5,
                            state_color(ui, pal, &text(item, "dot")),
                        );
                    }
                }
            }
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text(item, "label")));
            let tip = match item["count"].as_u64() {
                _ if room < label_w => text(item, "label"),
                Some(n) if n > 0 && shown_badge == 0.0 => format!("{}: {n}", text(item, "label")),
                _ => text(item, "tip"),
            };
            let response = if tip.is_empty() {
                response
            } else {
                response.on_hover_text(tip)
            };
            if let Some(panel) = item["panel"].as_str() {
                response.context_menu(|ui| {
                    if ui.button(tr!("Открыть в отдельной панели")).clicked() {
                        out.push(("dock_tab".into(), json!({"panel":panel})));
                        ui.close();
                    }
                });
            }
            if response.clicked() && !on {
                out.push(("tab".into(), json!({"id": id})));
            }
        }
    });
}

pub(super) fn page(ui: &mut Ui, pal: &Palette, node: &Value, out: &mut Out) {
    let filters = list(node, "filters");
    let action = &node["action"];
    let action_label = text(action, "label");
    let action_w = ui
        .painter()
        .layout_no_wrap(action_label.clone(), FontId::proportional(13.0), pal.text)
        .size()
        .x
        + 28.0;
    let primary = action["primary"].as_bool().unwrap_or(true);
    let mut below = false;
    ui.horizontal(|ui| {
        let current = node["filter"].as_u64().unwrap_or(0) as usize;
        for (index, filter) in filters.iter().enumerate() {
            if crate::widgets::chip(
                ui,
                pal,
                index == current,
                None,
                filter.as_str().unwrap_or_default(),
            )
            .clicked()
                && index != current
            {
                out.push(("page_filter".into(), json!({"index": index})));
            }
        }
        if action.is_object() && ui.available_width() >= action_w + 8.0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, pal, &action_label, primary) {
                    out.push(("page_action".into(), json!({"id": text(action, "id")})));
                }
            });
        } else {
            below = action.is_object();
        }
    });
    if below {
        ui.add_space(6.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            if button(ui, pal, &action_label, primary) {
                out.push(("page_action".into(), json!({"id": text(action, "id")})));
            }
        });
    }
    ui.add_space(8.0);
    let cards = list(node, "cards");
    if cards.is_empty() {
        ui.add_space(6.0);
        wrapped(ui, &text(node, "empty"), 12.5, pal.faint);
    }
    for card in &cards {
        card_view(ui, pal, card, out);
        ui.add_space(6.0);
    }
    let more = &node["more"];
    if more.is_object()
        && ui
            .link(
                RichText::new(text(more, "label"))
                    .size(12.0)
                    .color(pal.accent),
            )
            .clicked()
    {
        out.push(("page_action".into(), json!({"id": text(more, "id")})));
    }
}

fn card_view(ui: &mut Ui, pal: &Palette, card: &Value, out: &mut Out) {
    let id = text(card, "id");
    let open = card["open"].as_bool().unwrap_or(false);
    let width = ui.available_width();
    let frame = egui::Frame::new()
        .fill(if open {
            pal.mantle
        } else {
            Color32::TRANSPARENT
        })
        .stroke(Stroke::new(
            1.0,
            if open { pal.surface_hover } else { pal.border },
        ))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(10, 8));
    let shown = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
        frame.show(ui, |ui| {
            ui.set_width(width - 22.0);
            ui.spacing_mut().item_spacing.y = 5.0;
            let number = text(card, "number");
            let title = text(card, "title");
            if open {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if !number.is_empty() {
                        ui.label(RichText::new(&number).color(pal.subtext));
                    }
                    ui.label(RichText::new(&title).color(pal.text).strong());
                });
            } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if !number.is_empty() {
                        ui.label(RichText::new(&number).color(pal.subtext));
                    }
                    let room = ui.available_width();
                    line(ui, &title, 13.0, pal.text, room);
                });
            }
            let sub = text(card, "line");
            if open && !sub.is_empty() {
                ui.label(RichText::new(sub).monospace().size(11.5).color(pal.subtext));
            }
            if open {
                for check in list(card, "checks") {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(8.0, 14.0), Sense::hover());
                        ui.painter().circle_filled(
                            rect.center(),
                            3.5,
                            state_color(ui, pal, &text(&check, "state")),
                        );
                        let room = ui.available_width();
                        line(ui, &text(&check, "text"), 12.0, pal.text, room);
                    });
                }
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let state = text(card, "state");
                if !state.is_empty() {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 14.0), Sense::hover());
                    ui.painter()
                        .circle_filled(rect.center(), 3.5, state_color(ui, pal, &state));
                }
                let note = text(card, "note");
                let note_w = ui
                    .painter()
                    .layout_no_wrap(note.clone(), FontId::proportional(11.5), pal.faint)
                    .size()
                    .x;
                let room = ui.available_width() - note_w - 10.0;
                line(ui, &text(card, "meta"), 12.0, pal.subtext, room);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(note).size(11.5).color(pal.faint));
                });
            });
            let body = text(card, "body");
            if open && !body.is_empty() {
                wrapped(ui, &body, 12.5, pal.subtext);
            }
            if open {
                let buttons = list(card, "buttons");
                if !buttons.is_empty() {
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        for item in buttons {
                            if button(
                                ui,
                                pal,
                                &text(&item, "label"),
                                item["primary"].as_bool().unwrap_or(false),
                            ) {
                                out.push((
                                    "card_button".into(),
                                    json!({"card": id, "id": text(&item, "id")}),
                                ));
                            }
                        }
                    });
                }
            }
        })
    });
    let response = shown
        .response
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text(card, "title")));
    if response.clicked() && !open {
        out.push(("card".into(), json!({"id": id})));
    }
}

pub(super) fn connect(ui: &mut Ui, pal: &Palette, key: u64, node: &Value, out: &mut Out) {
    egui::ScrollArea::vertical()
        .id_salt(("tror_forge_connect", key))
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(14, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 10.0;
                    if node["back"].as_bool().unwrap_or(false) {
                        let hint = text(node, "back_hint");
                        let pressed = ui
                            .horizontal(|ui| {
                                let pressed = back(ui, pal, &hint);
                                let label = ui.add(
                                    egui::Label::new(
                                        RichText::new(&hint).size(12.0).color(pal.subtext),
                                    )
                                    .sense(Sense::click()),
                                );
                                pressed || label.clicked()
                            })
                            .inner;
                        if pressed {
                            out.push(("back".into(), Value::Null));
                        }
                    }
                    crate::widgets::title(ui, pal, text(node, "title"));
                    let saved = list(node, "saved");
                    if !saved.is_empty() {
                        ui.label(
                            RichText::new(text(node, "saved_title"))
                                .size(12.0)
                                .color(pal.subtext),
                        );
                        for item in &saved {
                            saved_row(ui, pal, node, item, out);
                        }
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(text(node, "new_title"))
                                .size(12.0)
                                .color(pal.subtext),
                        );
                    }
                    let forges = list(node, "forges");
                    let current = node["forge"].as_u64().unwrap_or(0) as usize;
                    if forges.len() > 1 {
                        let width = (ui.available_width() - 6.0) / forges.len() as f32 - 2.0;
                        let options: Vec<(usize, String)> = forges
                            .iter()
                            .enumerate()
                            .map(|(i, f)| (i, f.as_str().unwrap_or_default().to_owned()))
                            .collect();
                        let labels: Vec<(usize, &str)> =
                            options.iter().map(|(i, l)| (*i, l.as_str())).collect();
                        let mut chosen = current;
                        ui.horizontal(|ui| {
                            if crate::widgets::segmented(ui, pal, &mut chosen, &labels, width) {
                                out.push(("forge".into(), json!({"index": chosen})));
                            }
                        });
                    }
                    let address = &node["address"];
                    let memory_id = egui::Id::unique(("tror_forge_address", key, current));
                    if address.is_object() {
                        let caption = ui.label(
                            RichText::new(text(address, "label"))
                                .size(12.0)
                                .color(pal.subtext),
                        );
                        let mut value: String = ui
                            .data(|d| d.get_temp(memory_id))
                            .unwrap_or_else(|| text(address, "value"));
                        ui.add(
                            TextEdit::singleline(&mut value)
                                .id_salt(("tror_forge_address_field", key))
                                .desired_width(f32::INFINITY),
                        )
                        .labelled_by(caption.id);
                        ui.data_mut(|d| d.insert_temp(memory_id, value));
                    }
                    let secret = text(node, "secret");
                    let token_id = egui::Id::unique(("tror_forge_token", key, &secret));
                    let mut token: String = ui.data(|d| d.get_temp(token_id)).unwrap_or_default();
                    let caption = ui.label(
                        RichText::new(text(node, "label"))
                            .size(12.0)
                            .color(pal.subtext),
                    );
                    let field = ui
                        .add(
                            TextEdit::singleline(&mut token)
                                .id_salt(("tror_forge_token_field", key))
                                .password(true)
                                .font(egui::TextStyle::Monospace)
                                .hint_text(text(node, "hint"))
                                .desired_width(f32::INFINITY),
                        )
                        .labelled_by(caption.id);
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let working = !text(node, "busy").is_empty();
                    let pressed = ui
                        .add_enabled_ui(!working, |ui| {
                            wide_button(ui, pal, &text(node, "button"), true)
                        })
                        .inner;
                    if (pressed || enter) && !token.trim().is_empty() && !working {
                        if address.is_object() {
                            let value: String = ui
                                .data(|d| d.get_temp(memory_id))
                                .unwrap_or_else(|| text(address, "value"));
                            out.push(("address".into(), json!({"value": value.trim()})));
                        }
                        out.push((
                            "secret".into(),
                            json!({"key": secret, "value": token.trim()}),
                        ));
                        token.clear();
                    }
                    ui.data_mut(|d| d.insert_temp(token_id, token));
                    busy(ui, pal, node);
                    notice(ui, pal, node);
                    let help = list(node, "help");
                    if !help.is_empty() {
                        egui::Frame::new()
                            .fill(pal.mantle)
                            .stroke(Stroke::new(1.0, pal.border))
                            .corner_radius(8.0)
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 6.0;
                                ui.label(
                                    RichText::new(text(node, "help_title"))
                                        .color(pal.text)
                                        .strong(),
                                );
                                for step in help {
                                    help_step(ui, pal, &step, out);
                                }
                            });
                    }
                    let local = text(node, "local_button");
                    if !local.is_empty() {
                        ui.separator();
                        wrapped(ui, &text(node, "local_title"), 12.0, pal.subtext);
                        if wide_button(ui, pal, &local, false) {
                            out.push(("open_folder".into(), Value::Null));
                        }
                    }
                    let footer = text(node, "footer");
                    if !footer.is_empty() {
                        ui.add_space(6.0);
                        wrapped(ui, &footer, 11.5, pal.faint);
                    }
                });
        });
}

fn saved_row(ui: &mut Ui, pal: &Palette, node: &Value, item: &Value, out: &mut Out) {
    let id = text(item, "id");
    egui::Frame::new()
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let label = text(node, "saved_button");
                let button_w = ui
                    .painter()
                    .layout_no_wrap(label.clone(), FontId::proportional(13.0), pal.text)
                    .size()
                    .x
                    + 60.0;
                let room = (ui.available_width() - button_w).max(40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    line(ui, &text(item, "label"), 13.0, pal.text, room);
                    line(ui, &text(item, "note"), 11.5, pal.subtext, room);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if crate::widgets::icon_hint(ui, pal, Icon::Trash, &text(node, "remove_hint"))
                        .clicked()
                    {
                        out.push(("saved_remove".into(), json!({"id": id})));
                    }
                    if button(ui, pal, &label, false) {
                        out.push(("saved_connect".into(), json!({"id": id})));
                    }
                });
            });
        });
}

fn help_step(ui: &mut Ui, pal: &Palette, step: &Value, out: &mut Out) {
    if let Some(rights) = step["rights"].as_array() {
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 14,
                ..Default::default()
            })
            .show(ui, |ui| {
                egui::Grid::new("tror_forge_rights")
                    .num_columns(2)
                    .min_row_height(16.0)
                    .spacing([16.0, 2.0])
                    .show(ui, |ui| {
                        for right in rights {
                            let write = right[2].as_bool().unwrap_or(false);
                            ui.label(
                                RichText::new(right[0].as_str().unwrap_or_default())
                                    .size(12.0)
                                    .color(pal.text),
                            );
                            let color = if write { ok_color(ui) } else { pal.subtext };
                            ui.label(
                                RichText::new(right[1].as_str().unwrap_or_default())
                                    .size(12.0)
                                    .color(color),
                            );
                            ui.end_row();
                        }
                    });
            });
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(
            RichText::new(text(step, "text"))
                .size(12.5)
                .color(pal.subtext),
        );
        let link = text(step, "link");
        if !link.is_empty()
            && ui
                .link(RichText::new(&link).size(12.5).color(pal.accent))
                .clicked()
        {
            out.push(("link".into(), json!({"url": text(step, "url")})));
        }
        let after = text(step, "after");
        if !after.is_empty() {
            ui.label(RichText::new(after).size(12.5).color(pal.subtext));
        }
    });
}

pub(super) fn repos(ui: &mut Ui, pal: &Palette, key: u64, node: &Value, out: &mut Out) {
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(
            RichText::new(text(node, "account"))
                .size(12.0)
                .color(pal.subtext),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(6.0);
            menu_button(ui, pal, &list(node, "menu"), out);
            if icon_button(ui, pal, Icon::Refresh).clicked() {
                out.push(("refresh".into(), Value::Null));
            }
        });
    });
    let search_id = egui::Id::unique(("tror_forge_search", key));
    let mut search: String = ui.data(|d| d.get_temp(search_id)).unwrap_or_default();
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                crate::widgets::search_field(&mut search)
                    .id_salt(("tror_forge_search_field", key))
                    .hint_text(text(node, "search_hint"))
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                let current = node["filter"].as_u64().unwrap_or(0) as usize;
                for (index, filter) in list(node, "filters").iter().enumerate() {
                    if crate::widgets::chip(
                        ui,
                        pal,
                        index == current,
                        None,
                        filter.as_str().unwrap_or_default(),
                    )
                    .clicked()
                        && index != current
                    {
                        out.push(("filter".into(), json!({"index": index})));
                    }
                }
            });
            busy(ui, pal, node);
            notice(ui, pal, node);
        });
    ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
    let needle = search.trim().to_lowercase();
    let selected = text(node, "selected");
    let buttons = list(node, "buttons");
    let foot = text(node, "foot");
    let foot_id = egui::Id::unique(("tror_forge_repos_foot", key));
    let reserve: f32 = ui.data(|d| d.get_temp(foot_id)).unwrap_or(120.0);
    let height = (ui.available_height() - reserve).max(120.0);
    egui::ScrollArea::vertical()
        .id_salt(("tror_forge_repos", key))
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(10, 2))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let items: Vec<Value> = list(node, "items")
                        .into_iter()
                        .filter(|i| {
                            needle.is_empty() || text(i, "id").to_lowercase().contains(&needle)
                        })
                        .collect();
                    if items.is_empty() {
                        wrapped(ui, &text(node, "empty"), 12.5, pal.faint);
                    }
                    for item in &items {
                        repo_row(ui, pal, node, item, text(item, "id") == selected, out);
                        ui.add_space(4.0);
                    }
                });
        });
    let bottom = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            for item in &buttons {
                if wide_button(ui, pal, &text(item, "label"), false) {
                    out.push(("button".into(), json!({"id": text(item, "id")})));
                }
            }
            if !foot.is_empty() {
                wrapped(ui, &foot, 11.5, pal.faint);
            }
        });
    let measured = bottom.response.rect.height() + 4.0;
    if (measured - reserve).abs() > 1.0 {
        ui.data_mut(|d| d.insert_temp(foot_id, measured));
        ui.ctx().request_repaint();
    }
}

fn repo_row(ui: &mut Ui, pal: &Palette, node: &Value, item: &Value, open: bool, out: &mut Out) {
    let id = text(item, "id");
    let width = ui.available_width();
    let frame = egui::Frame::new()
        .fill(if open {
            pal.surface
        } else {
            Color32::TRANSPARENT
        })
        .stroke(Stroke::new(
            1.0,
            if open {
                pal.surface_hover
            } else {
                Color32::TRANSPARENT
            },
        ))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(10, 7));
    let backdrop = ui.painter().add(egui::Shape::Noop);
    let shown = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
        frame.show(ui, |ui| {
            ui.set_width(width - 22.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if item["private"].as_bool().unwrap_or(false) {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 14.0), Sense::hover());
                    lock(ui.painter(), rect.center(), pal.subtext);
                }
                let tags: Vec<(String, Color32)> = [
                    (text(item, "language"), pal.faint),
                    (text(item, "tag"), pal.accent),
                ]
                .into_iter()
                .filter(|(t, _)| !t.is_empty())
                .collect();
                let tags_w: f32 = tags
                    .iter()
                    .map(|(t, _)| {
                        ui.painter()
                            .layout_no_wrap(t.clone(), FontId::proportional(11.5), pal.faint)
                            .size()
                            .x
                            + 8.0
                    })
                    .sum();
                let room = ui.available_width() - tags_w - 4.0;
                line(ui, &text(item, "name"), 13.5, pal.text, room);
                for (tag, color) in tags {
                    ui.label(RichText::new(tag).size(11.5).color(color));
                }
            });
            let meta = text(item, "line");
            if !meta.is_empty() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let state = text(item, "state");
                    if !state.is_empty() {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(7.0, 13.0), Sense::hover());
                        ui.painter().circle_filled(
                            rect.center(),
                            3.0,
                            state_color(ui, pal, &state),
                        );
                    }
                    let room = ui.available_width();
                    line(ui, &meta, 12.0, pal.subtext, room);
                });
            }
            if open {
                let description = text(item, "description");
                if !description.is_empty() {
                    wrapped(ui, &description, 12.0, pal.subtext);
                }
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                    if button(ui, pal, &text(node, "open_label"), true) {
                        out.push(("open".into(), json!({"id": id})));
                    }
                    let remote = text(node, "remote_label");
                    if !remote.is_empty() && button(ui, pal, &remote, false) {
                        out.push(("remote".into(), json!({"id": id})));
                    }
                });
            }
        })
    });
    let response = shown
        .response
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text(item, "name")));
    if response.hovered() && !open {
        ui.painter().set(
            backdrop,
            egui::Shape::rect_filled(response.rect, 8.0, pal.surface.gamma_multiply(0.5)),
        );
    }
    if response.double_clicked() {
        out.push(("open".into(), json!({"id": id})));
    } else if response.clicked() && !open {
        out.push(("select".into(), json!({"id": id})));
    }
}

fn back(ui: &mut Ui, pal: &Palette, hint: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), Sense::click());
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint);
    if response.hovered() {
        ui.painter().rect_filled(rect, 6.0, pal.surface);
    }
    let c = rect.center();
    let stroke = Stroke::new(
        1.6,
        if response.hovered() {
            pal.text
        } else {
            pal.subtext
        },
    );
    ui.painter().line_segment(
        [c + egui::vec2(2.0, -5.0), c + egui::vec2(-3.0, 0.0)],
        stroke,
    );
    ui.painter().line_segment(
        [c + egui::vec2(-3.0, 0.0), c + egui::vec2(2.0, 5.0)],
        stroke,
    );
    response.clicked()
}

fn lock(painter: &egui::Painter, c: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    let body = egui::Rect::from_center_size(c + egui::vec2(0.0, 2.0), egui::vec2(9.0, 6.5));
    painter.rect_stroke(body, 1.5, stroke, egui::StrokeKind::Inside);
    let top = body.top();
    painter.line_segment(
        [egui::pos2(c.x - 2.5, top), egui::pos2(c.x - 2.5, top - 2.0)],
        stroke,
    );
    painter.line_segment(
        [egui::pos2(c.x + 2.5, top), egui::pos2(c.x + 2.5, top - 2.0)],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(c.x - 2.5, top - 2.0),
            egui::pos2(c.x + 2.5, top - 2.0),
        ],
        stroke,
    );
}

#[derive(Clone, Default)]
struct Tree {
    open: HashSet<String>,
    draft: String,
    target: Option<usize>,
    sent: u64,
}

pub(super) fn remote(ui: &mut Ui, pal: &Palette, key: u64, node: &Value, out: &mut Out) {
    let memory_id = egui::Id::unique(("tror_forge_tree", key));
    let mut memory: Tree = ui.data(|d| d.get_temp(memory_id)).unwrap_or_default();
    let sent = node["sent"].as_u64().unwrap_or(0);
    if sent > memory.sent {
        memory.draft.clear();
        memory.target = None;
        memory.sent = sent;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_space(4.0);
        if back(ui, pal, &text(node, "back_hint")) {
            out.push(("back".into(), Value::Null));
        }
        let room = ui.available_width() - 150.0;
        line(ui, &text(node, "repo"), 13.5, pal.text, room.max(40.0));
        ui.label(
            RichText::new(text(node, "tag"))
                .size(11.5)
                .color(pal.accent),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(6.0);
            if icon_button(ui, pal, Icon::Refresh).clicked() {
                out.push(("refresh".into(), Value::Null));
            }
            let branch = text(node, "branch");
            let chip = crate::widgets::chip(ui, pal, false, Some(Icon::Branch), &branch);
            egui::Popup::menu(&chip)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
                .show(|ui| {
                    ui.set_min_width(200.0);
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .show(ui, |ui| {
                            for name in list(node, "branches") {
                                let name = name.as_str().unwrap_or_default().to_owned();
                                if ui.selectable_label(name == branch, &name).clicked()
                                    && name != branch
                                {
                                    out.push(("branch".into(), json!({"name": name})));
                                }
                            }
                        });
                });
        });
    });
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 0))
        .show(ui, |ui| {
            busy(ui, pal, node);
            notice(ui, pal, node);
        });
    let queue = list(node, "queue");
    let commit_height = if queue.is_empty() {
        0.0
    } else {
        150.0 + 22.0 * queue.len().min(6) as f32
    };
    let height = (ui.available_height() - commit_height).max(140.0);
    let changed: HashSet<String> = queue.iter().map(|q| text(q, "path")).collect();
    let files: Vec<String> = list(node, "files")
        .iter()
        .filter_map(|f| f.as_str().map(str::to_owned))
        .collect();
    egui::ScrollArea::vertical()
        .id_salt(("tror_forge_files", key))
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    tree_rows(
                        ui,
                        pal,
                        &files,
                        &changed,
                        &mut memory.open,
                        node,
                        out,
                    );
                    if files.is_empty() {
                        wrapped(ui, &text(node, "empty"), 12.5, pal.faint);
                    }
                });
        });
    if !queue.is_empty() {
        commit_area(ui, pal, key, node, &queue, &mut memory, out);
    }
    ui.data_mut(|d| d.insert_temp(memory_id, memory));
}

pub(super) fn repository_files(ui: &mut Ui, pal: &Palette, key: u64, node: &Value, out: &mut Out) {
    let id = egui::Id::unique(("forge_browser", key, text(node, "root")));
    let mut memory: Tree = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let queue = list(node, "queue");
    if node["tab"] == "changes" {
        let sent = node["sent"].as_u64().unwrap_or_default();
        if sent != memory.sent {
            memory.draft.clear();
            memory.target = None;
            memory.sent = sent;
        }
        if queue.is_empty() {
            ui.weak(tr!("Нет изменений"));
        } else {
            commit_area(ui, pal, key, node, &queue, &mut memory, out);
        }
    } else {
        let paths: Vec<_> = list(node, "files").iter().filter_map(|f| f.as_str().map(str::to_owned)).collect();
        let changed = queue.iter().map(|f| text(f, "path")).collect();
        if paths.is_empty() {
            ui.weak(tr!("Файлов нет"));
        }
        tree_rows(ui, pal, &paths, &changed, &mut memory.open, node, out);
    }
    ui.data_mut(|d| d.insert_temp(id, memory));
}

fn tree_rows(
    ui: &mut Ui,
    pal: &Palette,
    files: &[String],
    changed: &HashSet<String>,
    open: &mut HashSet<String>,
    node: &Value,
    out: &mut Out,
) {
    let mut shown_dirs: Vec<String> = Vec::new();
    let mut hidden: Option<String> = None;
    for path in files {
        if let Some(prefix) = &hidden {
            if path.starts_with(prefix.as_str()) {
                continue;
            }
            hidden = None;
        }
        let parts: Vec<&str> = path.split('/').collect();
        for depth in 0..parts.len().saturating_sub(1) {
            let dir = parts[..=depth].join("/");
            if shown_dirs.contains(&dir) {
                continue;
            }
            shown_dirs.retain(|d| dir.starts_with(&format!("{d}/")));
            shown_dirs.push(dir.clone());
            let is_open = open.contains(&dir);
            let inside = changed.iter().any(|c| c.starts_with(&format!("{dir}/")));
            if tree_row(ui, pal, depth, parts[depth], true, is_open, inside, "").clicked() {
                if is_open {
                    open.remove(&dir);
                } else {
                    open.insert(dir.clone());
                }
            }
            if !is_open {
                hidden = Some(format!("{dir}/"));
                break;
            }
        }
        if hidden
            .as_ref()
            .is_some_and(|h| path.starts_with(h.as_str()))
        {
            continue;
        }
        let depth = parts.len() - 1;
        let mark = changed.contains(path);
        let response = tree_row(
            ui,
            pal,
            depth,
            parts[depth],
            false,
            false,
            mark,
            if mark { node["changed_label"].as_str().unwrap_or_default() } else { "" },
        );
        if node["tabs"].is_array() {
            response.context_menu(|ui| {
                if ui.button(tr!("История файла")).clicked() {
                    out.push(("history_file".into(), json!({"path":path})));
                    ui.close();
                }
            });
        }
        if response.clicked() {
            out.push(("open".into(), json!({"path": path})));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn tree_row(
    ui: &mut Ui,
    pal: &Palette,
    depth: usize,
    name: &str,
    dir: bool,
    is_open: bool,
    mark: bool,
    note: &str,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TreeItem, true, name));
    if response.hovered() {
        ui.painter().rect_filled(rect, 5.0, pal.surface);
    }
    let x = rect.left() + 6.0 + depth as f32 * 14.0;
    if dir {
        crate::widgets::chevron(
            ui.painter(),
            egui::pos2(x + 4.0, rect.center().y),
            is_open,
            pal.subtext,
        );
    }
    paint_icon(
        ui.painter(),
        egui::pos2(x + 18.0, rect.center().y),
        dir,
        name,
        pal,
    );
    let note_w = if note.is_empty() {
        0.0
    } else {
        ui.painter()
            .layout_no_wrap(note.to_owned(), FontId::proportional(11.0), pal.warn)
            .size()
            .x
            + 10.0
    };
    let clip = egui::Rect::from_min_max(
        egui::pos2(x + 30.0, rect.top()),
        egui::pos2(rect.right() - note_w - 4.0, rect.bottom()),
    );
    crate::widgets::row_name(ui, clip, name, if mark { pal.warn } else { pal.text });
    if !note.is_empty() {
        ui.painter().text(
            egui::pos2(rect.right() - 6.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            note,
            FontId::proportional(11.0),
            pal.warn,
        );
    }
    response
}

fn commit_area(
    ui: &mut Ui,
    pal: &Palette,
    key: u64,
    node: &Value,
    queue: &[Value],
    memory: &mut Tree,
    out: &mut Out,
) {
    let y = ui.cursor().top();
    ui.painter()
        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, pal.border));
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                RichText::new(text(node, "queue_title"))
                    .size(12.0)
                    .color(pal.subtext)
                    .strong(),
            );
            for item in queue.iter().take(if node["tabs"].is_array() { queue.len() } else { 6 }) {
                let path = text(item, "path");
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::click());
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.hovered() {
                    ui.painter().rect_filled(rect, 5.0, pal.surface);
                }
                ui.painter().text(
                    egui::pos2(rect.left() + 8.0, rect.center().y),
                    egui::Align2::CENTER_CENTER,
                    text(item, "code"),
                    FontId::monospace(11.5),
                    pal.warn,
                );
                let clip =
                    egui::Rect::from_min_max(egui::pos2(rect.left() + 20.0, rect.top()), rect.max);
                crate::widgets::row_name(ui, clip, &path, pal.text);
                if node["tabs"].is_array() {
                    response.context_menu(|ui| {
                        if ui.button(tr!("Показать изменения")).clicked() {
                            out.push(("queued_diff".into(), json!({"path":path})));
                            ui.close();
                        }
                    });
                }
                if response.clicked() {
                    out.push(("open".into(), json!({"path": path})));
                }
            }
            if queue.len() > 6 && !node["tabs"].is_array() {
                ui.label(
                    RichText::new(tf!("и ещё {}", "and {} more", queue.len() - 6))
                        .size(11.5)
                        .color(pal.faint),
                );
            }
            ui.add(
                TextEdit::singleline(&mut memory.draft)
                    .id_salt(("tror_forge_message", key))
                    .hint_text(text(node, "message_hint"))
                    .desired_width(f32::INFINITY),
            );
            let targets = list(node, "targets");
            let mut target = memory
                .target
                .unwrap_or(node["target"].as_u64().unwrap_or(0) as usize);
            for (index, label) in targets.iter().enumerate() {
                ui.radio_value(&mut target, index, label.as_str().unwrap_or_default());
            }
            memory.target = Some(target);
            let working = !text(node, "busy").is_empty();
            let send = ui
                .add_enabled_ui(!working, |ui| {
                    wide_button(ui, pal, &text(node, "commit_label"), true)
                })
                .inner;
            if send && !working {
                out.push((
                    "commit".into(),
                    json!({"message": memory.draft.trim(), "target": target}),
                ));
            }
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(text(node, "discard_label"))
                            .size(12.0)
                            .color(pal.subtext),
                    )
                    .frame(false),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                out.push(("discard".into(), Value::Null));
            }
        });
}

pub(super) fn repo_header(ui: &mut Ui, pal: &Palette, repo: &Value, out: &mut Out) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if repo["back"].as_bool().unwrap_or(false) && back(ui, pal, &text(repo, "back_hint")) {
            out.push(("back".into(), Value::Null));
        }
        let note = text(repo, "note");
        let note_w = ui
            .painter()
            .layout_no_wrap(note.clone(), FontId::proportional(11.5), pal.faint)
            .size()
            .x;
        let room = ui.available_width() - note_w - 40.0;
        line(ui, &text(repo, "name"), 13.5, pal.text, room);
        ui.label(RichText::new(note).size(11.5).color(pal.faint));
        let web = text(repo, "web_hint");
        if !web.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::widgets::icon_hint(ui, pal, Icon::Open, &web).clicked() {
                    out.push(("web".into(), Value::Null));
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn render(
        width: f32,
        spec: Value,
        view: fn(&mut Ui, &Palette, u64, &Value, &mut Out),
    ) -> Harness<'static, Out> {
        let pal = crate::theme::palette(true, 0, &Default::default());
        let mut harness = Harness::builder()
            .with_size(egui::vec2(width, 760.0))
            .build_ui_state(
                move |ui, out: &mut Out| view(ui, &pal, 7, &spec, out),
                Vec::new(),
            );
        harness.run_steps(3);
        harness
    }

    #[test]
    fn connect_screen_saves_token_through_the_host() {
        let spec = json!({
            "type": "connect", "title": "Подключите GitHub или GitLab", "forges": ["GitHub", "GitLab"],
            "forge": 0, "secret": "github_token", "label": "Токен доступа", "button": "Подключить",
            "help_title": "Где взять токен",
            "help": [{"text": "1. Откройте ", "link": "страницу", "url": "https://github.com", "after": "."},
                     {"rights": [["Contents", "чтение и запись", true], ["Metadata", "чтение", false]]}],
            "local_title": "Уже есть копия?", "local_button": "Открыть папку с репозиторием",
            "footer": "Git на компьютере: найден", "back": true, "back_hint": "К списку репозиториев",
            "saved_title": "Сохранённые подключения", "new_title": "Или новый токен",
            "saved_button": "Войти", "remove_hint": "Удалить токен",
            "saved": [{"id": "github_token:2", "label": "Jozef2J", "note": "GitHub"}]
        });
        let mut harness = render(300.0, spec, connect);
        harness.get_by_label("Contents");
        harness
            .get_all_by_label("К списку репозиториев")
            .last()
            .unwrap()
            .click();
        harness.run_steps(2);
        assert!(harness.state().iter().any(|(id, _)| id == "back"));
        harness.get_by_label("Войти").click();
        harness.run_steps(2);
        assert!(
            harness
                .state()
                .iter()
                .any(|(id, v)| id == "saved_connect" && v["id"] == "github_token:2")
        );
        harness.get_by_label("Удалить токен").click();
        harness.run_steps(2);
        assert!(
            harness
                .state()
                .iter()
                .any(|(id, v)| id == "saved_remove" && v["id"] == "github_token:2")
        );
        harness.get_by_label("GitLab").click();
        harness.run_steps(2);
        assert!(
            harness
                .state()
                .iter()
                .any(|(id, v)| id == "forge" && v["index"] == 1)
        );
        harness.get_by_label("Подключить").click();
        harness.run_steps(2);
        assert!(!harness.state().iter().any(|(id, _)| id == "secret"));
        harness.get_by_label("страницу").click();
        harness.run_steps(2);
        assert!(
            harness
                .state()
                .iter()
                .any(|(id, v)| id == "link" && v["url"] == "https://github.com")
        );
    }

    #[test]
    fn repos_filter_by_search_and_open_selected() {
        let spec = json!({
            "type": "repos", "account": "Jozef2J · GitHub", "filters": ["Все · 2", "Мои"], "filter": 0,
            "search_hint": "Найти репозиторий", "selected": "Jozef2J/tror", "open_label": "Открыть",
            "remote_label": "Править на GitHub", "empty": "Репозиториев не найдено",
            "items": [
                {"id": "Jozef2J/tror", "name": "tror", "language": "Rust", "tag": "на диске", "line": "Запросов: 1 · 04.12.2026", "state": "ok"},
                {"id": "Jozef2J/trorpad-plugins-with-a-very-long-name", "name": "trorpad-plugins-with-a-very-long-name", "private": true, "line": "Запросов: 0"}
            ],
            "buttons": [{"id": "clone_url", "label": "Клонировать по адресу…"}],
            "foot": "«Открыть» скачивает копию в папку при первом открытии."
        });
        let mut harness = render(280.0, spec, repos);
        harness.get_by_label("Править на GitHub").click();
        harness.run_steps(2);
        assert!(
            harness
                .state()
                .iter()
                .any(|(id, v)| id == "remote" && v["id"] == "Jozef2J/tror")
        );
        harness.get_by_label("Клонировать по адресу…").click();
        harness.run_steps(2);
        assert!(
            harness
                .state()
                .iter()
                .any(|(id, v)| id == "button" && v["id"] == "clone_url")
        );
    }

    #[test]
    fn remote_tree_opens_files_and_sends_queue() {
        let spec = json!({
            "type": "remote", "repo": "Jozef2J/tror", "tag": "на GitHub", "branch": "main", "branches": ["main"],
            "files": ["docs/index.html", "src/app/mod.rs", "README.md"], "changed_label": "изменён",
            "queue": [{"path": "README.md", "code": "M"}], "queue_title": "Не отправлено · 1 файл",
            "message_hint": "Сообщение коммита", "targets": ["В ветку main", "Новая ветка и запрос на слияние"],
            "target": 1, "commit_label": "Зафиксировать на GitHub", "discard_label": "Отменить правки"
        });
        let mut harness = render(300.0, spec, remote);
        harness.get_by_label("docs");
        assert!(harness.query_by_label("index.html").is_none());
        harness.get_by_label("Зафиксировать на GitHub").click();
        harness.run_steps(2);
        assert!(
            harness
                .state()
                .iter()
                .any(|(id, v)| id == "commit" && v["target"] == 1)
        );
    }

    #[test]
    fn tabs_fit_a_narrow_panel() {
        let items = vec![
            json!({"id": "changes", "label": "Изменения", "count": 3}),
            json!({"id": "pulls", "label": "Запросы", "count": 12}),
            json!({"id": "issues", "label": "Задачи", "count": 4}),
            json!({"id": "runs", "label": "Сборки", "dot": "pending"}),
        ];
        for width in [220.0, 360.0] {
            let pal = crate::theme::palette(true, 0, &Default::default());
            let list = items.clone();
            let mut harness = Harness::builder()
                .with_size(egui::vec2(width, 80.0))
                .build_ui_state(
                    move |ui, out: &mut Out| {
                        tabs(ui, &pal, &list, "pulls", out);
                        let used = ui.min_rect().width();
                        assert!(used <= ui.max_rect().width() + 1.0, "{used}");
                    },
                    Vec::new(),
                );
            harness.run_steps(2);
        }
    }
}
