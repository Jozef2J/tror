use eframe::egui::{
    self, Color32, FontId, Key, Modifiers, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
    text::{LayoutJob, TextFormat},
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

use crate::theme::Palette;
use crate::widgets::{Icon, icon_button, paint_icon};

pub(in crate::app) struct Activity {
    pub at: f64,
    pub who: String,
    pub title: String,
    pub detail: String,
    pub diff: bool,
    pub declined: bool,
}

#[derive(Clone, Default)]
struct Memory {
    ready: bool,
    seen: HashMap<String, f64>,
    draft: String,
    queued: Vec<String>,
    history: bool,
    open: HashSet<String>,
    composer: f32,
}

fn text(node: &Value, key: &str) -> String {
    node[key].as_str().unwrap_or_default().to_owned()
}

fn tint(color: Color32, alpha: f32) -> Color32 {
    color.gamma_multiply(alpha)
}

pub(super) fn show(
    ui: &mut Ui,
    pal: &Palette,
    key: u64,
    node: &Value,
    feed: &[Activity],
    out: &mut Vec<(String, Value)>,
) {
    let id = egui::Id::unique(("tror_chat", key));
    let now = ui.input(|i| i.time);
    let mut memory: Memory = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let messages = node["messages"].as_array().cloned().unwrap_or_default();
    for message in &messages {
        let mid = text(message, "id");
        let at = if memory.ready { now } else { f64::NEG_INFINITY };
        memory.seen.entry(mid).or_insert(at);
    }
    if !memory.ready {
        memory.ready = true;
        memory.composer = 96.0;
    }
    let busy = node["busy"]
        .as_str()
        .filter(|b| !b.is_empty())
        .map(str::to_owned);
    memory.queued.retain(|q| {
        !messages
            .iter()
            .any(|m| m["role"] == "user" && text(m, "text").trim() == q.trim())
    });
    let mut animating = busy.is_some();
    let full = ui.available_rect_before_wrap();
    ui.scope_builder(egui::UiBuilder::new().max_rect(full), |ui| {
        ui.set_min_size(full.size());
        header(ui, pal, node, &mut memory, out);
        let list = (full.bottom() - ui.cursor().top() - memory.composer - 10.0).max(80.0);
        ScrollArea::vertical()
            .id_salt(("tror_chat_list", key, memory.history))
            .stick_to_bottom(true)
            .auto_shrink(false)
            .max_height(list)
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if memory.history {
                            history(ui, pal, node, &mut memory, out);
                            return;
                        }
                        let agents = node["agents"].as_bool().unwrap_or(false);
                        let mut feed_at = 0;
                        let entries = if agents { feed } else { &[] };
                        if messages.is_empty() && entries.is_empty() && busy.is_none() {
                            empty(ui, pal, node, out);
                        }
                        for message in &messages {
                            let at = memory
                                .seen
                                .get(&text(message, "id"))
                                .copied()
                                .unwrap_or(now);
                            while feed_at < entries.len() && entries[feed_at].at <= at {
                                animating |=
                                    activity(ui, pal, &entries[feed_at], now, &mut memory.open);
                                feed_at += 1;
                            }
                            animating |=
                                bubble(ui, pal, message, at, now, node["editable"] != false, out);
                        }
                        for entry in &entries[feed_at..] {
                            animating |= activity(ui, pal, entry, now, &mut memory.open);
                        }
                        for queued in &memory.queued {
                            ui.scope(|ui| {
                                ui.set_opacity(0.55);
                                user_bubble(ui, pal, queued, "");
                            });
                        }
                        if let Some(label) = &busy {
                            thinking(ui, pal, label, now);
                        }
                    });
            });
        let top = ui.cursor().top();
        composer(ui, pal, key, node, busy.is_some(), &mut memory, out);
        memory.composer = ui.cursor().top() - top;
    });
    ui.data_mut(|d| d.insert_temp(id, memory));
    if animating {
        ui.ctx().request_repaint();
    }
}

fn header(
    ui: &mut Ui,
    pal: &Palette,
    node: &Value,
    memory: &mut Memory,
    out: &mut Vec<(String, Value)>,
) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let title = if memory.history {
                    tr!("История").to_owned()
                } else {
                    text(node, "title")
                };
                ui.add(egui::Label::new(RichText::new(title).strong().color(pal.text)).truncate());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if node["history"].is_array() && icon_button(ui, pal, Icon::History).clicked() {
                        memory.history = !memory.history;
                    }
                    if crate::widgets::icon_hint(ui, pal, Icon::Plus, tr!("Новый разговор"))
                        .clicked()
                    {
                        memory.history = false;
                        memory.queued.clear();
                        out.push(("new".into(), Value::Null));
                    }
                });
            });
        });
    let y = ui.cursor().top();
    ui.painter()
        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, pal.border));
}

fn history(
    ui: &mut Ui,
    pal: &Palette,
    node: &Value,
    memory: &mut Memory,
    out: &mut Vec<(String, Value)>,
) {
    let items = node["history"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        ui.label(RichText::new(tr!("Прошлых разговоров пока нет")).color(pal.subtext));
    }
    for item in items {
        let response = ui
            .scope(|ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(text(&item, "title")).color(pal.text));
                ui.label(RichText::new(text(&item, "note")).small().color(pal.faint));
                ui.add_space(4.0);
            })
            .response
            .interact(Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.hovered() {
            ui.painter()
                .rect_filled(response.rect.expand(4.0), 6.0, tint(pal.surface, 0.6));
        }
        if response.clicked() {
            memory.history = false;
            out.push(("history".into(), json!({"id": text(&item, "id")})));
        }
    }
}

fn empty(ui: &mut Ui, pal: &Palette, node: &Value, out: &mut Vec<(String, Value)>) {
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), Sense::hover());
        spark(ui.painter(), rect.center(), 9.0, 0.0, pal.accent);
        ui.add_space(8.0);
        ui.label(RichText::new(text(node, "empty")).color(pal.subtext));
        ui.add_space(12.0);
        for suggestion in node["suggestions"].as_array().cloned().unwrap_or_default() {
            let button =
                egui::Button::new(RichText::new(text(&suggestion, "label")).color(pal.text))
                    .fill(pal.crust)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(8.0);
            if ui.add(button).clicked() {
                out.push(("suggest".into(), json!({"id": text(&suggestion, "id")})));
            }
            ui.add_space(4.0);
        }
    });
}

fn appear(ui: &mut Ui, at: f64, now: f64) -> f32 {
    let t = ((now - at) / 0.25).clamp(0.0, 1.0) as f32;
    let t = 1.0 - (1.0 - t).powi(3);
    ui.add_space((1.0 - t) * 8.0);
    ui.set_opacity(t);
    t
}

fn user_bubble(ui: &mut Ui, pal: &Palette, body: &str, note: &str) {
    ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
        let width = ui.available_width() * 0.85;
        egui::Frame::new()
            .fill(pal.crust)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_max_width(width);
                ui.add(egui::Label::new(RichText::new(body).color(pal.text)).wrap());
            });
        if !note.is_empty() {
            ui.label(RichText::new(note).small().color(pal.faint));
        }
    });
}

fn bubble(
    ui: &mut Ui,
    pal: &Palette,
    message: &Value,
    at: f64,
    now: f64,
    editable: bool,
    out: &mut Vec<(String, Value)>,
) -> bool {
    let role = text(message, "role");
    let body = text(message, "text");
    let note = text(message, "note");
    let mut moving = false;
    ui.scope(|ui| {
        moving = appear(ui, at, now) < 1.0;
        match role.as_str() {
            "user" => user_bubble(ui, pal, &body, &note),
            "error" => {
                ui.horizontal_wrapped(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 14.0), Sense::hover());
                    ui.painter().circle_filled(rect.center(), 3.0, pal.warn);
                    ui.add(egui::Label::new(RichText::new(&body).color(pal.warn)).wrap());
                });
            }
            _ => {
                let duration = (body.chars().count() as f64 / 1800.0).clamp(0.3, 1.2);
                let shown = ((now - at) / duration).clamp(0.0, 1.0);
                moving |= shown < 1.0;
                let cut = (body.chars().count() as f64 * shown) as usize;
                let visible: String = body.chars().take(cut).collect();
                markdown(ui, pal, &visible, &body, editable, out);
                if !note.is_empty() && shown >= 1.0 {
                    ui.label(RichText::new(&note).small().color(pal.faint));
                }
            }
        }
    });
    ui.add_space(12.0);
    moving
}

fn activity(
    ui: &mut Ui,
    pal: &Palette,
    entry: &Activity,
    now: f64,
    open: &mut HashSet<String>,
) -> bool {
    let key = format!("{}:{}", entry.at, entry.title);
    let mut moving = false;
    ui.scope(|ui| {
        moving = appear(ui, entry.at, now) < 1.0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 16.0), Sense::hover());
            let color = if entry.declined { pal.warn } else { pal.accent };
            ui.painter().circle_filled(rect.center(), 3.5, color);
            ui.label(RichText::new(&entry.who).strong().color(pal.text));
            ui.label(RichText::new(&entry.title).color(pal.subtext));
            if !entry.detail.is_empty() {
                let shown = open.contains(&key);
                let glyph = if shown { Icon::Up } else { Icon::Down };
                if icon_button(ui, pal, glyph).clicked() {
                    if shown {
                        open.remove(&key);
                    } else {
                        open.insert(key.clone());
                    }
                }
            }
        });
        if open.contains(&key) {
            egui::Frame::new()
                .fill(pal.mantle)
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(8.0)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let lines: Vec<&str> = entry
                        .detail
                        .lines()
                        .filter(|l| {
                            !(entry.diff && (l.starts_with("--- ") || l.starts_with("+++ ")))
                        })
                        .collect();
                    let shown = lines
                        .iter()
                        .take(60)
                        .copied()
                        .collect::<Vec<_>>()
                        .join("\n");
                    if entry.diff {
                        ui.add(egui::Label::new(diff_job(&shown, pal)).wrap());
                    } else {
                        ui.add(
                            egui::Label::new(RichText::new(&shown).monospace().color(pal.subtext))
                                .wrap(),
                        );
                    }
                    if lines.len() > 60 {
                        ui.label(
                            RichText::new(tf!(
                                "… ещё строк: {}",
                                "… {} more lines",
                                lines.len() - 60
                            ))
                            .small()
                            .color(pal.faint),
                        );
                    }
                });
        }
    });
    ui.add_space(10.0);
    moving
}

pub(super) fn spark(painter: &egui::Painter, c: Pos2, r: f32, turn: f32, color: Color32) {
    for i in 0..6 {
        let angle = turn + i as f32 * std::f32::consts::PI / 3.0;
        let dir = egui::vec2(angle.cos(), angle.sin());
        painter.line_segment([c + dir * r * 0.25, c + dir * r], Stroke::new(2.0, color));
    }
}

fn thinking(ui: &mut Ui, pal: &Palette, label: &str, now: f64) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
        spark(
            ui.painter(),
            rect.center(),
            7.0,
            (now * 2.2) as f32,
            pal.accent,
        );
        let mut job = LayoutJob::default();
        let count = label.chars().count().max(1) as f32;
        let wave = ((now * 0.9) % 1.6) as f32 / 1.6 * (count + 8.0) - 4.0;
        for (i, ch) in label.chars().enumerate() {
            let near = (1.0 - ((i as f32 - wave).abs() / 4.0)).clamp(0.0, 1.0);
            let color = pal.faint.lerp_to_gamma(pal.text, near);
            job.append(
                &ch.to_string(),
                0.0,
                TextFormat::simple(FontId::proportional(13.5), color),
            );
        }
        ui.label(job);
    });
}

fn chip(ui: &mut Ui, pal: &Palette, item: &Value) -> bool {
    let on = item["on"].as_bool().unwrap_or(false);
    let label = text(item, "label");
    let file = text(item, "icon") == "file";
    let galley = ui.painter().layout_no_wrap(
        label.clone(),
        FontId::proportional(12.0),
        if on { pal.accent } else { pal.subtext },
    );
    let size = egui::vec2(galley.size().x + 30.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let glow = ui.ctx().animate_bool(response.id, on);
    let fill = if response.hovered() {
        pal.surface
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    if glow > 0.0 {
        ui.painter()
            .rect_filled(rect, 6.0, tint(pal.accent, 0.18 * glow));
    }
    let icon = egui::pos2(rect.left() + 13.0, rect.center().y);
    if file {
        paint_icon(ui.painter(), icon, false, &label, pal);
    } else {
        let color = if on { pal.accent } else { pal.subtext };
        let stroke = Stroke::new(1.3, color);
        ui.painter().line_segment(
            [icon + egui::vec2(0.0, -5.0), icon + egui::vec2(0.0, 5.0)],
            stroke,
        );
        ui.painter().line_segment(
            [icon + egui::vec2(-2.5, -5.0), icon + egui::vec2(2.5, -5.0)],
            stroke,
        );
        ui.painter().line_segment(
            [icon + egui::vec2(-2.5, 5.0), icon + egui::vec2(2.5, 5.0)],
            stroke,
        );
    }
    ui.painter().galley(
        egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0),
        galley,
        pal.text,
    );
    response.clicked()
}

fn send_button(ui: &mut Ui, pal: &Palette, ready: bool, review: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), Sense::click());
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if review {
            tr!("Проверить запрос (Enter)")
        } else {
            tr!("Отправить (Enter)")
        });
    let lift = ui.ctx().animate_bool(response.id, response.hovered());
    let fill = if ready { pal.accent } else { pal.surface };
    ui.painter().circle_filled(rect.center(), 12.0 + lift, fill);
    let color = if ready { pal.base } else { pal.faint };
    let c = rect.center();
    let stroke = Stroke::new(1.8, color);
    ui.painter().line_segment(
        [c + egui::vec2(0.0, 5.0), c + egui::vec2(0.0, -5.0)],
        stroke,
    );
    ui.painter().line_segment(
        [c + egui::vec2(-4.0, -1.0), c + egui::vec2(0.0, -5.0)],
        stroke,
    );
    ui.painter().line_segment(
        [c + egui::vec2(4.0, -1.0), c + egui::vec2(0.0, -5.0)],
        stroke,
    );
    response.clicked()
}

fn composer(
    ui: &mut Ui,
    pal: &Palette,
    key: u64,
    node: &Value,
    busy: bool,
    memory: &mut Memory,
    out: &mut Vec<(String, Value)>,
) {
    let edit_id = egui::Id::unique(("tror_chat_input", key));
    let focused = ui.memory(|m| m.has_focus(edit_id));
    let enter = focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    let enabled = node["enabled"] != false;
    let mut send = enter && enabled;
    egui::Frame::new()
        .outer_margin(egui::Margin::symmetric(8, 6))
        .fill(pal.crust)
        .stroke(Stroke::new(
            1.0,
            if focused {
                tint(pal.accent, 0.7)
            } else {
                pal.border
            },
        ))
        .corner_radius(10.0)
        .inner_margin(egui::Margin {
            left: 10,
            right: 6,
            top: 8,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let hint = if busy {
                text(node, "busy_placeholder")
            } else {
                text(node, "placeholder")
            };
            ScrollArea::vertical()
                .max_height(170.0)
                .id_salt(("tror_chat_draft", key))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut memory.draft)
                            .id(edit_id)
                            .frame(egui::Frame::NONE)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .hint_text(RichText::new(hint).color(pal.faint))
                            .text_color(pal.text),
                    );
                });
            let chips = node["chips"].as_array().cloned().unwrap_or_default();
            let measure = |label: String, size: f32| {
                ui.painter()
                    .layout_no_wrap(label, FontId::proportional(size), pal.text)
                    .size()
                    .x
            };
            let needed: f32 = chips
                .iter()
                .map(|c| measure(text(c, "label"), 12.0) + 34.0)
                .sum::<f32>()
                + measure(text(&node["model"], "label"), 11.5)
                + 70.0;
            let one_row = needed <= ui.available_width();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for item in &chips {
                    if ui
                        .add_enabled_ui(item["disabled"] != true, |ui| chip(ui, pal, item))
                        .inner
                    {
                        out.push(("chip".into(), json!({"id": text(item, "id")})));
                    }
                }
                if one_row {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if send_button(
                            ui,
                            pal,
                            enabled && !memory.draft.trim().is_empty(),
                            node["review"] == true,
                        ) {
                            send = true;
                        }
                        model(ui, pal, key, node, out);
                    });
                }
            });
            if !one_row {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 28.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if send_button(
                            ui,
                            pal,
                            enabled && !memory.draft.trim().is_empty(),
                            node["review"] == true,
                        ) {
                            send = true;
                        }
                        model(ui, pal, key, node, out);
                    },
                );
            }
        });
    if enabled && send && !memory.draft.trim().is_empty() {
        let draft = std::mem::take(&mut memory.draft);
        if busy {
            memory.queued.push(draft.trim().to_owned());
        }
        out.push(("send".into(), json!({"text": draft.trim()})));
        ui.memory_mut(|m| m.request_focus(edit_id));
    }
}

fn model(ui: &mut Ui, pal: &Palette, key: u64, node: &Value, out: &mut Vec<(String, Value)>) {
    let current = &node["model"];
    if current.is_null() {
        return;
    }
    let label = text(current, "label");
    let response = ui
        .add(
            egui::Button::new(
                RichText::new(format!("{label}  ⌄"))
                    .small()
                    .color(pal.subtext),
            )
            .frame(false),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    egui::Popup::menu(&response)
        .align(egui::RectAlign::TOP_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .id(egui::Id::unique(("tror_chat_model", key)))
        .show(|ui| {
            ui.set_min_width(220.0);
            let mut group = String::new();
            for option in current["options"].as_array().cloned().unwrap_or_default() {
                let name = text(&option, "group");
                if name != group {
                    if !group.is_empty() {
                        ui.add_space(4.0);
                    }
                    ui.label(RichText::new(&name).small().color(pal.faint));
                    group = name;
                }
                let value = text(&option, "value");
                let chosen = value == text(current, "value");
                if ui
                    .selectable_label(chosen, text(&option, "label"))
                    .clicked()
                {
                    out.push(("model".into(), json!({"value": value})));
                }
            }
            ui.separator();
            if ui
                .selectable_label(false, tr!("Обновить список моделей"))
                .clicked()
            {
                out.push(("models".into(), Value::Null));
            }
        });
}

fn inline(job: &mut LayoutJob, line: &str, pal: &Palette, size: f32, strong: bool) {
    let base = TextFormat {
        font_id: FontId::proportional(size),
        color: pal.text,
        ..Default::default()
    };
    let mut bold = strong;
    let mut italic = false;
    let mut rest = line;
    let mut plain = String::new();
    let flush = |job: &mut LayoutJob, plain: &mut String, bold: bool, italic: bool| {
        if !plain.is_empty() {
            let mut format = base.clone();
            if bold {
                format.font_id = FontId::new(size, crate::theme::medium());
            }
            format.italics = italic;
            job.append(plain, 0.0, format);
            plain.clear();
        }
    };
    while let Some(ch) = rest.chars().next() {
        if rest.starts_with("**") {
            flush(job, &mut plain, bold, italic);
            bold = !bold;
            rest = &rest[2..];
        } else if ch == '`'
            && let Some(end) = rest[1..].find('`')
        {
            flush(job, &mut plain, bold, italic);
            let code = &rest[1..1 + end];
            job.append(
                code,
                2.0,
                TextFormat {
                    font_id: FontId::monospace(size - 1.0),
                    color: pal.text,
                    background: pal.crust,
                    ..Default::default()
                },
            );
            job.append(" ", 0.0, base.clone());
            rest = &rest[end + 2..];
        } else if (ch == '*' || ch == '_')
            && rest.len() > 1
            && !rest[1..].starts_with(' ')
            && (italic || rest[1..].contains(ch))
        {
            flush(job, &mut plain, bold, italic);
            italic = !italic;
            rest = &rest[1..];
        } else if ch == '['
            && let Some(close) = rest.find("](")
            && let Some(end) = rest[close..].find(')')
        {
            flush(job, &mut plain, bold, italic);
            job.append(
                &rest[1..close],
                0.0,
                TextFormat {
                    color: pal.accent,
                    underline: Stroke::new(1.0, tint(pal.accent, 0.6)),
                    ..base.clone()
                },
            );
            rest = &rest[close + end + 1..];
        } else {
            plain.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    flush(job, &mut plain, bold, italic);
}

fn paragraph(ui: &mut Ui, pal: &Palette, line: &str, size: f32, strong: bool) {
    let mut job = LayoutJob::default();
    inline(&mut job, line, pal, size, strong);
    job.wrap.max_width = ui.available_width();
    ui.add(egui::Label::new(job).wrap());
}

fn markdown(
    ui: &mut Ui,
    pal: &Palette,
    visible: &str,
    full: &str,
    editable: bool,
    out: &mut Vec<(String, Value)>,
) {
    let blocks: Vec<(String, String)> = blocks(full);
    let mut code: Option<(String, String)> = None;
    let mut index = 0;
    ui.spacing_mut().item_spacing.y = 4.0;
    for line in visible.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            match code.take() {
                Some((lang, body)) => {
                    code_block(ui, pal, &body, &lang, blocks.get(index), editable, out);
                    index += 1;
                }
                None => {
                    code = Some((
                        trimmed.trim_start_matches('`').trim().to_owned(),
                        String::new(),
                    ))
                }
            }
            continue;
        }
        if let Some((_, body)) = &mut code {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(line);
            continue;
        }
        if trimmed.is_empty() {
            ui.add_space(4.0);
        } else if let Some(title) = trimmed
            .strip_prefix("### ")
            .or(trimmed.strip_prefix("## "))
            .or(trimmed.strip_prefix("# "))
        {
            ui.add_space(4.0);
            paragraph(ui, pal, title, 14.5, true);
        } else if let Some(item) = trimmed.strip_prefix("- ").or(trimmed.strip_prefix("* ")) {
            bullet(ui, pal, "•", item, line.len() - trimmed.len());
        } else if let Some((number, item)) = trimmed
            .split_once(". ")
            .filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        {
            bullet(
                ui,
                pal,
                &format!("{number}."),
                item,
                line.len() - trimmed.len(),
            );
        } else if trimmed.starts_with("---") {
            ui.separator();
        } else {
            paragraph(ui, pal, trimmed, 13.5, false);
        }
    }
    if let Some((lang, body)) = code {
        code_block(ui, pal, &body, &lang, None, editable, out);
    }
}

fn bullet(ui: &mut Ui, pal: &Palette, mark: &str, item: &str, indent: usize) {
    ui.horizontal_top(|ui| {
        ui.add_space(4.0 + indent.min(8) as f32 * 4.0);
        ui.label(RichText::new(mark).color(pal.subtext));
        ui.vertical(|ui| paragraph(ui, pal, item, 13.5, false));
    });
}

fn blocks(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut code: Option<(String, String)> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            match code.take() {
                Some(done) => found.push(done),
                None => {
                    code = Some((
                        trimmed.trim_start_matches('`').trim().to_owned(),
                        String::new(),
                    ))
                }
            }
        } else if let Some((_, body)) = &mut code {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(line);
        }
    }
    found
}

fn code_block(
    ui: &mut Ui,
    pal: &Palette,
    body: &str,
    lang: &str,
    complete: Option<&(String, String)>,
    editable: bool,
    out: &mut Vec<(String, Value)>,
) {
    let response = egui::Frame::new()
        .fill(pal.mantle)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(8.0)
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !lang.is_empty() {
                ui.label(RichText::new(lang).small().color(pal.faint));
            }
            ui.add(
                egui::Label::new(
                    RichText::new(body)
                        .font(FontId::monospace(12.5))
                        .color(pal.text),
                )
                .selectable(true)
                .wrap(),
            );
        })
        .response;
    let Some((lang, code)) = complete else {
        return;
    };
    let hovered = ui.rect_contains_pointer(response.rect);
    let shown = ui
        .ctx()
        .animate_bool_with_time(response.id.with("tools"), hovered, 0.15);
    if shown <= 0.0 {
        return;
    }
    let area = Rect::from_min_size(
        response.rect.right_top() + egui::vec2(-90.0, 4.0),
        egui::vec2(86.0, 24.0),
    );
    let mut tools = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    tools.set_opacity(shown);
    tools.painter().rect_filled(area, 6.0, pal.mantle);
    let value = json!({"code": code, "lang": lang});
    if icon_button(&mut tools, pal, Icon::Copy).clicked() {
        tools.ctx().copy_text(code.clone());
    }
    if icon_button(&mut tools, pal, Icon::NewTab).clicked() {
        out.push(("tab".into(), value.clone()));
    }
    if editable && icon_button(&mut tools, pal, Icon::Insert).clicked() {
        out.push(("insert".into(), value));
    }
}

pub(super) fn diff_job(diff: &str, pal: &Palette) -> LayoutJob {
    let dark = pal.base.r() < 128;
    let (red, green) = if dark {
        (
            Color32::from_rgb(0x3f, 0x20, 0x28),
            Color32::from_rgb(0x1b, 0x38, 0x28),
        )
    } else {
        (
            Color32::from_rgb(0xff, 0xdc, 0xdc),
            Color32::from_rgb(0xd8, 0xf5, 0xdc),
        )
    };
    let mut job = LayoutJob::default();
    for line in diff.split_inclusive('\n') {
        if line.starts_with("--- ") || line.starts_with("+++ ") {
            continue;
        }
        let (color, background) = if line.starts_with("@@") {
            (pal.accent, Color32::TRANSPARENT)
        } else if line.starts_with('+') && !line.starts_with("+++") {
            (pal.text, green)
        } else if line.starts_with('-') && !line.starts_with("---") {
            (pal.text, red)
        } else {
            (pal.subtext, Color32::TRANSPARENT)
        };
        job.append(
            line,
            0.0,
            TextFormat {
                font_id: FontId::monospace(12.5),
                color,
                background,
                ..Default::default()
            },
        );
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_blocks_are_found_for_actions() {
        let found = blocks("Текст\n```php\necho 1;\necho 2;\n```\nещё\n```\nx\n```\n");
        assert_eq!(
            found,
            vec![
                ("php".into(), "echo 1;\necho 2;".into()),
                (String::new(), "x".into())
            ]
        );
    }
}
