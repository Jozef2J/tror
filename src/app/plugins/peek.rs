use eframe::egui::{self, Pos2, RichText, Stroke};
use serde_json::{Value, json};

use super::super::*;

pub(in crate::app) struct Peek {
    pub plugin: usize,
    pub at: Pos2,
    pub line: usize,
    pub spec: Value,
}

impl TrorApp {
    pub(in crate::app) fn gutter_pick(&mut self, doc: u64, line: usize, at: Pos2) {
        let owner = self
            .plugin_decos
            .iter()
            .find(|((id, _, _), items)| {
                *id == doc
                    && items
                        .iter()
                        .any(|d| d.kind == crate::text::editor::DecoKind::Gutter && d.start == line)
            })
            .map(|((_, plugin, key), _)| (*plugin, key.clone()));
        let Some((plugin, key)) = owner else {
            return;
        };
        self.peek_at = Some((at, line + 1));
        let message =
            json!({"method": "event", "params": {"name": "gutter", "line": line + 1, "key": key}});
        let target = self.active_target();
        self.plugin_send(plugin, message, target);
    }

    pub(in crate::app) fn plugin_status_click(&mut self, plugin: usize) {
        let target = self.active_target();
        self.plugin_send(
            plugin,
            json!({"method": "event", "params": {"name": "status"}}),
            target,
        );
    }

    pub(in crate::app) fn plugin_peek_ui(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(peek) = &self.plugin_peek else {
            return;
        };
        let mut chosen = None;
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let area = egui::Area::new(egui::Id::unique("tror_plugin_peek"))
            .order(egui::Order::Foreground)
            .fixed_pos(peek.at + egui::vec2(12.0, 10.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(pal.mantle)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(8.0)
                    .inner_margin(10.0)
                    .shadow(egui::Shadow {
                        offset: [0, 4],
                        blur: 16,
                        spread: 0,
                        color: egui::Color32::from_black_alpha(60),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(560.0);
                        let title = peek.spec["title"].as_str().unwrap_or_default();
                        if !title.is_empty() {
                            ui.label(RichText::new(title).color(pal.subtext).small());
                            ui.add_space(4.0);
                        }
                        let body = peek.spec["text"].as_str().unwrap_or_default();
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                if peek.spec["diff"].as_bool().unwrap_or(false) {
                                    ui.add(
                                        egui::Label::new(super::chat::diff_job(body, pal)).wrap(),
                                    );
                                } else {
                                    ui.add(
                                        egui::Label::new(RichText::new(body).monospace()).wrap(),
                                    );
                                }
                            });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            for action in
                                peek.spec["actions"].as_array().cloned().unwrap_or_default()
                            {
                                let label = action["label"].as_str().unwrap_or_default();
                                if crate::widgets::dialog_button(
                                    ui,
                                    pal,
                                    label,
                                    action["primary"].as_bool().unwrap_or(false),
                                ) {
                                    chosen = action["id"].as_str().map(str::to_owned);
                                }
                            }
                            if crate::widgets::dialog_button(ui, pal, tr!("Закрыть"), false)
                            {
                                close = true;
                            }
                        });
                    });
            });
        if area.response.clicked_elsewhere() && chosen.is_none() {
            close = true;
        }
        if let Some(id) = chosen {
            let (plugin, line) = (peek.plugin, peek.line);
            let target = self.active_target();
            self.plugin_send(
                plugin,
                json!({"method": "event", "params": {"name": "peek", "id": id, "line": line}}),
                target,
            );
            close = true;
        }
        if close {
            self.plugin_peek = None;
        }
    }
}

pub(in crate::app) fn status_items(
    ui: &mut egui::Ui,
    pal: &Palette,
    items: &[(usize, String, String, String)],
) -> Option<usize> {
    let mut clicked = None;
    for (plugin, text, tip, icon) in items.iter().rev() {
        if text.is_empty() {
            continue;
        }
        ui.add_space(10.0);
        let button = egui::Button::new(RichText::new(text).small().color(pal.subtext)).frame(false);
        let mut response = ui
            .add(button)
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if icon == "branch" {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            crate::widgets::paint_glyph(
                ui.painter(),
                rect.center(),
                crate::widgets::Icon::Branch,
                pal.subtext,
            );
        }
        if !tip.is_empty() {
            response = response.on_hover_text(tip);
        }
        if response.clicked() {
            clicked = Some(*plugin);
        }
    }
    clicked
}
