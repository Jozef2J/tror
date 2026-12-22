use super::*;
use crate::widgets::{chevron, icon_hint, row_name};
use egui::{Align2, Rect, pos2, vec2};

type Events = Vec<(String, Value)>;

fn cmd(ui: &mut Ui, out: &mut Events, label: &str, event: &str, v: &Value) {
    if ui.button(label).clicked() {
        out.push((event.into(), v.clone()));
        ui.close();
    }
}

fn file(
    ui: &mut Ui,
    pal: &Palette,
    group: &str,
    f: &Value,
    indent: f32,
    tree: bool,
    out: &mut Events,
) {
    let path = text(f, "path");
    let status = text(f, "status");
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
    let staged = group == "staged";
    let conflict = group == "conflict";
    let value = json!({"path":path,"staged":staged});
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::click());
    let hover = ui.rect_contains_pointer(r);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &path));
    let p = ui.painter_at(r);
    if hover {
        p.rect_filled(r, 4.0, pal.surface);
    }
    let color = if conflict {
        RED
    } else {
        status_color(pal, &status)
    };
    let x = r.left() + indent + 5.0;
    paint_icon(&p, pos2(x + 9.0, r.center().y), false, name, pal);
    let right = r.right() - if hover { 77.0 } else { 21.0 };
    let text_area = Rect::from_min_max(
        pos2(x + 23.0, r.top()),
        pos2((x + 23.0).max(right), r.bottom()),
    );
    let label = row_name(
        ui,
        text_area,
        name,
        if status == "M" { pal.text } else { color },
    );
    if status == "D" {
        p.hline(label.x_range(), label.center().y, Stroke::new(1.0, RED));
    }
    if !tree && !parent.is_empty() && label.right() + 30.0 < right {
        let dir = Rect::from_min_max(pos2(label.right() + 7.0, r.top()), pos2(right, r.bottom()));
        ui.painter_at(dir).text(
            dir.left_center(),
            Align2::LEFT_CENTER,
            parent,
            FontId::proportional(11.5),
            pal.faint,
        );
    }
    let stage = if staged { "unstage" } else { "stage" };
    let hint = if staged {
        tr!("Убрать из подготовленных")
    } else if conflict {
        tr!("Отметить как разрешённый")
    } else {
        tr!("Подготовить")
    };
    let patch = status == "M" && !conflict;
    let mut acted = false;
    if hover {
        let mut tools = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(pos2(r.right() - 76.0, r.top()), r.max))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        tools.spacing_mut().item_spacing.x = 0.0;
        if icon_hint(
            &mut tools,
            pal,
            if staged { Icon::Minus } else { Icon::Plus },
            hint,
        )
        .clicked()
        {
            out.push((stage.into(), value.clone()));
            acted = true;
        }
        if patch
            && icon_hint(&mut tools, pal, Icon::Table, tr!("Изменения по фрагментам")).clicked()
        {
            out.push(("patch".into(), value.clone()));
            acted = true;
        }
        if status != "D" && icon_hint(&mut tools, pal, Icon::Open, tr!("Открыть файл")).clicked()
        {
            out.push(("open".into(), value.clone()));
            acted = true;
        }
    } else {
        p.text(
            pos2(r.right() - 11.0, r.center().y),
            Align2::CENTER_CENTER,
            &status,
            FontId::monospace(12.0),
            color,
        );
    }
    response.context_menu(|ui| {
        if status != "D" {
            cmd(ui, out, tr!("Открыть файл"), "open", &value);
        }
        cmd(ui, out, tr!("Открыть изменения"), "diff", &value);
        if patch {
            cmd(ui, out, tr!("Сравнить рядом"), "pair", &value);
            cmd(ui, out, tr!("Изменения по фрагментам"), "patch", &value);
        }
        if status != "U" {
            cmd(ui, out, tr!("История файла"), "history_file", &value);
        }
        if ui.button(tr!("Копировать путь")).clicked() {
            ui.ctx().copy_text(path.clone());
            ui.close();
        }
        ui.separator();
        cmd(ui, out, hint, stage, &value);
        if conflict {
            cmd(ui, out, tr!("Редактор конфликтов"), "merge_open", &value);
            cmd(ui, out, tr!("Взять нашу версию"), "ours", &value);
            cmd(ui, out, tr!("Взять их версию"), "theirs", &value);
        } else if !staged && status != "U" {
            cmd(ui, out, tr!("Отменить изменения файла…"), "discard", &value);
        }
    });
    if !acted && response.double_clicked() && status != "D" {
        out.push(("open".into(), value));
    } else if !acted && response.clicked() {
        out.push((
            if conflict {
                "merge_open"
            } else if patch {
                "pair"
            } else {
                "diff"
            }
            .into(),
            value,
        ));
    }
    response.on_hover_text(path);
}

fn files(
    ui: &mut Ui,
    pal: &Palette,
    id: &str,
    entries: &[Value],
    mem: &mut Memory,
    out: &mut Events,
) {
    let mut previous = Vec::new();
    for entry in entries {
        let path = text(entry, "path");
        let parent = path.rsplit_once('/').map_or("", |p| p.0);
        let mut depth = 0;
        let mut hidden = false;
        if mem.tree && !parent.is_empty() {
            let mut prefix = String::new();
            for part in parent.split('/') {
                prefix.push('/');
                prefix.push_str(part);
                let key = format!("folder:{id}:{prefix}");
                if previous.get(depth) != Some(&prefix) {
                    previous.truncate(depth);
                    previous.push(prefix.clone());
                    let (r, res) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::click());
                    if res.clicked() && !mem.closed.remove(&key) {
                        mem.closed.insert(key.clone());
                    }
                    let c = pos2(r.left() + 9.0 + 12.0 * depth.min(5) as f32, r.center().y);
                    chevron(ui.painter(), c, !mem.closed.contains(&key), pal.subtext);
                    paint_icon(ui.painter(), c + vec2(16.0, 0.0), true, part, pal);
                    row_name(
                        ui,
                        Rect::from_min_max(pos2(c.x + 30.0, r.top()), r.max),
                        part,
                        pal.subtext,
                    );
                    res.on_hover_cursor(egui::CursorIcon::PointingHand);
                }
                depth += 1;
                if mem.closed.contains(&key) {
                    hidden = true;
                    break;
                }
            }
        }
        if !hidden {
            file(
                ui,
                pal,
                id,
                entry,
                (depth.min(5) * 12) as f32,
                mem.tree,
                out,
            );
        }
    }
}

fn patch(ui: &mut Ui, pal: &Palette, v: &Value, out: &mut Events) {
    let path = text(v, "path");
    let staged = v["staged"] == true;
    ui.separator();
    ui.horizontal(|ui| {
        if icon_button(ui, pal, Icon::Close).clicked() {
            out.push(("patch_close".into(), Value::Null));
        }
        ui.add(
            egui::Label::new(RichText::new(path.rsplit('/').next().unwrap_or(&path)).strong())
                .truncate(),
        )
        .on_hover_text(&path);
    });
    if ui.link(tr!("Сравнить рядом")).clicked() {
        out.push(("pair".into(), json!({"path":path,"staged":staged})));
    }
    if ui.link(tr!("Открыть весь diff")).clicked() {
        out.push(("diff".into(), json!({"path":path,"staged":staged})));
    }
    let selectable = v["selectable"] == true;
    if selectable {
        ui.label(RichText::new(tr!("Выберите строки +/−. Shift выделяет диапазон.")).small().color(pal.subtext));
    }
    for (i, part) in list(v, "parts").iter().enumerate() {
        let id = ui.scope_id().with(("lines", text(v,"key"), staged, i));
        let (mut selected, mut anchor) = ui.data(|d| d.get_temp::<(std::collections::BTreeSet<usize>, Option<usize>)>(id)).unwrap_or_default();
        let src = part.as_str().unwrap_or_default();
        let title = src.lines().next().unwrap_or_default();
        let label = if staged {
            tr!("Убрать фрагмент из индекса")
        } else {
            tr!("Подготовить фрагмент")
        };
        ui.horizontal(|ui| {
            if icon_hint(
                ui,
                pal,
                if staged { Icon::Minus } else { Icon::Plus },
                label,
            )
            .clicked()
            {
                out.push((
                    "patch_part".into(),
                    json!({"path":path,"staged":staged,"key":v["key"],"part":i}),
                ));
            }
            ui.add(egui::Label::new(RichText::new(title).color(pal.accent).small()).truncate());
        });
        if !selected.is_empty() {
            let label = if staged { tr!("Убрать выбранные строки из индекса") } else { tr!("Подготовить выбранные строки") };
            if ui.button(label).clicked() {
                out.push(("patch_part".into(),json!({"path":path,"staged":staged,"key":v["key"],"part":i,"lines":selected})));
            }
        }
        egui::ScrollArea::both()
            .id_salt(("part", i))
            .max_height(225.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (n,line) in src.lines().skip(1).enumerate() {
                    let c = match line.as_bytes().first() {
                        Some(b'+') => GREEN,
                        Some(b'-') => RED,
                        _ => pal.subtext,
                    };
                    let pick = selectable && line.starts_with(['+', '-']);
                    let (r, response) = ui.allocate_exact_size(
                        vec2(
                            ui.available_width()
                                .max(line.chars().count() as f32 * 7.5 + 10.0),
                            18.0,
                        ),
                        if pick { Sense::click() } else { Sense::hover() },
                    );
                    if pick {
                        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, line));
                        if response.clicked() {
                            if let Some(a) = anchor && ui.input(|i| i.modifiers.shift) {
                                let range = a.min(n)..=a.max(n);
                                selected.extend(src.lines().skip(1).enumerate().filter_map(|(k,s)| {
                                    (range.contains(&k) && s.starts_with(['+', '-'])).then_some(k)
                                }));
                            } else if !selected.insert(n) {
                                selected.remove(&n);
                            }
                            anchor = Some(n);
                        }
                        if response.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
                    }
                    if selected.contains(&n) {
                        ui.painter().rect_filled(r, 0.0, crate::theme::blend(pal.mantle, pal.accent, 0.35));
                        ui.painter().rect_filled(Rect::from_min_size(r.min,vec2(3.0,r.height())),0.0,pal.accent);
                    } else if c != pal.subtext {
                        ui.painter()
                            .rect_filled(r, 0.0, crate::theme::blend(pal.mantle, c, 0.14));
                    }
                    ui.painter().text(
                        r.left_center() + vec2(4.0, 0.0),
                        Align2::LEFT_CENTER,
                        line,
                        FontId::monospace(11.8),
                        c,
                    );
                }
            });
        if selectable { ui.data_mut(|d| d.insert_temp(id,(selected,anchor))); }
    }
    ui.separator();
}

pub(super) fn show(ui: &mut Ui, pal: &Palette, node: &Value, mem: &mut Memory, out: &mut Events) {
    let groups = list(node, "groups");
    let count: usize = groups
        .iter()
        .map(|g| g["files"].as_array().map_or(0, Vec::len))
        .sum();
    let (open, header) = fold(ui, pal, "work", tr!("ИЗМЕНЕНИЯ"), count, mem);
    let mut tools = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_max(
                pos2(header.rect.right() - 55.0, header.rect.top()),
                header.rect.max,
            ))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    tools.spacing_mut().item_spacing.x = 1.0;
    if icon_hint(
        &mut tools,
        pal,
        if mem.tree { Icon::Table } else { Icon::Folder },
        tr!("Дерево или список"),
    )
    .clicked()
    {
        mem.tree = !mem.tree;
    }
    if icon_hint(&mut tools, pal, Icon::Search, tr!("Фильтр файлов")).clicked() {
        mem.filtering = !mem.filtering;
        mem.filter.clear();
    }
    if !open {
        return;
    }
    if mem.filtering {
        ui.add(
            crate::widgets::search_field(&mut mem.filter)
                .hint_text(tr!("Путь или имя файла"))
                .desired_width(f32::INFINITY),
        );
    }
    if node["patch"].is_object() {
        patch(ui, pal, &node["patch"], out);
    }
    let mut visible = 0;
    for group in groups {
        let id = text(&group, "id");
        let mut entries = list(&group, "files");
        let filter = mem.filter.trim().to_lowercase();
        entries.retain(|f| text(f, "path").to_lowercase().contains(&filter));
        if entries.is_empty() {
            continue;
        }
        visible += entries.len();
        let (expanded, res) = fold(ui, pal, &id, &text(&group, "title"), entries.len(), mem);
        if id != "conflict" && filter.is_empty() {
            let mut slot = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_max(
                        pos2(res.rect.right() - 25.0, res.rect.top()),
                        res.rect.max,
                    ))
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            if id == "staged" {
                if icon_hint(&mut slot, pal, Icon::Minus, tr!("Убрать всё из индекса")).clicked()
                {
                    out.push(("unstage_all".into(), Value::Null));
                }
            } else if !groups_conflict(node)
                && icon_hint(&mut slot, pal, Icon::Plus, tr!("Подготовить все файлы")).clicked()
            {
                out.push(("stage_all".into(), Value::Null));
            }
        }
        if expanded {
            files(ui, pal, &id, &entries, mem, out);
        }
    }
    if visible == 0 {
        ui.label(
            RichText::new(if count == 0 {
                tr!("Нет изменений")
            } else {
                tr!("Нет совпадений")
            })
            .small()
            .color(pal.subtext),
        );
    }
}

fn groups_conflict(node: &Value) -> bool {
    node["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|g| g["id"] == "conflict" && g["files"].as_array().is_some_and(|v| !v.is_empty()))
}

pub(super) fn refs(ui: &mut Ui, pal: &Palette, node: &Value, mem: &mut Memory, out: &mut Events) {
    for (key, label) in [
        ("branches", tr!("ВЕТКИ")),
        ("stashes", tr!("ОТЛОЖЕННЫЕ ИЗМЕНЕНИЯ")),
    ] {
        if key == "branches" && node["browser"] == true {continue;}
        let items = list(node, key);
        ui.separator();
        let (open, _) = fold(ui, pal, key, label, items.len(), mem);
        if !open {
            continue;
        }
        for item in items {
            if key == "branches" {
                let Some(name) = item.as_str() else { continue };
                let active = node["branch"] == name;
                let response = ui.selectable_label(active, name);
                let v = json!({"name":name,"branch":name});
                if response.clicked() && !active {
                    out.push(("branch".into(), v.clone()));
                }
                if !active {
                    response.context_menu(|ui| {
                        cmd(ui, out, tr!("Переключить ветку"), "branch", &v);
                        cmd(ui, out, tr!("Сравнить с текущей"), "compare_branch", &v);
                        cmd(ui, out, tr!("Влить в текущую ветку…"), "merge_branch", &v);
                    });
                }
            } else {
                let v = json!({"hash":item["hash"]});
                let response = ui.add(
                    egui::Button::new(text(&item, "title"))
                        .frame(false)
                        .truncate(),
                );
                if response.clicked() {
                    out.push(("stash_preview".into(), v.clone()));
                }
                response.context_menu(|ui| {
                    cmd(ui, out, tr!("Показать изменения"), "stash_preview", &v);
                    cmd(
                        ui,
                        out,
                        tr!("Применить и оставить в stash"),
                        "stash_apply",
                        &v,
                    );
                });
            }
        }
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn ui_select_patch_lines() {
        for (width, dark) in [(220.0, true), (480.0, false)] {
            let pal = crate::theme::palette(dark, 0, &Default::default());
            let data = json!({"path":"a.txt","selectable":true,"key":"abc","parts":["@@ -1 +1,2 @@\n-old\n+new\n+other\n"]});
            let mut h = Harness::builder()
                .with_size(vec2(width, 420.0))
                .build_ui_state(move |ui, events:&mut Events| {
                    patch(ui, &pal, &data, events);
                    assert!(ui.min_rect().width() <= ui.max_rect().width() + 1.0);
                }, Vec::new());
            h.run_steps(3);
            h.get_by_label("+other").click();
            h.run_steps(3);
            h.get_by_label(tr!("Подготовить выбранные строки")).click();
            h.run_steps(2);
            assert!(h.state().iter().any(|(k,v)| k=="patch_part" && v["lines"]==json!([2])));
        }
    }
}
