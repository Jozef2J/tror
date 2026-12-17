use eframe::egui::{self, Color32, FontId, Key, Modifiers, RichText, Sense, Stroke, Ui};
use serde_json::{Value, json};
use std::collections::HashSet;

mod graph;
mod repository;
mod workflow;
mod changes;
use crate::theme::Palette;
use crate::widgets::{Icon, icon_button, paint_glyph, paint_icon};

#[derive(Clone, Default)]
struct Memory {
    selected: String,
    base: String,
    graph_only: bool,
    tree: bool,
    filter: String,
    filtering: bool,
    search: bool,
    query: String,
    draft: String,
    commits: u64,
    closed: HashSet<String>,
}

const GREEN: Color32 = Color32::from_rgb(0x3f, 0xb9, 0x50);
const RED: Color32 = Color32::from_rgb(0xf8, 0x51, 0x49);

fn text(node: &Value, key: &str) -> String {
    node[key].as_str().unwrap_or_default().to_owned()
}

fn list(node: &Value, key: &str) -> Vec<Value> {
    node[key].as_array().cloned().unwrap_or_default()
}

fn status_color(pal: &Palette, code: &str) -> Color32 {
    match code {
        "A" | "U" => GREEN,
        "D" => RED,
        "R" | "C" => pal.accent,
        _ => pal.warn,
    }
}

fn counted(ui: &mut Ui, pal: &Palette, icon: Icon, count: u64, busy: bool, now: f64) -> bool {
    let response = if busy {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(26.0, 24.0), Sense::click());
        super::chat::spark(
            ui.painter(),
            rect.center(),
            6.0,
            (now * 3.0) as f32,
            pal.accent,
        );
        response
    } else {
        let hint=match icon {Icon::Up=>tr!("Отправить коммиты"),Icon::Down=>tr!("Получить изменения"),_=>tr!("Обновить")};
        crate::widgets::icon_hint(ui,pal,icon,hint)
    };
    if count > 0 {
        ui.label(RichText::new(count.to_string()).small().color(pal.subtext));
    }
    response.clicked()
}

fn menu(
    ui: &mut Ui,
    response: &egui::Response,
    items: &[Value],
    event: &str,
    out: &mut Vec<(String, Value)>,
) {
    egui::Popup::menu(response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            ui.set_min_width(220.0);
            for item in items {
                if ui.button(text(item, "label")).clicked() {
                    out.push((event.into(), json!({"id": text(item, "id")})));
                }
            }
        });
    let _ = ui;
}

fn header(ui: &mut Ui, pal: &Palette, node: &Value, now: f64, out: &mut Vec<(String, Value)>) {
    let busy = text(node, "busy");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let branch = text(node, "branch");
        let galley_width = ui
            .painter()
            .layout_no_wrap(branch.clone(), FontId::proportional(13.0), pal.text)
            .size()
            .x;
        let (rect, chip) =
            ui.allocate_exact_size(egui::vec2((galley_width + 44.0).min((ui.available_width()-132.0).max(64.0)), 24.0), Sense::click());
        let chip = chip
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tr!("Переключить ветку"));
        let fill = if chip.hovered() {
            pal.surface_hover
        } else {
            pal.surface
        };
        ui.painter().rect_filled(rect, 6.0, fill);
        paint_glyph(
            ui.painter(),
            egui::pos2(rect.left() + 12.0, rect.center().y),
            Icon::Branch,
            pal.subtext,
        );
        crate::widgets::row_name(ui, egui::Rect::from_min_max(rect.min+egui::vec2(23.0,0.0),rect.max-egui::vec2(17.0,0.0)),&branch,pal.text);
        paint_glyph(
            ui.painter(),
            egui::pos2(rect.right() - 10.0, rect.center().y),
            Icon::Down,
            pal.faint,
        );
        egui::Popup::menu(&chip)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
            .show(|ui| {
                ui.set_min_width(220.0);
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
                ui.separator();
                if ui.button(tr!("Новая ветка…")).clicked() {
                    out.push(("new_branch".into(), Value::Null));
                }
            });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let more = icon_button(ui, pal, Icon::More);
            menu(ui, &more, &list(node, "menu"), "menu", out);
            if counted(ui, pal, Icon::Refresh, 0, busy == "refresh", now) {
                out.push(("refresh".into(), Value::Null));
            }
            if counted(
                ui,
                pal,
                Icon::Up,
                node["ahead"].as_u64().unwrap_or(0),
                busy == "push",
                now,
            ) {
                out.push(("push".into(), Value::Null));
            }
            if counted(
                ui,
                pal,
                Icon::Down,
                node["behind"].as_u64().unwrap_or(0),
                busy == "pull",
                now,
            ) {
                out.push(("pull".into(), Value::Null));
            }
        });
    });
}

fn commit_box(
    ui: &mut Ui,
    pal: &Palette,
    key: u64,
    node: &Value,
    memory: &mut Memory,
    out: &mut Vec<(String, Value)>,
) {
    let edit_id = egui::Id::unique(("tror_scm_message", key, text(node,"root")));
    let focused = ui.memory(|m| m.has_focus(edit_id));
    let mut commit = focused && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
    egui::Frame::new()
        .fill(pal.crust)
        .stroke(Stroke::new(
            1.0,
            if focused {
                pal.accent.gamma_multiply(0.7)
            } else {
                pal.border
            },
        ))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut memory.draft)
                    .id(edit_id)
                    .frame(egui::Frame::NONE)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .hint_text(RichText::new(text(node, "placeholder")).color(pal.faint))
                    .text_color(pal.text),
            );
        });
    ui.add_space(6.0);
    let width = ui.available_width();
    let busy = text(node, "busy") == "commit";
    let (rect, main) = ui.allocate_exact_size(egui::vec2(width, 28.0), Sense::click());
    let split = egui::Rect::from_min_max(egui::pos2(rect.right() - 28.0, rect.top()), rect.max);
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let on_split = pointer.is_some_and(|p| split.contains(p));
    let main = main.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui.ctx().animate_bool(main.id, main.hovered());
    let fill = pal.accent.gamma_multiply(0.9 + 0.1 * hover);
    ui.painter().rect_filled(rect, 6.0, fill);
    ui.painter().line_segment(
        [
            split.left_top() + egui::vec2(0.0, 5.0),
            split.left_bottom() - egui::vec2(0.0, 5.0),
        ],
        Stroke::new(1.0, pal.base.gamma_multiply(0.5)),
    );
    let label = if busy {
        tr!("Фиксирую…").to_owned()
    } else {
        text(node, "commit_label")
    };
    ui.painter().text(
        egui::pos2(rect.left() + (width - 28.0) / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::new(13.0, crate::theme::medium()),
        pal.base,
    );
    paint_glyph(ui.painter(), split.center(), Icon::Down, pal.base);
    if main.clicked() && !on_split {
        commit = true;
    }
    let popup_id = egui::Id::unique(("tror_scm_commit_menu", key));
    if main.clicked() && on_split {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    let mut action = None;
    egui::Popup::from_response(&main)
        .id(popup_id)
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            ui.set_min_width(220.0);
            for item in list(node, "commit_menu") {
                if ui.button(text(&item, "label")).clicked() {
                    action = Some(text(&item, "id"));
                }
            }
        });
    if commit {
        action = Some("commit".into());
    }
    if let Some(action) = action {
        out.push((
            "commit".into(),
            json!({"message": memory.draft.trim(), "action": action}),
        ));
    }
}

fn fold(
    ui: &mut Ui,
    pal: &Palette,
    id: &str,
    title: &str,
    count: usize,
    memory: &mut Memory,
) -> (bool, egui::Response) {
    let open = !memory.closed.contains(id);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        if open {
            memory.closed.insert(id.to_owned());
        } else {
            memory.closed.remove(id);
        }
    }
    let turn = ui.ctx().animate_bool(response.id, open);
    let c = egui::pos2(rect.left() + 8.0, rect.center().y);
    let arm = 3.5;
    let dir = egui::vec2(turn * 0.0 + (1.0 - turn) * 1.0, turn);
    let side = egui::vec2(-dir.y, dir.x);
    let tip = c + dir * 2.0;
    let stroke = Stroke::new(1.4, pal.subtext);
    ui.painter()
        .line_segment([tip, tip - dir * arm + side * arm], stroke);
    ui.painter()
        .line_segment([tip, tip - dir * arm - side * arm], stroke);
    let galley = ui.painter().layout_no_wrap(
        title.to_owned(),
        FontId::new(12.5, crate::theme::medium()),
        pal.subtext,
    );
    let tx = rect.left() + 18.0;
    let gw = galley.size().x;
    ui.painter().galley(
        egui::pos2(tx, rect.center().y - galley.size().y / 2.0),
        galley,
        pal.subtext,
    );
    if count > 0 {
        let pill = egui::Rect::from_center_size(
            egui::pos2(tx + gw + 14.0, rect.center().y),
            egui::vec2(8.0 + 7.0 * count.to_string().len() as f32, 16.0),
        );
        ui.painter().rect_filled(pill, 8.0, pal.surface);
        ui.painter().text(
            pill.center(),
            egui::Align2::CENTER_CENTER,
            count.to_string(),
            FontId::proportional(11.0),
            pal.subtext,
        );
    }
    (open, response)
}

fn file_row(ui: &mut Ui, pal: &Palette, group: &str, file: &Value, out: &mut Vec<(String, Value)>) {
    let path = text(file, "path");
    let code = text(file, "status");
    let (name, dir) = match path.rsplit_once('/') {
        Some((dir, name)) => (name.to_owned(), dir.to_owned()),
        None => (path.clone(), String::new()),
    };
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 22.0), Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    if hovered {
        ui.painter().rect_filled(rect, 5.0, pal.surface);
    }
    paint_icon(
        ui.painter(),
        egui::pos2(rect.left() + 12.0, rect.center().y),
        false,
        &name,
        pal,
    );
    let deleted = code == "D";
    let name_color = if deleted { pal.subtext } else { pal.text };
    let galley = ui
        .painter()
        .layout_no_wrap(name.clone(), FontId::proportional(13.0), name_color);
    let nw = galley.size().x;
    let x = rect.left() + 24.0;
    ui.painter().galley(
        egui::pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        pal.text,
    );
    if deleted {
        ui.painter()
            .hline(x..=x + nw, rect.center().y, Stroke::new(1.0, pal.subtext));
    }
    let actions = if group == "staged" { 2 } else { 3 };
    let right = rect.right()
        - if hovered {
            26.0 * actions as f32 + 4.0
        } else {
            22.0
        };
    if !dir.is_empty() && x + nw + 8.0 < right {
        let room = right - (x + nw + 8.0);
        let mut job =
            egui::text::LayoutJob::simple_singleline(dir, FontId::proportional(11.5), pal.faint);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let dim = ui.painter().layout_job(job);
        ui.painter().galley(
            egui::pos2(x + nw + 8.0, rect.center().y - dim.size().y / 2.0),
            dim,
            pal.faint,
        );
    }
    let mut acted = false;
    if hovered {
        let area = egui::Rect::from_min_max(
            egui::pos2(rect.right() - 26.0 * actions as f32, rect.top() - 1.0),
            rect.max,
        );
        let mut tools = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        let value = json!({"path": path, "staged": group == "staged"});
        if group == "staged" {
            if icon_button(&mut tools, pal, Icon::Minus).clicked() {
                out.push(("unstage".into(), value.clone()));
                acted = true;
            }
        } else {
            if icon_button(&mut tools, pal, Icon::Plus).clicked() {
                out.push(("stage".into(), value.clone()));
                acted = true;
            }
            if icon_button(&mut tools, pal, Icon::Discard).clicked() {
                out.push(("discard".into(), value.clone()));
                acted = true;
            }
        }
        if !deleted && icon_button(&mut tools, pal, Icon::Open).clicked() {
            out.push(("open".into(), value.clone()));
            acted = true;
        }
    } else {
        ui.painter().text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            &code,
            FontId::monospace(12.0),
            status_color(pal, &code),
        );
    }
    if !acted && response.double_clicked() && !deleted {
        out.push(("open".into(), json!({"path": path})));
    } else if !acted && response.clicked() {
        out.push((
            "diff".into(),
            json!({"path": path, "staged": group == "staged"}),
        ));
    }
}

fn group(
    ui: &mut Ui,
    pal: &Palette,
    node: &Value,
    memory: &mut Memory,
    out: &mut Vec<(String, Value)>,
) {
    let id = text(node, "id");
    let files = list(node, "files");
    if files.is_empty() && id == "staged" {
        return;
    }
    let (open, response) = fold(ui, pal, &id, &text(node, "title"), files.len(), memory);
    if ui.rect_contains_pointer(response.rect) && !files.is_empty() {
        let area = egui::Rect::from_min_max(
            egui::pos2(response.rect.right() - 56.0, response.rect.top()),
            response.rect.max,
        );
        let mut tools = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        if id == "staged" {
            if icon_button(&mut tools, pal, Icon::Minus).clicked() {
                out.push(("unstage_all".into(), Value::Null));
            }
        } else {
            if icon_button(&mut tools, pal, Icon::Plus).clicked() {
                out.push(("stage_all".into(), Value::Null));
            }
            if icon_button(&mut tools, pal, Icon::Discard).clicked() {
                out.push(("discard_all".into(), Value::Null));
            }
        }
    }
    if open {
        if files.is_empty() {
            ui.label(RichText::new(text(node, "empty")).small().color(pal.faint));
        }
        for file in &files {
            file_row(ui, pal, &id, file, out);
        }
    }
    ui.add_space(6.0);
}

fn section(
    ui: &mut Ui,
    pal: &Palette,
    node: &Value,
    memory: &mut Memory,
    out: &mut Vec<(String, Value)>,
) {
    let id = text(node, "id");
    let items = list(node, "items");
    let y = ui.cursor().top();
    ui.painter()
        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, pal.border));
    ui.add_space(4.0);
    let (open, response) = fold(
        ui,
        pal,
        &id,
        &text(node, "title"),
        node["count"].as_u64().unwrap_or(0) as usize,
        memory,
    );
    let actions = list(node, "actions");
    if ui.rect_contains_pointer(response.rect) && !actions.is_empty() {
        let area = egui::Rect::from_min_max(
            egui::pos2(response.rect.right() - 150.0, response.rect.top()),
            response.rect.max,
        );
        let mut tools = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        for action in actions.iter().rev() {
            let button = egui::Button::new(
                RichText::new(text(action, "label"))
                    .small()
                    .color(pal.accent),
            )
            .frame(false);
            if tools.add(button).clicked() {
                out.push((
                    "section_action".into(),
                    json!({"section": id, "id": text(action, "id")}),
                ));
            }
        }
    }
    if !open {
        return;
    }
    if items.is_empty() {
        ui.label(RichText::new(text(node, "empty")).small().color(pal.faint));
    }
    for item in items {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::click());
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.hovered() {
            ui.painter().rect_filled(rect, 5.0, pal.surface);
        }
        let color = match text(&item, "state").as_str() {
            "ok" => GREEN,
            "fail" => RED,
            "pending" => pal.warn,
            "head" => pal.accent,
            _ => pal.faint,
        };
        ui.painter().circle_stroke(
            egui::pos2(rect.left() + 10.0, rect.center().y),
            3.5,
            Stroke::new(1.5, color),
        );
        let note = text(&item, "note");
        let note_galley = ui
            .painter()
            .layout_no_wrap(note, FontId::proportional(11.5), pal.faint);
        let room = (rect.width() - 30.0 - note_galley.size().x - 8.0).max(20.0);
        let mut job = egui::text::LayoutJob::simple_singleline(
            text(&item, "label"),
            FontId::proportional(13.0),
            pal.text,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let label = ui.painter().layout_job(job);
        ui.painter().galley(
            egui::pos2(rect.left() + 22.0, rect.center().y - label.size().y / 2.0),
            label,
            pal.text,
        );
        ui.painter().galley(
            egui::pos2(
                rect.right() - note_galley.size().x - 6.0,
                rect.center().y - note_galley.size().y / 2.0,
            ),
            note_galley,
            pal.faint,
        );
        let tip = text(&item, "tip");
        let response = if tip.is_empty() {
            response
        } else {
            response.on_hover_text(tip)
        };
        if response.clicked() {
            out.push((
                "item".into(),
                json!({"section": id, "id": text(&item, "id")}),
            ));
        }
    }
    ui.add_space(6.0);
}

pub(super) fn show(
    ui: &mut Ui,
    pal: &Palette,
    key: u64,
    node: &Value,
    out: &mut Vec<(String, Value)>,
) {
    workflow::show(ui,pal,node,out);
    let id = egui::Id::unique(("tror_scm", key, text(node, "root")));
    let now = ui.input(|i| i.time);
    let mut memory: Memory = ui.data(|d| d.get_temp(id)).unwrap_or_else(||Memory {
        closed: ["branches".to_owned(),"stashes".to_owned()].into_iter().collect(),..Default::default()
    });
    let commits = node["commits"].as_u64().unwrap_or(0);
    if commits > memory.commits {
        memory.draft.clear();
        memory.commits = commits;
    }
    egui::ScrollArea::vertical()
        .id_salt(("tror_scm_scroll", id, text(node, "tab")))
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let problem = text(node, "problem");
                    if !problem.is_empty() {
                        ui.add_space(20.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new(problem).color(pal.subtext));
                            ui.add_space(8.0);
                            for action in list(node, "problem_actions") {
                                if ui.button(text(&action, "label")).clicked() {
                                    out.push(("menu".into(), json!({"id": text(&action, "id")})));
                                }
                            }
                        });
                        return;
                    }
                    if node["repo"].is_object() {
                        super::forge::repo_header(ui, pal, &node["repo"], out);
                        ui.add_space(4.0);
                    }
                    let tab = text(node, "tab");
                    let tabs = list(node, "tabs");
                    if !tabs.is_empty() && node["pinned"] != true {
                        super::forge::tabs(ui, pal, &tabs, &tab, out);
                        ui.add_space(8.0);
                    }
                    if node["browser"] == true && repository::view(ui, pal, key, node, &mut memory, out) {
                        return;
                    }
                    if !tabs.is_empty() && tab != "changes" {
                        let notice = text(node, "notice");
                        if !notice.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new(notice).small().color(pal.warn))
                                    .wrap(),
                            );
                            ui.add_space(4.0);
                        }
                        super::forge::page(ui, pal, &node["page"], out);
                        return;
                    }
                    if node["graph"].is_array() {
                        let root=text(node,"root");
                        let name=std::path::Path::new(&root).file_name().unwrap_or_default().to_string_lossy();
                        ui.horizontal(|ui|{
                            let (r,_)=ui.allocate_exact_size(egui::vec2(16.0,20.0),Sense::hover());
                            paint_glyph(ui.painter(),r.center(),Icon::Folder,pal.subtext);
                            let w=(ui.available_width()-35.0).max(10.0);
                            let (r,res)=ui.allocate_exact_size(egui::vec2(w,22.0),Sense::hover());
                            crate::widgets::row_name(ui,r,&name,pal.text);
                            res.on_hover_text(&root);
                            if crate::widgets::icon_hint(ui,pal,Icon::Open,tr!("Открыть другой проект")).clicked(){
                                out.push(("menu".into(),json!({"id":"choose_folder"})));
                            }
                        });
                    }
                    header(ui, pal, node, now, out);
                    let notice = text(node, "notice");
                    if !notice.is_empty() {
                        ui.add(
                            egui::Label::new(RichText::new(notice).small().color(pal.warn)).wrap(),
                        );
                    }
                    ui.add_space(6.0);
                    if node["graph"].is_array() {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if !memory.graph_only {
                            commit_box(ui, pal, key, node, &mut memory, out);
                            ui.add_space(5.0);
                            changes::show(ui,pal,node,&mut memory,out);
                        }
                        if node["browser"] != true {
                            graph::show(ui,pal,node,&mut memory,out);
                        }
                        if !memory.graph_only {
                            if node["browser"] != true {
                                changes::refs(ui,pal,node,&mut memory,out);
                            }
                            for item in list(node,"sections") {
                                section(ui,pal,&item,&mut memory,out);
                            }
                        }
                        return;
                    }
                    commit_box(ui, pal, key, node, &mut memory, out);
                    ui.add_space(8.0);
                    for item in list(node, "groups") {
                        group(ui, pal, &item, &mut memory, out);
                    }
                    for item in list(node, "sections") {
                        section(ui, pal, &item, &mut memory, out);
                    }
                });
        });
    if !text(node, "busy").is_empty() {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(id, memory));
}
