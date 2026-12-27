use serde_json::{Map, Value, json};

use super::super::*;

pub(in crate::app) enum Ask {
    Text(String),
    Pick(Vec<String>, String, usize),
    Settings(Map<String, Value>),
}

pub(in crate::app) struct PluginDialog {
    pub plugin: usize,
    pub id: String,
    pub title: String,
    pub ask: Ask,
}

pub(in crate::app) struct PluginPanel {
    pub plugin: usize,
    pub panel: String,
    pub tree: Value,
}

fn text_of(node: &Value, key: &str) -> String {
    node.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn render(ui: &mut Ui, pal: &Palette, salt: u64, node: &mut Value, out: &mut Vec<(String, Value)>) {
    let kind = text_of(node, "type");
    let id = text_of(node, "id");
    match kind.as_str() {
        "column" | "row" => {
            let mut body = |ui: &mut Ui| {
                if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
                    for child in children {
                        render(ui, pal, salt, child, out);
                    }
                }
            };
            if kind == "row" {
                ui.horizontal_wrapped(|ui| body(ui));
            } else {
                ui.vertical(|ui| body(ui));
            }
        }
        "heading" => {
            ui.label(
                RichText::new(text_of(node, "text"))
                    .size(crate::widgets::TITLE)
                    .color(pal.text),
            );
        }
        "text" => {
            let mut text = RichText::new(text_of(node, "text"));
            if node.get("small").and_then(Value::as_bool).unwrap_or(false) {
                text = text.small().color(pal.subtext);
            }
            if node.get("strong").and_then(Value::as_bool).unwrap_or(false) {
                text = text.strong();
            }
            ui.add(egui::Label::new(text).wrap());
        }
        "code" => {
            let text = text_of(node, "text");
            egui::Frame::new()
                .fill(pal.surface)
                .corner_radius(4)
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(text).monospace())
                            .selectable(true)
                            .wrap(),
                    );
                });
        }
        "button" => {
            let primary = node
                .get("primary")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if dialog_button(ui, pal, &text_of(node, "text"), primary) {
                out.push((id, Value::Null));
            }
        }
        "input" => {
            let mut value = text_of(node, "value");
            let multiline = node
                .get("multiline")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let edit = if multiline {
                TextEdit::multiline(&mut value).desired_rows(4)
            } else {
                TextEdit::singleline(&mut value)
            };
            let response = ui.add(
                edit.hint_text(text_of(node, "hint"))
                    .desired_width(f32::INFINITY),
            );
            if response.changed() {
                node["value"] = json!(value);
                node["dirty"] = json!(true);
            }
            if response.lost_focus() && node.get("dirty").and_then(Value::as_bool).unwrap_or(false)
            {
                node["dirty"] = json!(false);
                out.push((id, json!(value)));
            }
        }
        "checkbox" => {
            let mut value = node.get("value").and_then(Value::as_bool).unwrap_or(false);
            if ui.checkbox(&mut value, text_of(node, "text")).changed() {
                node["value"] = json!(value);
                out.push((id, json!(value)));
            }
        }
        "select" => {
            let current = text_of(node, "value");
            let options: Vec<String> = node
                .get("options")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let mut chosen = None;
            egui::ComboBox::from_id_salt(("tror_plugin_select", salt, &id))
                .selected_text(current.clone())
                .width(ui.available_width().min(260.0))
                .show_ui(ui, |ui| {
                    for option in &options {
                        if ui.selectable_label(*option == current, option).clicked() {
                            chosen = Some(option.clone());
                        }
                    }
                });
            if let Some(option) = chosen {
                node["value"] = json!(option);
                out.push((id, json!(option)));
            }
        }
        "list" => {
            let selected = node
                .get("selected")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let items: Vec<String> = node
                .get("items")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            let mut picked = None;
            for (index, item) in items.iter().enumerate() {
                let response = ui.add(
                    egui::Button::selectable(selected == Some(index), item)
                        .min_size(egui::vec2(ui.available_width(), 0.0)),
                );
                if response.clicked() {
                    picked = Some((index, false));
                }
                if response.double_clicked() {
                    picked = Some((index, true));
                }
            }
            if let Some((index, open)) = picked {
                node["selected"] = json!(index);
                out.push((
                    id,
                    json!({"index": index, "item": items[index], "open": open}),
                ));
            }
        }
        "table" => {
            let columns: Vec<String> = node
                .get("columns")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            let rows: Vec<Vec<String>> = node
                .get("rows")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|r| {
                            r.as_array()
                                .map(|c| {
                                    c.iter()
                                        .map(|v| match v {
                                            Value::String(s) => s.clone(),
                                            Value::Null => String::new(),
                                            other => other.to_string(),
                                        })
                                        .collect()
                                })
                                .unwrap_or_default()
                        })
                        .collect()
                })
                .unwrap_or_default();
            let selected = node
                .get("selected")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let cols = columns
                .len()
                .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                .max(1);
            let mut picked = None;
            let height = node.get("height").and_then(Value::as_f64).unwrap_or(260.0) as f32;
            egui::ScrollArea::both()
                .id_salt(("tror_plugin_table", salt, &id))
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let backdrop = ui.painter().add(egui::Shape::Noop);
                    let mut row_rect: Option<egui::Rect> = None;
                    egui::Grid::new(("tror_plugin_grid", salt, &id))
                        .num_columns(cols)
                        .striped(true)
                        .spacing([14.0, 4.0])
                        .show(ui, |ui| {
                            for column in &columns {
                                ui.label(RichText::new(column).strong().color(pal.subtext));
                            }
                            if !columns.is_empty() {
                                ui.end_row();
                            }
                            for (index, row) in rows.iter().enumerate() {
                                for (k, cell) in row.iter().enumerate() {
                                    let response = ui.add(
                                        egui::Button::selectable(false, cell.as_str())
                                            .frame_when_inactive(false),
                                    );
                                    if selected == Some(index) {
                                        row_rect = Some(
                                            row_rect
                                                .map_or(response.rect, |r| r.union(response.rect)),
                                        );
                                    }
                                    if response.clicked() {
                                        picked = Some((index, k, false));
                                    }
                                    if response.double_clicked() {
                                        picked = Some((index, k, true));
                                    }
                                }
                                ui.end_row();
                            }
                        });
                    if let Some(rect) = row_rect {
                        let rect = rect.expand2(egui::vec2(4.0, 1.0));
                        ui.painter().set(
                            backdrop,
                            egui::Shape::rect_filled(rect, 4.0, ui.visuals().selection.bg_fill),
                        );
                    }
                });
            if let Some((index, column, open)) = picked {
                node["selected"] = json!(index);
                out.push((
                    id,
                    json!({"index": index, "column": column, "row": rows[index], "open": open}),
                ));
            }
        }
        "tree" => {
            fn branch(
                ui: &mut Ui,
                pal: &Palette,
                salt: u64,
                items: &mut Value,
                selected: &str,
                picked: &mut Option<(String, bool)>,
            ) {
                let Some(list) = items.as_array_mut() else {
                    return;
                };
                for item in list {
                    let item_id = text_of(item, "id");
                    let label = text_of(item, "label");
                    let has_children = item
                        .get("children")
                        .and_then(Value::as_array)
                        .is_some_and(|c| !c.is_empty());
                    if has_children {
                        let open = item.get("open").and_then(Value::as_bool).unwrap_or(false);
                        let header =
                            egui::CollapsingHeader::new(RichText::new(&label).color(pal.text))
                                .id_salt(("tror_plugin_tree", salt, &item_id))
                                .default_open(open)
                                .show(ui, |ui| {
                                    if let Some(children) = item.get_mut("children") {
                                        branch(ui, pal, salt, children, selected, picked);
                                    }
                                });
                        if header.header_response.secondary_clicked()
                            || header.header_response.double_clicked()
                        {
                            *picked = Some((item_id.clone(), true));
                        }
                    } else {
                        let response = ui.add(egui::Button::selectable(
                            selected == item_id,
                            label.as_str(),
                        ));
                        if response.clicked() {
                            *picked = Some((item_id.clone(), false));
                        }
                        if response.double_clicked() {
                            *picked = Some((item_id, true));
                        }
                    }
                }
            }
            let selected = text_of(node, "selected");
            let mut picked = None;
            let height = node.get("height").and_then(Value::as_f64).unwrap_or(320.0) as f32;
            egui::ScrollArea::vertical()
                .id_salt(("tror_plugin_tree_scroll", salt, &id))
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if let Some(items) = node.get_mut("items") {
                        branch(ui, pal, salt, items, &selected, &mut picked);
                    }
                });
            if let Some((item, open)) = picked {
                node["selected"] = json!(item);
                out.push((id, json!({"id": item, "open": open})));
            }
        }
        "progress" => {
            let value = node.get("value").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            ui.add(egui::ProgressBar::new(value.clamp(0.0, 1.0)).show_percentage());
        }
        "separator" => {
            ui.separator();
        }
        "space" => ui.add_space(node.get("size").and_then(Value::as_f64).unwrap_or(8.0) as f32),
        "" => {}
        other => {
            ui.label(
                RichText::new(tf!(
                    "неизвестный элемент «{other}»",
                    "unknown element \"{other}\""
                ))
                .color(pal.subtext),
            );
        }
    }
}

impl TrorApp {
    pub(in crate::app) fn sync_plugin_panels(&mut self) {
        self.reset_language();
        self.plugin_status.clear();
        let mut panels = std::collections::HashMap::new();
        let mut titles = Vec::new();
        for (plugin, worker) in self.plugins.workers() {
            for def in worker.panels() {
                let key = dock::plugin_key(worker.id(), &def.id);
                titles.push((key, def.title.clone(), def.dock.clone()));
                panels.insert(
                    key,
                    PluginPanel {
                        plugin,
                        panel: def.id.clone(),
                        tree: Value::Null,
                    },
                );
            }
        }
        dock::set_plugin_panes(titles);
        self.plugin_panels = panels;
        self.plugin_ask = None;
        self.plugin_seen.clear();
        self.plugin_cursor = None;
        self.plugin_active = None;
        self.plugin_dialog = None;
        let open: Vec<u64> = self
            .plugin_panels
            .keys()
            .copied()
            .filter(|key| {
                dock::has(&self.dock, Pane::Plugin(*key))
                    || self.settings.is_detached(Pane::Plugin(*key))
            })
            .collect();
        for key in open {
            self.plugin_panel_opened(key);
        }
    }

    pub(in crate::app) fn plugin_panel_opened(&mut self, key: u64) {
        if let Some(panel) = self.plugin_panels.get(&key) {
            let message =
                json!({"method": "event", "params": {"name": "panel_open", "panel": panel.panel}});
            let (plugin, target) = (panel.plugin, self.active_target());
            self.plugin_send(plugin, message, target);
        }
    }

    pub(in crate::app) fn open_plugin_panel(&mut self, plugin: usize, panel: usize) {
        let Some(worker) = self.plugins.worker(plugin) else {
            return;
        };
        let Some(def) = worker.panels().get(panel) else {
            return;
        };
        let key = dock::plugin_key(worker.id(), &def.id);
        if self.show_plugin_pane(key) {
            self.plugin_panel_opened(key);
        }
    }

    fn show_plugin_pane(&mut self, key: u64) -> bool {
        let pane = Pane::Plugin(key);
        if self.settings.is_detached(pane) {
            let viewport = egui::ViewportId::from_hash_of(("tror_window", pane));
            self.ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
            return false;
        }
        let shown = dock::has(&self.dock, pane);
        self.settings.show(&mut self.dock, pane);
        !shown
    }

    pub(in crate::app) fn open_plugin_settings(&mut self, plugin: usize) {
        if let Some(worker) = self.plugins.worker(plugin) {
            self.plugin_dialog = Some(PluginDialog {
                plugin,
                id: String::new(),
                title: tf!("Настройки: {}", "Settings: {}", worker.name()),
                ask: Ask::Settings(worker.settings()),
            });
        }
    }

    pub(in crate::app) fn plugin_pane(&mut self, ui: &mut Ui, key: u64, pal: &Palette) {
        if self.language_view(key, ui, pal) { return; }
        let git = self.plugin_panels.get(&key)
            .and_then(|p| self.plugins.worker(p.plugin))
            .is_some_and(|worker| worker.id() == "git");
        if git {
            let roots = [self.project.root(), self.project2.root()];
            let old = self.git_second;
            if roots[1].is_none() {
                self.git_second = false;
            }
            if roots[1].is_some() {
                ui.horizontal(|ui| {
                    for (i,root) in roots.into_iter().enumerate() {
                        if let Some(root) = root {
                            let label=root.file_name().unwrap_or_default().to_string_lossy();
                            let width=(ui.available_width()/if i==0 {2.0}else{1.0}-4.0).max(16.0);
                            let button=egui::Button::selectable(self.git_second == (i==1),label).truncate();
                            if ui.add_sized([width,24.0],button).on_hover_text(root.display().to_string()).clicked() {
                                self.git_second=i==1;
                            }
                        }
                    }
                });
                ui.separator();
            }
            if old != self.git_second {
                self.plugin_panel_opened(key);
                return;
            }
        }
        let Some(panel) = self.plugin_panels.get_mut(&key) else {
            ui.add_space(12.0);
            ui.label(RichText::new(tr!("Плагин этой панели не загружен")).color(pal.subtext));
            return;
        };
        let mut out = Vec::new();
        if panel.tree["type"] == "chat" && self.plugins.worker(panel.plugin).is_some_and(|w| w.id()=="assistant") {
            self.assistant.pane(
                ui, pal, key,
                (&panel.tree, &self.agent_feed),
                (self.remotes[0].host_profiles(), self.docs.get(self.active)),
                &mut out,
            );
        } else if panel.tree["type"] == "chat" {
            super::chat::show(ui, pal, key, &panel.tree, &self.agent_feed, &mut out);
        } else if panel.tree["type"] == "scm" {
            let root = if self.git_second {self.project2.root()} else {self.project.root()};
            let stale = git && panel.tree["root"].as_str().is_some_and(|r|Some(r)!=root.and_then(Path::to_str));
            if stale {
                if ui.button(tr!("Обновить")).clicked() { out.push(("refresh".into(),json!({}))); }
            } else {
                super::scm::show(ui, pal, key, &panel.tree, &mut out);
            }
        } else if panel.tree["type"] == "connect" {
            super::forge::connect(ui, pal, key, &panel.tree, &mut out);
        } else if panel.tree["type"] == "repos" {
            super::forge::repos(ui, pal, key, &panel.tree, &mut out);
        } else if panel.tree["type"] == "remote" {
            if panel.tree["tabs"].is_array() {
                super::scm::show(ui, pal, key, &panel.tree, &mut out);
            } else {
                super::forge::remote(ui, pal, key, &panel.tree, &mut out);
            }
        } else {
            ScrollArea::vertical()
            .id_salt(("tror_plugin_pane", key))
            .auto_shrink(false)
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        if panel.tree.is_null() {
                            ui.label(RichText::new(tr!("Загрузка…")).color(pal.subtext));
                        } else {
                            render(ui, pal, key, &mut panel.tree, &mut out);
                        }
                    });
            });
        }
        let (plugin, name) = (panel.plugin, panel.panel.clone());
        let target = self.active_target();
        for (mut id, mut value) in out {
            if id == "dock_tab" {
                if let Some(worker) = self.plugins.worker(plugin)
                    && let Some(index) = worker.panels().iter().position(|p| value["panel"] == p.id)
                {
                    self.queued.push(Action::PluginPanel(plugin, index));
                }
                continue;
            }
            if id == "secret" {
                let key = value["key"].as_str().unwrap_or_default().to_owned();
                let saved = match self.plugins.worker(plugin) {
                    Some(worker) => worker.save_secret(&key, value["value"].as_str().unwrap_or_default()),
                    None => Err(tr!("плагин не загружен").into()),
                };
                id = "connected".into();
                value = match saved {
                    Ok(()) => json!({"key": key, "ok": true}),
                    Err(e) => json!({"key": key, "ok": false, "error": e}),
                };
            }
            let message = json!({"method": "event", "params": {"name": "panel", "panel": name, "id": id, "value": value}});
            self.plugin_send(plugin, message, target);
        }
    }

    pub(in crate::app) fn plugin_effect_ui(
        &mut self,
        plugin: usize,
        effect: crate::plugins::wasm::Effect,
    ) {
        use crate::plugins::wasm::Effect;
        let Some(worker) = self.plugins.worker(plugin) else {
            return;
        };
        let plugin_id = worker.id().to_owned();
        match effect {
            Effect::Prompt(id, title, value) => {
                self.plugin_dialog = Some(PluginDialog {
                    plugin,
                    id,
                    title,
                    ask: Ask::Text(value),
                });
            }
            Effect::Pick(id, title, items) => {
                self.plugin_dialog = Some(PluginDialog {
                    plugin,
                    id,
                    title,
                    ask: Ask::Pick(items, String::new(), 0),
                });
            }
            Effect::Panel(id, tree) => {
                let key = dock::plugin_key(&plugin_id, &id);
                if tree["pinned"] == true && !dock::has(&self.dock, Pane::Plugin(key))
                    && !self.settings.is_detached(Pane::Plugin(key))
                {
                    let event = json!({"method":"event","params":{"name":"panel_closed","panel":id}});
                    self.plugin_send(plugin, event, self.active_target());
                } else if let Some(panel) = self.plugin_panels.get_mut(&key) {
                    panel.tree = tree;
                }
            }
            Effect::ShowPanel(id) => {
                self.show_plugin_pane(dock::plugin_key(&plugin_id, &id));
            }
            _ => {}
        }
    }

    pub(in crate::app) fn plugin_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(dialog) = &mut self.plugin_dialog else {
            return;
        };
        let mut done = false;
        let mut answer = None;
        let settings = self
            .plugins
            .worker(dialog.plugin)
            .map(|w| w.setting_defs().to_vec())
            .unwrap_or_default();
        let modal =
            super::super::dialog(("tror_plugin_dialog", dialog.plugin), pal).show(ctx, |ui| {
                let form = matches!(dialog.ask, Ask::Settings(_));
                ui.set_width(if form { 560.0 } else { 380.0 });
                if window_header(ui, pal, &dialog.title, true) {
                    done = true;
                }
                let mut confirm = false;
                match &mut dialog.ask {
                    Ask::Text(value) => {
                        let field =
                            ui.add(TextEdit::singleline(value).desired_width(f32::INFINITY));
                        field.request_focus();
                        confirm = ui.input(|i| i.key_pressed(Key::Enter));
                    }
                    Ask::Pick(items, filter, selected) => {
                        let field = ui.add(
                            crate::widgets::search_field(filter)
                                .hint_text(tr!("фильтр"))
                                .desired_width(f32::INFINITY),
                        );
                        field.request_focus();
                        let needle = filter.to_lowercase();
                        let shown: Vec<usize> = (0..items.len())
                            .filter(|i| items[*i].to_lowercase().contains(&needle))
                            .collect();
                        if field.changed() {
                            *selected = 0;
                        }
                        if ui.input(|i| i.key_pressed(Key::ArrowDown)) {
                            *selected = (*selected + 1).min(shown.len().saturating_sub(1));
                        }
                        if ui.input(|i| i.key_pressed(Key::ArrowUp)) {
                            *selected = selected.saturating_sub(1);
                        }
                        ui.add_space(4.0);
                        ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                            for (row, index) in shown.iter().enumerate() {
                                let response = ui.add(
                                    egui::Button::selectable(row == *selected, &items[*index])
                                        .min_size(egui::vec2(ui.available_width(), 0.0)),
                                );
                                if row == *selected {
                                    response.scroll_to_me(None);
                                }
                                if response.clicked() {
                                    *selected = row;
                                    confirm = true;
                                }
                            }
                        });
                        if ui.input(|i| i.key_pressed(Key::Enter)) {
                            confirm = true;
                        }
                        if confirm {
                            match shown.get(*selected) {
                                Some(index) => {
                                    answer = Some(json!({"index": index, "value": items[*index]}))
                                }
                                None => confirm = false,
                            }
                        }
                    }
                    Ask::Settings(values) => super::settings::form(ui, pal, &settings, values),
                }
                ui.add_space(10.0);
                if form {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if dialog_button(ui, pal, tr!("Сохранить"), true) {
                            confirm = true;
                        }
                        if dialog_button(ui, pal, tr!("Отмена"), false) {
                            done = true;
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        if dialog_button(ui, pal, "OK", true) {
                            confirm = true;
                        }
                        if dialog_button(ui, pal, tr!("Отмена"), false) {
                            done = true;
                        }
                    });
                }
                if confirm && answer.is_none() {
                    answer = match &dialog.ask {
                        Ask::Text(value) => Some(json!({"value": value})),
                        Ask::Settings(values) => Some(Value::Object(values.clone())),
                        Ask::Pick(..) => None,
                    };
                }
            });
        let Some(dialog) = self.plugin_dialog.take() else {
            return;
        };
        let target = self.active_target();
        match answer {
            Some(values) if matches!(dialog.ask, Ask::Settings(_)) => {
                let now = ctx.input(|i| i.time);
                let saved = match (&values, self.plugins.worker(dialog.plugin)) {
                    (Value::Object(map), Some(worker)) => worker.save_settings(map),
                    _ => Err(tr!("плагин не загружен").into()),
                };
                match saved {
                    Ok(()) => self.plugin_send(
                        dialog.plugin,
                        json!({"method": "event", "params": {"name": "settings"}}),
                        target,
                    ),
                    Err(e) => self.notify(
                        tf!(
                            "Настройки плагина не сохранены: {e}",
                            "Plugin settings not saved: {e}"
                        ),
                        now,
                    ),
                }
                self.focus_editor = true;
            }
            Some(mut reply) => {
                reply["name"] = json!("answer");
                reply["id"] = json!(dialog.id);
                self.plugin_send(
                    dialog.plugin,
                    json!({"method": "event", "params": reply}),
                    target,
                );
                self.focus_editor = true;
            }
            None if done || modal.should_close() => self.focus_editor = true,
            None => self.plugin_dialog = Some(dialog),
        }
    }

    pub(in crate::app) fn plugin_ask_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        use crate::plugins::gate::{Question, Verdict};
        if self.plugin_ask.is_none() && self.assistant.pending() {
            self.assistant.insertion(ctx, pal, self.remotes[0].host_profiles(), self.docs.get_mut(self.active));
            return;
        }
        if self.plugin_ask.is_none() {
            self.plugin_ask = self.plugins.next_ask();
        }
        let Some(ask) = &self.plugin_ask else {
            return;
        };
        let mut verdict = None;
        let modal = super::super::dialog(("tror_plugin_ask", &ask.plugin), pal).show(ctx, |ui| {
            ui.set_width(480.0);
            match &ask.question {
                Question::Action {
                    kind,
                    title,
                    detail,
                    reason,
                } => {
                    let (what, place) = kind.split_once(':').unwrap_or((kind.as_str(), ""));
                    let file = title.rsplit(['/', '\\']).next().unwrap_or(title);
                    let wants = match what {
                        "edit" => tf!("хочет изменить {file}", "wants to change {file}"),
                        "git" | "git-history" => tf!("хочет выполнить {title}", "wants to run {title}"),
                        "db" => tf!("хочет выполнить запрос к {place}", "wants to query {place}"),
                        "write" => tf!("хочет записать файл на {place}", "wants to write a file on {place}"),
                        "read" => tf!("хочет прочитать с {place}", "wants to read from {place}"),
                        _ => tf!("хочет выполнить команду на {place}", "wants to run a command on {place}"),
                    };
                    let mut line = egui::text::LayoutJob::default();
                    let font = FontId::proportional(14.5);
                    line.append(
                        &ask.plugin,
                        0.0,
                        egui::TextFormat::simple(FontId::new(14.5, crate::theme::medium()), pal.text),
                    );
                    line.append(&format!(" {wants}"), 0.0, egui::TextFormat::simple(font, pal.text));
                    ui.add(egui::Label::new(line).wrap());
                    if !reason.is_empty() {
                        ui.add_space(2.0);
                        ui.label(RichText::new(reason).color(pal.subtext));
                    }
                    if matches!(what, "write" | "read") && title != place {
                        ui.label(RichText::new(title).small().color(pal.faint));
                    }
                    ui.add_space(10.0);
                    egui::Frame::new()
                        .fill(pal.mantle)
                        .stroke(egui::Stroke::new(1.0, pal.border))
                        .inner_margin(8.0)
                        .corner_radius(8.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let tall = if what == "edit" { 340.0 } else { 200.0 };
                            ScrollArea::both().max_height(tall).show(ui, |ui| {
                                if what == "edit" {
                                    ui.add(egui::Label::new(super::chat::diff_job(detail, pal)).selectable(true).extend());
                                } else {
                                    ui.add(
                                        egui::Label::new(RichText::new(detail).monospace())
                                            .selectable(true)
                                            .wrap(),
                                    );
                                }
                            });
                        });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let session = ui
                            .add(
                                egui::Button::new(
                                    RichText::new(tr!("Разрешить до конца сеанса")).small().color(pal.subtext),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if session.clicked() {
                            verdict = Some(Verdict::Session);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if dialog_button(ui, pal, tr!("Разрешить"), true) {
                                verdict = Some(Verdict::Allow);
                            }
                            if dialog_button(ui, pal, tr!("Отклонить"), false) {
                                verdict = Some(Verdict::Deny);
                            }
                        });
                    });
                }
                Question::Assistant(preview) => {
                    verdict = self.assistant.review(
                        ui, pal, self.remotes[0].host_profiles(), self.docs.get(self.active), preview,
                    );
                }
                Question::Domain(domain) => {
                    let mut line = egui::text::LayoutJob::default();
                    line.append(
                        &ask.plugin,
                        0.0,
                        egui::TextFormat::simple(FontId::new(14.5, crate::theme::medium()), pal.text),
                    );
                    line.append(
                        &tf!(" хочет обращаться к {domain}", " wants to connect to {domain}"),
                        0.0,
                        egui::TextFormat::simple(FontId::proportional(14.5), pal.text),
                    );
                    ui.add(egui::Label::new(line).wrap());
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(tr!(
                            "Ответ запомнится. Изменить его можно в «Управлении плагинами»."
                        ))
                        .color(pal.subtext),
                    );
                    ui.add_space(12.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if dialog_button(ui, pal, tr!("Разрешить"), true) {
                            verdict = Some(Verdict::Allow);
                        }
                        if dialog_button(ui, pal, tr!("Запретить"), false) {
                            verdict = Some(Verdict::Deny);
                        }
                    });
                }
            }
        });
        if verdict.is_none() && (modal.should_close() || ctx.input(|i| i.key_pressed(Key::Escape))) {
            verdict = Some(Verdict::Deny);
        }
        if let Some(verdict) = verdict
            && let Some(ask) = self.plugin_ask.take()
        {
            if let Question::Assistant(preview)=&ask.question { self.assistant.decision(preview,verdict); }
            ask.answer(verdict);
            self.focus_editor = true;
        }
    }
}

