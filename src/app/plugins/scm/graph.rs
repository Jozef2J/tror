use super::*;
use crate::widgets::{icon_hint, row_name};
use egui::{Align2, Rect, Shape, pos2, vec2};

type Events = Vec<(String, Value)>;

fn tint(p: &Palette, lane: usize) -> Color32 {
    let dark = p.base.r() < 130;
    let colors = if dark {
        [
            p.accent,
            Color32::from_rgb(79, 201, 170),
            Color32::from_rgb(238, 172, 90),
            Color32::from_rgb(202, 141, 249),
            Color32::from_rgb(93, 187, 249),
            Color32::from_rgb(236, 126, 150),
        ]
    } else {
        [
            p.accent,
            Color32::from_rgb(12, 126, 104),
            Color32::from_rgb(172, 88, 9),
            Color32::from_rgb(136, 52, 170),
            Color32::from_rgb(41, 114, 185),
            Color32::from_rgb(177, 58, 98),
        ]
    };
    colors[lane % colors.len()]
}

fn columns<'a>(node: &'a Value, key: &str) -> impl Iterator<Item = usize> + 'a {
    node[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_u64().map(|n| n as usize))
}

fn rail(
    ui: &Ui,
    pal: &Palette,
    area: Rect,
    rows: &[&Value],
    step: f32,
    compact: bool,
    selected: &str,
) {
    let p = ui.painter_at(area);
    let x = |lane: usize| area.left() + 10.0 + step * lane as f32;
    let height = 27.0;
    for (i, row) in rows.iter().enumerate() {
        let y = area.top() + i as f32 * height;
        let mid = y + height * 0.5;
        let lane = if compact {
            0
        } else {
            row["lane"].as_u64().unwrap_or_default() as usize
        };
        let c = pos2(x(lane), mid);
        let edge = |col: usize, a: f32, b: f32| {
            p.line_segment(
                [pos2(x(col), a), pos2(x(col), b)],
                Stroke::new(1.7, tint(pal, col)),
            );
        };
        if !compact {
            for col in columns(row, "pass") {
                edge(col, y - 0.8, y + height + 0.8);
            }
            if row["incoming"] == true {
                edge(lane, y - 0.8, mid);
            }
            for col in columns(row, "joins") {
                let points = (0..=18)
                    .map(|k| {
                        let t = k as f32 / 18.0;
                        pos2(
                            c.x + (x(col) - c.x) * t * t * (3.0 - 2.0 * t),
                            mid - t * (height * 0.5 + 0.8),
                        )
                    })
                    .collect();
                p.add(Shape::line(points, Stroke::new(1.7, tint(pal, col))));
            }
            for col in columns(row, "routes") {
                if col == lane {
                    edge(col, mid, y + height + 0.8);
                    continue;
                }
                let points = (0..=18)
                    .map(|k| {
                        let t = k as f32 / 18.0;
                        pos2(
                            c.x + (x(col) - c.x) * t * t * (3.0 - 2.0 * t),
                            mid + t * (height * 0.5 + 0.8),
                        )
                    })
                    .collect();
                p.add(Shape::line(
                    points,
                    Stroke::new(1.7, tint(pal, col.max(lane))),
                ));
            }
        }
        let color = tint(pal, lane);
        let merge = columns(row, "routes").count() > 1;
        p.circle_filled(c, if merge { 4.6 } else { 3.7 }, color);
        if merge {
            p.circle_filled(c, 2.1, pal.mantle);
        }
        if row["id"] == selected || row["head"] == true {
            p.circle_stroke(c, 6.6, Stroke::new(1.1, color));
        }
    }
}

fn action(ui: &mut Ui, out: &mut Events, label: &str, event: &str, id: &str) {
    if ui.button(label).clicked() {
        out.push((event.into(), json!({"hash":id})));
        ui.close();
    }
}

fn details(remote: bool, ui: &mut Ui, pal: &Palette, node: &Value, mem: &mut Memory, out: &mut Events) {
    let id = text(node, "id");
    let short = text(node, "short");
    egui::Frame::new()
        .inner_margin(7)
        .corner_radius(5)
        .fill(pal.surface)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&short).monospace().color(pal.accent));
                if icon_hint(ui, pal, Icon::Copy, tr!("Копировать хеш")).clicked() {
                    ui.ctx().copy_text(id.clone());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, pal, Icon::Close).clicked() {
                        mem.selected.clear();
                    }
                    if icon_hint(ui, pal, Icon::Open, tr!("Открыть изменения")).clicked()
                    {
                        out.push(("revision".into(), json!({"hash":id})));
                    }
                });
            });
            ui.add(egui::Label::new(RichText::new(text(node, "label")).strong()).wrap());
            ui.add(
                egui::Label::new(
                    RichText::new(format!("{} · {}", text(node, "author"), text(node, "date")))
                        .small()
                        .color(pal.subtext),
                )
                .wrap(),
            );
            ui.horizontal_wrapped(|ui| {
                if ui.link(tr!("Файлы")).clicked() {
                    out.push(("revision_files".into(), json!({"hash":id})));
                }
                if ui.link(tr!("Ветка отсюда")).clicked() {
                    out.push(("from_revision".into(), json!({"hash":id})));
                }
                if !remote && ui.link(tr!("Rebase после коммита…")).clicked() {
                    out.push(("plan_open".into(), json!({"hash":id})));
                }
                if mem.base.is_empty() {
                    if ui.link(tr!("Сравнить с…")).clicked() {
                        mem.base = id.clone();
                    }
                } else if mem.base != id && ui.link(tr!("Сравнить")).clicked() {
                    out.push(("compare".into(), json!({"from":mem.base,"hash":id})));
                    mem.base.clear();
                }
            });
        });
}

pub(super) fn show(ui: &mut Ui, pal: &Palette, node: &Value, mem: &mut Memory, out: &mut Events) {
    let Some(all) = node["graph"].as_array() else {
        return;
    };
    ui.separator();
    let (open, header) = fold(ui, pal, "graph", tr!("ГРАФ"), all.len(), mem);
    let mut tools = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(
                pos2(header.rect.right() - 58.0, header.rect.top()),
                header.rect.max,
            ))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    tools.spacing_mut().item_spacing.x = 1.0;
    if node["tab"] != "graph" && icon_hint(
        &mut tools,
        pal,
        Icon::Dock,
        tr!("Развернуть или свернуть граф"),
    )
    .clicked()
    {
        mem.graph_only = !mem.graph_only;
        mem.closed.remove("graph");
    }
    if icon_hint(&mut tools, pal, Icon::Search, tr!("Поиск по истории")).clicked() {
        mem.search = !mem.search;
        mem.query.clear();
        mem.closed.remove("graph");
    }
    if !open {
        return;
    }
    let path = text(node, "scope");
    if !path.is_empty()
        && ui
            .selectable_label(
                true,
                format!("{}  ×", path.rsplit('/').next().unwrap_or(&path)),
            )
            .on_hover_text(tr!("Вернуться ко всей истории"))
            .clicked()
    {
        out.push(("history_file".into(), json!({"path":""})));
    }
    if mem.search {
        ui.add(
            crate::widgets::search_field(&mut mem.query)
                .desired_width(f32::INFINITY)
                .hint_text(tr!("Коммит, автор, ветка, хеш")),
        );
    }
    if !mem.base.is_empty() {
        let short = mem.base.chars().take(7).collect::<String>();
        if ui
            .link(tf!(
                "Сравнить с {short} · отменить",
                "Compare to {short} · cancel"
            ))
            .clicked()
        {
            mem.base.clear();
        }
    }
    if let Some(selected) = all.iter().find(|r| r["id"] == mem.selected) {
        details(node["type"] == "remote", ui, pal, selected, mem, out);
    }
    let query = mem.query.trim().to_lowercase();
    let rows: Vec<_> = all
        .iter()
        .filter(|row| {
            query.is_empty()
                || ["id", "author", "label", "refs"]
                    .iter()
                    .any(|k| text(row, k).to_lowercase().contains(&query))
        })
        .collect();
    if rows.is_empty() {
        ui.label(tr!("Нет коммитов"));
    } else {
        let width = ui.available_width();
        let max = rows
            .iter()
            .flat_map(|r| {
                columns(r, "routes")
                    .chain(columns(r, "pass"))
                    .chain([r["lane"].as_u64().unwrap_or(0) as usize])
            })
            .max()
            .unwrap_or(0);
        let compact = !query.is_empty();
        let step = 13.0_f32.min((width * 0.36 - 10.0).max(10.0) / (max.max(1) as f32));
        let margin = 23.0 + if compact { 0.0 } else { step * max as f32 };
        let (area, _) =
            ui.allocate_exact_size(vec2(width, 27.0 * rows.len() as f32), Sense::hover());
        let p = ui.painter_at(area);
        for (i, row) in rows.iter().enumerate() {
            let r = Rect::from_min_size(area.min + vec2(0.0, i as f32 * 27.0), vec2(width, 27.0));
            if !ui.is_rect_visible(r) {
                continue;
            }
            let id = text(row, "id");
            let title = text(row, "label");
            let refs = text(row, "refs");
            let response = ui
                .interact(r, ui.scope_id().with(("revision", &id)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &title));
            if response.double_clicked() {
                out.push(("revision".into(), json!({"hash":id})));
            } else if response.clicked() {
                if mem.selected == id {
                    mem.selected.clear();
                } else {
                    mem.selected = id.clone();
                }
            }
            response.context_menu(|ui| {
                action(ui, out, tr!("Открыть изменения"), "revision", &id);
                action(ui, out, tr!("Изменённые файлы"), "revision_files", &id);
                if ui.button(tr!("Копировать хеш")).clicked() {
                    ui.ctx().copy_text(id.clone());
                    ui.close();
                }
                if ui.button(tr!("Выбрать для сравнения")).clicked() {
                    mem.base = id.clone();
                    ui.close();
                }
                if !mem.base.is_empty()
                    && mem.base != id
                    && ui.button(tr!("Сравнить с выбранным")).clicked()
                {
                    out.push(("compare".into(), json!({"from":mem.base,"hash":id})));
                    mem.base.clear();
                    ui.close();
                }
                ui.separator();
                action(ui, out, tr!("Ветка отсюда"), "from_revision", &id);
                if node["type"] == "remote" { return; }
                action(
                    ui,
                    out,
                    tr!("Перейти к коммиту (detached HEAD)"),
                    "checkout_revision",
                    &id,
                );
            });
            let selected = mem.selected == id;
            if selected || response.hovered() {
                p.rect_filled(
                    r.shrink2(vec2(0.0, 0.5)),
                    3.0,
                    if selected {
                        pal.selection
                    } else {
                        pal.surface_hover
                    },
                );
            }
            response.on_hover_ui(|ui| {
                ui.label(&title);
                ui.label(format!(
                    "{} · {} · {}",
                    text(row, "short"),
                    text(row, "author"),
                    text(row, "date")
                ));
                if !refs.is_empty() {
                    ui.label(&refs);
                }
            });
            let mut left = r.left() + margin;
            let mut right = r.right() - 4.0;
            if width > 360.0 {
                right = p
                    .text(
                        pos2(right, r.center().y),
                        Align2::RIGHT_CENTER,
                        text(row, "short"),
                        FontId::monospace(11.0),
                        pal.subtext,
                    )
                    .left()
                    - 7.0;
            }
            let lane = row["lane"].as_u64().unwrap_or_default() as usize;
            if let Some(label) = refs.split(", ").next().filter(|s| !s.is_empty()) {
                let color = tint(pal, lane);
                let mut job = egui::text::LayoutJob::simple_singleline(
                    label.to_owned(),
                    FontId::proportional(11.2),
                    color,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(
                    ((right - left) * 0.38).clamp(28.0, 110.0),
                );
                let g = p.layout_job(job);
                let chip = Rect::from_center_size(
                    pos2(left + g.size().x / 2.0 + 5.0, r.center().y),
                    vec2(g.size().x + 10.0, 17.0),
                );
                p.rect_filled(chip, 4.0, crate::theme::blend(pal.mantle, color, 0.17));
                p.galley(chip.center() - g.size() * 0.5, g, color);
                left = chip.right() + 6.0;
            }
            row_name(
                ui,
                Rect::from_min_max(pos2(left, r.top()), pos2(right.max(left), r.bottom())),
                &title,
                if selected || !refs.is_empty() {
                    pal.text
                } else {
                    pal.subtext
                },
            );
        }
        rail(ui, pal, area, &rows, step, compact, &mem.selected);
    }
    if node["more"] == true && ui.link(tr!("Загрузить ещё")).clicked() {
        out.push(("history_more".into(), Value::Null));
    }
}
