use super::*;

fn poll(ui: &mut Ui, key: u64, node: &Value, out: &mut Vec<(String, Value)>) {
    let timer = egui::Id::unique(("git_runs", key, text(node, "root")));
    let now = ui.input(|i| i.time);
    let next = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(timer, || now + 30.0));
    let delay = if now >= next {
        if out.is_empty() && text(node, "busy").is_empty() {
            out.push(("runs_refresh".into(), Value::Null));
        }
        ui.data_mut(|d| d.insert_temp(timer, now + 30.0));
        30.0
    } else {
        next - now
    };
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs_f64(delay));
    ui.weak(tr!("Автообновление каждые 30 секунд"));
}

pub(super) fn view(
    ui: &mut Ui,
    pal: &Palette,
    key: u64,
    node: &Value,
    mem: &mut Memory,
    out: &mut Vec<(String, Value)>,
) -> bool {
    let remote = node["type"] == "remote";
    let tab = text(node, "tab");
    if tab == "changes" && !remote {return false;}
    if ui
        .horizontal(|ui| {
            let width = (ui.available_width() - 38.0).max(20.0);
            let branch = text(node, "branch");
            let label = format!("{} · {}", branch, text(node, "location"));
            if ui
                .add_sized([width, 24.0], egui::Button::new(&label).truncate())
                .on_hover_text(label)
                .clicked()
            {
                out.push(("tab".into(), json!({"id":"branches"})));
            }
            crate::widgets::icon_hint(ui, pal, Icon::Refresh, tr!("Обновить")).clicked()
        })
        .inner
    {
        out.push(("refresh".into(), Value::Null));
    }
    let notice = text(node, "notice");
    if !notice.is_empty() {
        ui.add(egui::Label::new(RichText::new(notice).small().color(pal.warn)).wrap());
    }
    if !text(node, "busy").is_empty() {
        ui.spinner();
    }
    match tab.as_str() {
        "files" | "changes" => super::super::forge::repository_files(ui, pal, key, node, out),
        "graph" => graph::show(ui, pal, node, mem, out),
        "branches" => {
            if ui.button(tr!("Новая ветка…")).clicked() {
                out.push(("new_branch".into(), Value::Null));
            }
            for name in list(node, "branches") {
                let Some(name) = name.as_str() else { continue };
                let current = node["branch"] == name;
                let response = ui
                    .add(egui::Button::selectable(current, name).truncate())
                    .on_hover_text(name);
                let v = json!({"name":name,"branch":name});
                if !current && response.clicked() {
                    out.push(("branch".into(), v.clone()));
                }
                if !current {
                    response.context_menu(|ui| {
                        if ui.button(tr!("Сравнить с текущей")).clicked() {
                            out.push(("compare_branch".into(), v.clone()));
                            ui.close();
                        }
                        if !remote && node["worktrees"].is_array() && ui.button(tr!("Открыть в отдельной рабочей папке")).clicked() {
                            out.push(("worktree_add".into(), v.clone()));
                            ui.close();
                        }
                        if !remote && ui.button(tr!("Влить в текущую ветку…")).clicked()
                        {
                            out.push(("merge_branch".into(), v.clone()));
                            ui.close();
                        }
                    });
                }
            }
            if !remote {
                if let Some(rows) = node["worktrees"].as_array() {
                    ui.separator();
                    ui.strong(tr!("Рабочие папки Git"));
                    if ui.button(tr!("Новая ветка в отдельной папке…")).clicked() {
                        out.push(("worktree_new".into(), Value::Null));
                    }
                    for row in rows {
                        let branch = text(row, "branch");
                        let path = text(row,"path");
                        let name = if branch.is_empty() { text(row,"head").chars().take(8).collect() } else { branch };
                        let dir = path.rsplit(['/', '\\']).next().unwrap_or_default();
                        let current = row["current"] == true;
                        let can_open = !current && row["available"] == true;
                        let response = ui.add_enabled(can_open, egui::Button::selectable(current, format!("{name} · {dir}")).truncate())
                            .on_hover_text(&path).on_disabled_hover_text(&path);
                        if response.clicked() {
                            out.push(("worktree_open".into(),row.clone()));
                        }
                        if row["remove"] == true {
                            response.context_menu(|ui| {
                                if ui.button(tr!("Удалить рабочую папку…")).clicked() {
                                    out.push(("worktree_remove".into(),row.clone()));
                                    ui.close();
                                }
                            });
                        }
                    }
                }
                changes::refs(ui, pal, node, mem, out);
            }
        }
        _ => {
            if tab == "runs" {
                poll(ui, key, node, out);
            }
            super::super::forge::page(ui, pal, &node["page"], out);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn repository_navigation_and_remote_actions() {
        for (width, dark) in [(220.0, true), (360.0, false), (680.0, true)] {
            let pal = crate::theme::palette(dark, 0, &Default::default());
            let node = json!({"type":"remote","browser":true,"tab":"branches","branch":"main","branches":["main","feature/a"],"location":"GitHub","tabs":[{"id":"files","label":"Файлы"},{"id":"changes","label":"Изменения"},{"id":"graph","label":"Граф","panel":"git-graph"},{"id":"branches","label":"Ветки"},{"id":"pulls","label":"Запросы"},{"id":"issues","label":"Задачи"},{"id":"runs","label":"Сборки"}]});
            let mut h = Harness::builder()
                .with_size(egui::vec2(width, 600.0))
                .build_ui_state(
                    move |ui, out: &mut Vec<(String, Value)>| {
                        super::super::show(ui, &pal, 1, &node, out);
                        assert!(ui.min_rect().width() <= ui.max_rect().width() + 1.0);
                    },
                    Vec::new(),
                );
            h.run_steps(3);
            h.get_by_label("Граф").click_secondary();
            h.run_steps(3);
            h.get_by_label("Открыть в отдельной панели").click();
            h.run_steps(3);
            assert!(h.state().iter().any(|(k, v)| k == "dock_tab" && v["panel"] == "git-graph"));
            h.get_by_label("Сборки").click();
            h.run_steps(2);
            assert!(
                h.state()
                    .iter()
                    .any(|(k, v)| k == "tab" && v["id"] == "runs")
            );
            h.get_by_label("feature/a").click();
            h.run_steps(2);
            assert!(
                h.state()
                    .iter()
                    .any(|(k, v)| k == "branch" && v["name"] == "feature/a")
            );
        }
    }
}
