use super::super::*;
use crate::plugins::{
    assistant::{Permit, Preview, Scope, mask},
    gate::Verdict,
};
use crate::remote;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};

#[derive(Default, Serialize, Deserialize)]
pub(in crate::app) struct Assistant {
    rules: BTreeMap<String, Rules>,
    log: VecDeque<Entry>,
    #[serde(skip)]
    page: Page,
    #[serde(skip)]
    editing: Option<String>,
    #[serde(skip)]
    pending: Option<(Permit, String)>,
}
#[derive(Default, Clone, Copy, PartialEq)]
enum Page {
    #[default]
    Chat,
    Rules,
    Log,
}
#[derive(Serialize, Deserialize, Clone, Copy)]
struct Rules {
    enabled: bool,
    selection: bool,
    file: bool,
    insert: bool,
}
impl Default for Rules {
    fn default() -> Self {
        Self {
            enabled: true,
            selection: true,
            file: true,
            insert: true,
        }
    }
}
impl Rules {
    fn allows(self, scope: Scope) -> bool {
        self.enabled
            && match scope {
                Scope::Question => true,
                Scope::Selection => self.selection,
                Scope::File => self.file,
                Scope::Insert => self.insert,
            }
    }
}
#[derive(Serialize, Deserialize)]
struct Entry {
    time: i64,
    profile: Option<String>,
    scope: Scope,
    result: ActionResult,
}
#[derive(Serialize, Deserialize)]
enum ActionResult {
    Blocked,
    Cancelled,
    Approved,
    Inserted,
}
fn label(profile: Option<&str>) -> &str {
    profile.unwrap_or(tr!("Локальные файлы"))
}
fn production(store: &remote::Store, name: Option<&str>) -> bool {
    name.is_some_and(|s| {
        store
            .find::<remote::Profile>(s)
            .is_none_or(|p| p.production)
    })
}
fn active(doc: Option<&Document>) -> Option<&str> {
    doc.and_then(|d| d.remote.as_ref())
        .map(|(name, _)| name.as_str())
}
fn chip(tree: &Value, id: &str) -> bool {
    tree["chips"]
        .as_array()
        .is_some_and(|list| list.iter().any(|c| c["id"] == id && c["on"] == true))
}
fn requested(message: &Value, tree: &Value, doc: Option<&Document>) -> Option<Scope> {
    let params = &message["params"];
    let id = params["id"].as_str()?;
    match id {
        "suggest" | "explain" | "review" | "improve" => Some(Scope::Selection),
        "send" if chip(tree, "file") => Some(Scope::File),
        "send" if chip(tree, "selection") && doc.is_some_and(Document::has_selection) => {
            Some(Scope::Selection)
        }
        "send" => Some(Scope::Question),
        "insert" => Some(Scope::Insert),
        _ => None,
    }
}
impl Assistant {
    fn rules(&self, store: &remote::Store, name: Option<&str>) -> Rules {
        let mut r = self
            .rules
            .get(name.unwrap_or_default())
            .copied()
            .unwrap_or_default();
        if production(store, name) {
            r.file = false;
            r.insert = false
        }
        if name.is_some_and(|s| store.find::<remote::Profile>(s).is_none()) {
            r.enabled = false
        }
        r
    }
    fn permit(
        &self,
        store: &remote::Store,
        doc: Option<&Document>,
        scope: Option<Scope>,
    ) -> Permit {
        let name = active(doc);
        let rules = self.rules(store, name);
        let allowed = scope.is_none_or(|s| rules.allows(s));
        Permit {
            profile: name.map(str::to_owned),
            scope,
            enabled: rules.enabled && allowed,
            production: production(store, name),
            document: doc.map(|d| (d.id, d.version, d.sel)),
            generation: remote::Store::generation(),
        }
    }
    fn current(&self, store: &remote::Store, doc: Option<&Document>, permit: &Permit) -> bool {
        permit.enabled && permit == &self.permit(store, doc, permit.scope)
    }
    fn record(&mut self, permit: &Permit, result: ActionResult) {
        let Some(scope) = permit.scope else { return };
        self.log.push_front(Entry {
            time: chrono::Utc::now().timestamp(),
            profile: permit.profile.clone(),
            scope,
            result,
        });
        self.log.truncate(100);
    }
    pub(super) fn prepare(
        &mut self,
        store: &remote::Store,
        doc: Option<&Document>,
        tree: &Value,
        message: &mut Value,
    ) -> Result<Option<Permit>, String> {
        let scope = requested(message, tree, doc);
        let permit = self.permit(store, doc, scope);
        let rules = self.rules(store, active(doc));
        let whole = scope == Some(Scope::Selection)
            && !rules.file
            && doc.is_some_and(|d| d.has_selection() && d.selection().len() == d.len());
        let forbidden = scope.is_some()
            && (!permit.enabled
                || whole
                || (scope == Some(Scope::Insert) && doc.is_none_or(Document::multi)));
        if forbidden {
            self.record(&permit, ActionResult::Blocked);
            return Err(
                tr!("Действие запрещено для этого профиля. Проверьте права и выделение.").into(),
            );
        }
        if scope == Some(Scope::Insert) {
            if let Some(code) = message["params"]["value"]["code"]
                .as_str()
                .filter(|s| !s.is_empty())
            {
                self.pending = Some((permit, code.to_owned()))
            }
            return Ok(None);
        }
        if scope.is_some() {
            self.page = Page::Chat;
            if let Some(text) = message.pointer_mut("/params/value/text")
                && let Some(s) = text.as_str()
            {
                *text = Value::String(mask(s))
            }
        }
        Ok(Some(permit))
    }
    pub(in crate::app) fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn insertion(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        store: &remote::Store,
        doc: Option<&mut Document>,
    ) {
        let Some((permit, code)) = self.pending.take() else {
            return;
        };
        let Some(doc) = doc.filter(|d| !d.multi() && self.current(store, Some(d), &permit)) else {
            self.record(&permit, ActionResult::Blocked);
            return;
        };
        let mut result = None;
        let modal = dialog("assistant_insert", pal).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 60.).clamp(170., 560.));
            ui.heading(tr!("Вставить ответ в редактор?"));
            ui.strong(doc.location().unwrap_or_else(|| doc.title()));
            ui.label(tr!("Изменится только буфер редактора. Для записи файла понадобится отдельное сохранение."));
            ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.45).show(ui, |ui| {
                if doc.has_selection() {
                    ui.weak(tr!("Заменить выделение"));
                    ui.add(egui::Label::new(RichText::new(doc.slice(doc.selection()).chars().take(4000).collect::<String>()).monospace().color(pal.warn)).wrap());
                }
                ui.weak(tr!("Вставка в редактор"));
                ui.add(egui::Label::new(RichText::new(&code).monospace()).wrap());
            });
            ui.horizontal_wrapped(|ui| {
                if ui.add(crate::widgets::secondary(tr!("Отмена"), pal)).clicked() { result = Some(false) }
                if ui.add(crate::widgets::primary(tr!("Вставить"), pal)).clicked() { result = Some(true) }
            });
        });
        if result == Some(true) {
            doc.replace(
                doc.selection(),
                &code,
                crate::text::document::EditKind::Other,
            );
            self.record(&permit, ActionResult::Inserted)
        } else if result == Some(false) || modal.should_close() {
            self.record(&permit, ActionResult::Cancelled)
        } else {
            self.pending = Some((permit, code))
        }
    }
    pub(super) fn review(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        store: &remote::Store,
        doc: Option<&Document>,
        preview: &Preview,
    ) -> Option<Verdict> {
        let current = self.current(store, doc, &preview.permit);
        let mut verdict = None;
        let size = ui.ctx().content_rect().size();
        ui.set_width((size.x - 60.).clamp(170., 690.));
        ui.heading(tr!("Проверка перед отправкой"));
        ui.horizontal_wrapped(|ui| {
            ui.strong(label(preview.permit.profile.as_deref()));
            if preview.permit.production {
                ui.colored_label(pal.warn, "PROD");
            }
            ui.label(preview.permit.scope.unwrap_or(Scope::Question).label());
            ui.weak(crate::widgets::size_label(preview.body.len()));
        });
        ui.label(format!("{} · {}", preview.model, preview.destination));
        let n = preview.masked;
        if n > 0 {
            ui.colored_label(
                pal.warn,
                tf!("Скрыто значений · {n}", "Masked values · {n}"),
            );
        }
        ui.weak(tr!(
            "Проверьте текст, включая предыдущие сообщения. Маскировка может пропустить секреты."
        ));
        ScrollArea::vertical()
            .id_salt("assistant_payload")
            .max_height(size.y * 0.43)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (role, text) in &preview.messages {
                    ui.separator();
                    ui.colored_label(
                        pal.accent,
                        match role.as_str() {
                            "user" => tr!("Вы"),
                            "assistant" => tr!("ИИ-ассистент"),
                            _ => tr!("Системные инструкции"),
                        },
                    );
                    ui.add(
                        egui::Label::new(RichText::new(text).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
                ui.collapsing(tr!("Полный запрос JSON"), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&preview.body).monospace())
                            .wrap()
                            .selectable(true),
                    );
                });
            });
        if !current {
            ui.colored_label(
                pal.warn,
                tr!("Файл, выделение или профиль изменились. Подготовьте запрос заново."),
            );
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(crate::widgets::secondary(tr!("Отмена"), pal))
                .clicked()
            {
                verdict = Some(Verdict::Deny)
            }
            if ui
                .add_enabled(
                    current,
                    crate::widgets::primary(tr!("Подтвердить отправку"), pal),
                )
                .clicked()
            {
                verdict = Some(Verdict::Allow)
            }
        });
        verdict
    }
    pub(super) fn decision(&mut self, preview: &Preview, verdict: Verdict) {
        self.record(
            &preview.permit,
            if verdict == Verdict::Allow {
                ActionResult::Approved
            } else {
                ActionResult::Cancelled
            },
        );
    }

    fn navigate(&mut self, ui: &mut Ui, store: &remote::Store, name: Option<&str>, wide: bool) {
        if wide {
            ui.weak(tr!("Профили хостов"));
            for profile in std::iter::once(None).chain(
                store
                    .iter::<remote::Profile>()
                    .map(|p| Some(p.name.as_str())),
            ) {
                let selected = if self.page == Page::Rules {
                    self.editing.as_deref()
                } else {
                    name
                };
                let title = if production(store, profile) {
                    format!("PROD · {}", label(profile))
                } else {
                    label(profile).to_owned()
                };
                if ui
                    .add_sized(
                        [ui.available_width(), 26.],
                        Button::selectable(selected == profile && self.page != Page::Log, &title)
                            .truncate(),
                    )
                    .on_hover_text(title)
                    .clicked()
                {
                    self.editing = profile.map(str::to_owned);
                    self.page = Page::Rules;
                }
            }
            ui.separator();
        }
        let mut pages = |ui: &mut Ui| {
            for (id, text) in [
                (Page::Chat, tr!("Запрос")),
                (Page::Rules, tr!("Права профиля")),
                (Page::Log, tr!("Журнал действий")),
            ] {
                if ui.selectable_label(self.page == id, text).clicked() {
                    self.page = id;
                    self.editing = name.map(str::to_owned);
                }
                if wide {
                    ui.end_row()
                }
            }
        };
        if wide {
            ui.vertical(pages);
        } else {
            ui.horizontal_wrapped(&mut pages);
        }
    }
    fn settings(&mut self, ui: &mut Ui, store: &remote::Store, pal: &Palette) {
        egui::ComboBox::from_id_salt("ai_profile")
            .selected_text(label(self.editing.as_deref()))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.editing, None, tr!("Локальные файлы"));
                for p in store.iter::<remote::Profile>() {
                    ui.selectable_value(&mut self.editing, Some(p.name.clone()), &p.name);
                }
            })
            .response
            .accessible_name(tr!("Профили хостов"));
        let profile = self.editing.as_deref();
        let prod = production(store, profile);
        if prod {
            ui.colored_label(
                pal.warn,
                tr!("PROD · только чтение. Весь файл и вставка ответа заблокированы."),
            );
        }
        let rules = self
            .rules
            .entry(profile.unwrap_or_default().into())
            .or_default();
        ui.checkbox(&mut rules.enabled, tr!("Разрешить запросы"));
        ui.add_enabled_ui(rules.enabled, |ui| {
            ui.checkbox(&mut rules.selection, tr!("Отправлять выделение"));
            if prod {
                ui.add_enabled(
                    false,
                    egui::Checkbox::new(&mut false, tr!("Отправлять весь файл")),
                );
                ui.add_enabled(
                    false,
                    egui::Checkbox::new(&mut false, tr!("Вставлять ответ в редактор")),
                );
            } else {
                ui.checkbox(&mut rules.file, tr!("Отправлять весь файл"));
                ui.checkbox(&mut rules.insert, tr!("Вставлять ответ в редактор"));
            }
        });
        ui.separator();
        ui.weak(tr!(
            "Подтверждение перед каждой отправкой. Профиль запроса определяется открытым файлом."
        ));
        if ui
            .add(crate::widgets::secondary(tr!("К запросу"), pal))
            .clicked()
        {
            self.page = Page::Chat
        }
    }
    fn journal(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.horizontal_wrapped(|ui| {
            ui.strong(tr!("Журнал действий"));
            if ui
                .add(crate::widgets::secondary(tr!("Очистить"), pal))
                .clicked()
            {
                self.log.clear()
            }
        });
        ui.weak(tr!(
            "Последние 100 действий на этом компьютере. Текст и код в журнал не записываются."
        ));
        if self.log.is_empty() {
            ui.label(tr!("Журнал пуст"));
        }
        for e in &self.log {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if let Some(dt) = chrono::DateTime::from_timestamp(e.time, 0) {
                    ui.weak(
                        dt.with_timezone(&chrono::Local)
                            .format("%d.%m %H:%M:%S")
                            .to_string(),
                    );
                }
                ui.strong(label(e.profile.as_deref()));
                ui.label(e.scope.label());
                let (color, result) = match e.result {
                    ActionResult::Blocked => (pal.warn, tr!("Запрещено")),
                    ActionResult::Cancelled => (pal.subtext, tr!("Отменено")),
                    ActionResult::Approved => (crate::widgets::ok_color(ui), tr!("Подтверждено")),
                    ActionResult::Inserted => (crate::widgets::ok_color(ui), tr!("Вставлено")),
                };
                ui.colored_label(color, result);
            });
        }
    }
    pub(super) fn pane(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        key: u64,
        (tree, feed): (&Value, &[super::Activity]),
        (store, doc): (&remote::Store, Option<&Document>),
        out: &mut Vec<(String, Value)>,
    ) {
        let name = active(doc);
        let key = egui::Id::unique((key, name)).value();
        let wide = ui.available_width() >= 720.;
        let full = ui.available_size();
        let mut show = |ui: &mut Ui, state: &mut Self| {
            if state.page != Page::Chat {
                ScrollArea::vertical()
                    .id_salt("assistant_settings")
                    .show(ui, |ui| {
                        if state.page == Page::Rules {
                            state.settings(ui, store, pal)
                        } else {
                            state.journal(ui, pal)
                        }
                    });
                return;
            }
            let rules = state.rules(store, name);
            let prod = production(store, name);
            ui.horizontal_wrapped(|ui| {
                if prod {
                    ui.colored_label(pal.warn, "PROD");
                }
                ui.strong(label(name));
                if !rules.insert {
                    ui.weak(tr!("Только чтение"));
                }
                if !rules.enabled {
                    ui.colored_label(pal.warn, tr!("Запросы выключены"));
                } else if (chip(tree, "file") && !rules.file)
                    || (chip(tree, "selection") && !rules.selection)
                {
                    ui.colored_label(pal.warn, tr!("Отключите запрещённые вложения."));
                } else {
                    ui.weak(tr!("Проверка перед отправкой"));
                }
            });
            let mut view = tree.clone();
            view["editable"] =
                Value::Bool(rules.insert && rules.enabled && doc.is_some_and(|d| !d.multi()));
            view["review"] = Value::Bool(true);
            view["enabled"] = Value::Bool(
                rules.enabled
                    && (!chip(tree, "file") || rules.file)
                    && (!chip(tree, "selection") || rules.selection),
            );
            view["empty"] = Value::String(
                tr!(
                    "Добавьте выделение или файл. Выключите оба вложения, чтобы спросить без кода."
                )
                .into(),
            );
            if !rules.enabled || !rules.selection {
                view["suggestions"] = Value::Null
            }
            if let Some(items) = view["chips"].as_array_mut() {
                for item in items {
                    let file = item["id"] == "file";
                    let allowed = if file { rules.file } else { rules.selection };
                    item["disabled"] = Value::Bool(!allowed && item["on"] != true);
                    item["label"] = Value::String(
                        if file {
                            tr!("Весь файл")
                        } else {
                            tr!("Выделение")
                        }
                        .into(),
                    );
                }
            }
            let height = ui.available_height();
            if height < 260. {
                ScrollArea::vertical().id_salt("small_chat").show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 304.),
                        Layout::top_down(Align::Min),
                        |ui| super::chat::show(ui, pal, key, &view, feed, out),
                    );
                });
            } else {
                super::chat::show(ui, pal, key, &view, feed, out)
            }
        };
        if wide {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(188., full.y),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt("assistant_nav")
                            .auto_shrink([false, false])
                            .show(ui, |ui| self.navigate(ui, store, name, true));
                    },
                );
                ui.separator();
                ui.vertical(|ui| show(ui, self));
            });
        } else {
            self.navigate(ui, store, name, false);
            ui.separator();
            show(ui, self);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;
    fn profiles() -> remote::Store {
        let mut store = remote::Store::default();
        store.profiles.push(remote::Profile {
            production: true,
            ..remote::Profile::new("shop.example".into())
        });
        store
            .profiles
            .push(remote::Profile::new("stage.example".into()));
        store
    }
    fn document(name: &str) -> Document {
        let mut d = Document::open_remote(1, name, "/www/export.php", b"12345".to_vec()).unwrap();
        d.sel = (0, 3);
        d
    }
    fn chat() -> Value {
        json!({"title":"Новый разговор","placeholder":"Спросите о коде","messages":[],"model":{"label":"Ollama"},"chips":[{"id":"file","icon":"file","on":false},{"id":"selection","icon":"selection","on":true}]})
    }
    #[test]
    fn assistant_prod_and_unknown_profiles_cannot_override_restrictions() {
        let store = profiles();
        let mut state = Assistant::default();
        let mut doc = document("shop.example");
        let mut tree = chat();
        let mut msg = json!({"params":{"id":"send","value":{"text":"token = custom_value"}}});
        let permit = state
            .prepare(&store, Some(&doc), &tree, &mut msg)
            .unwrap()
            .unwrap();
        assert_eq!(permit.scope, Some(Scope::Selection));
        assert!(!msg.to_string().contains("custom_value"));
        assert!(state.current(&store, Some(&doc), &permit));
        doc.sel = (0, 5);
        assert!(!state.current(&store, Some(&doc), &permit));
        assert!(state.prepare(&store, Some(&doc), &tree, &mut msg).is_err());
        doc.sel = (0, 3);
        tree["chips"][0]["on"] = json!(true);
        assert!(state.prepare(&store, Some(&doc), &tree, &mut msg).is_err());
        let mut insert = json!({"params":{"id":"insert","value":{"code":"private_answer"}}});
        assert!(
            state
                .prepare(&store, Some(&doc), &tree, &mut insert)
                .is_err()
        );
        assert!(!state.pending());
        let stage = document("stage.example");
        assert!(
            state
                .prepare(&store, Some(&stage), &tree, &mut insert)
                .unwrap()
                .is_none()
        );
        assert!(state.pending());
        state
            .rules
            .entry("stage.example".into())
            .or_default()
            .enabled = false;
        assert!(
            state
                .prepare(
                    &store,
                    Some(&stage),
                    &tree,
                    &mut json!({"params":{"id":"review"}})
                )
                .is_err()
        );
        assert!(
            state
                .prepare(&store, Some(&document("lost")), &tree, &mut msg)
                .is_err()
        );
        let data = serde_json::to_string(&state).unwrap();
        assert!(
            !data.contains("private_answer")
                && !data.contains("custom_value")
                && !data.contains("export.php")
        );
        let restored: Assistant = serde_json::from_str(&data).unwrap();
        assert!(!restored.pending());
        assert!(!restored.rules(&store, Some("stage.example")).enabled);
        assert!(restored.rules(&store, None).enabled);
        assert!(!restored.rules(&store, Some("shop.example")).insert);
    }
    #[test]
    #[ignore]
    fn ui_assistant_profile_permissions_and_log() {
        for (width, dark) in [(240., true), (980., true), (240., false), (980., false)] {
            let store = profiles();
            let doc = document("shop.example");
            let tree = chat();
            let mut state = Assistant::default();
            let p = state.permit(&store, Some(&doc), Some(Scope::File));
            state.record(&p, ActionResult::Blocked);
            let mut h = Harness::builder()
                .with_context_setup(|ctx| {
                    crate::theme::install_fonts(ctx, None, None, &[], 4).unwrap()
                })
                .with_size(egui::vec2(width, 540.))
                .build_ui_state(
                    move |ui, s: &mut Assistant| {
                        let pal = crate::theme::palette(dark, 0, &Default::default());
                        crate::theme::apply(ui.ctx(), &pal, dark, 6, 14.);
                        s.pane(
                            ui,
                            &pal,
                            1,
                            (&tree, &[]),
                            (&store, Some(&doc)),
                            &mut Vec::new(),
                        );
                    },
                    state,
                );
            h.run_steps(4);
            h.get_by_label("Только чтение");
            h.get_by_label("Права профиля").click();
            h.run_steps(4);
            h.get_by_label("PROD · только чтение. Весь файл и вставка ответа заблокированы.");
            h.get_by_label("Отправлять выделение").click();
            h.run_steps(3);
            assert!(!h.state().rules["shop.example"].selection);
            h.get_by_label("Журнал действий").click();
            h.run_steps(4);
            h.get_by_label("Запрещено");
            h.get_by_label("Очистить").click();
            h.run_steps(3);
            h.get_by_label("Журнал пуст");
        }
    }
    #[test]
    #[ignore]
    fn ui_assistant_insert_requires_matching_selection() {
        let mut h = Harness::builder()
            .with_context_setup(|ctx| crate::theme::install_fonts(ctx, None, None, &[], 4).unwrap())
            .with_size(egui::vec2(800., 600.))
            .build_ui_state(
                |ui, (s, d, store): &mut (Assistant, Document, remote::Store)| {
                    let pal = crate::theme::palette(true, 0, &Default::default());
                    s.insertion(ui.ctx(), &pal, store, Some(d))
                },
                (Assistant::default(), document("stage.example"), profiles()),
            );
        let start = |state: &mut (Assistant, Document, remote::Store)| {
            let (s, d, store) = state;
            let mut insert = json!({"params":{"id":"insert","value":{"code":"abc"}}});
            s.prepare(store, Some(d), &chat(), &mut insert).unwrap();
        };
        start(h.state_mut());
        h.run_steps(4);
        h.get_by_label("Отмена").click();
        h.run_steps(4);
        assert_eq!(h.state().1.rope.to_string(), "12345");
        start(h.state_mut());
        h.run_steps(4);
        h.state_mut().1.sel = (1, 3);
        h.run_steps(4);
        assert!(!h.state().0.pending());
        assert_eq!(h.state().1.rope.to_string(), "12345");
        start(h.state_mut());
        h.run_steps(4);
        h.get_by_label("Вставить").click();
        h.run_steps(4);
        assert_eq!(h.state().1.rope.to_string(), "1abc45");
        assert!(h.state().1.dirty());
    }
    #[test]
    #[ignore]
    fn ui_assistant_review_requires_explicit_confirmation() {
        let store = profiles();
        let doc = document("shop.example");
        let s = Assistant::default();
        let permit = s.permit(&store, Some(&doc), Some(Scope::Selection));
        let body =
            json!({"model":"sample","messages":[{"role":"user","content":"token = 'sensitive'"}]})
                .to_string();
        let preview = crate::plugins::assistant::Turns::default()
            .preview(&permit, "http://localhost:11434/v1/chat/completions", &body)
            .unwrap();
        let mut h = Harness::builder()
            .with_context_setup(|ctx| crate::theme::install_fonts(ctx, None, None, &[], 4).unwrap())
            .with_size(egui::vec2(800., 540.))
            .build_ui_state(
                move |ui, verdict: &mut Option<Verdict>| {
                    let pal = crate::theme::palette(true, 0, &Default::default());
                    dialog("review", &pal).show(ui.ctx(), |ui| {
                        if let Some(v) = s.review(ui, &pal, &store, Some(&doc), &preview) {
                            *verdict = Some(v)
                        }
                    });
                },
                None,
            );
        h.run_steps(4);
        h.get_by_label("Скрыто значений · 1");
        assert!(h.query_by_label_contains("sensitive").is_none());
        assert!(h.state().is_none());
        h.get_by_label("Подтвердить отправку").click();
        h.run_steps(4);
        assert_eq!(*h.state(), Some(Verdict::Allow));
    }
}
