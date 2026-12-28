use super::super::*;
use crate::plugins::access::{Access, Decision, Entry, Row, Rule};
use crate::plugins::gate::Verdict;
use crate::widgets::{self, Icon};
use std::sync::mpsc::{self, Receiver, TryRecvError};

struct Plugin {
    folder: PathBuf,
    name: String,
    version: String,
    network: bool,
    rows: Result<Vec<Row>, String>,
}
impl Plugin {
    fn blocked(&self) -> usize {
        self.rows
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|r| r.rule == Rule::Block)
            .count()
    }
    fn has_network(&self) -> bool {
        self.network || self.rows.as_ref().is_ok_and(|r| !r.is_empty())
    }
}

#[derive(Default)]
struct Snapshot {
    plugins: Vec<Plugin>,
    events: Vec<Entry>,
    revision: u64,
}
impl Snapshot {
    fn load(root: Option<&Path>, access: &Access) -> Self {
        let revision = access.revision();
        let plugins = root
            .map(crate::plugins::wasm::manifests)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(folder, m)| {
                let m = m.ok()?;
                let rows = access.list(&folder, &m.domains);
                Some(Plugin {
                    folder,
                    name: m.name,
                    version: m.version,
                    network: m.permissions.iter().any(|p| p == "network"),
                    rows,
                })
            })
            .collect();
        Self {
            plugins,
            events: access.journal(),
            revision,
        }
    }
}
#[derive(Default, PartialEq)]
enum Page {
    #[default]
    All,
    Addresses(PathBuf),
    Edit(PathBuf, String, Rule),
    Log,
}
#[derive(Default)]
enum Task {
    #[default]
    Read,
    Edit(PathBuf, String, String, Decision),
    Clear,
}
#[derive(Default)]
pub(in crate::app) struct AccessPanel {
    page: Page,
    filter: usize,
    prompt: usize,
    snapshot: Snapshot,
    loading: Option<Receiver<Result<Snapshot, String>>>,
    error: Option<String>,
    clearing: bool,
}
fn color(ui: &Ui, pal: &Palette, rule: Rule) -> Color32 {
    match rule {
        Rule::Allow => widgets::ok_color(ui),
        Rule::Ask => pal.subtext,
        Rule::Block => pal.warn,
        Rule::Session => pal.accent,
    }
}
fn cell(ui: &mut Ui, width: f32, text: &str, color: Color32) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, widgets::RESULT_ROW),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_width(width);
            ui.add(egui::Label::new(RichText::new(text).color(color)).truncate())
                .on_hover_text(text);
        },
    );
}
fn link(ui: &mut Ui, pal: &Palette, active: bool, icon: Icon, label: &str) -> bool {
    let width = ui.available_width();
    let response = ui
        .add_sized(
            [width, 32.],
            Button::new(RichText::new(label).color(pal.text))
                .selected(active)
                .frame_when_inactive(false)
                .truncate(),
        )
        .on_hover_text(label);
    if ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(14.), pal.text)
        .size()
        .x
        < width - 60.
    {
        widgets::paint_glyph(
            ui.painter(),
            response.rect.left_center() + egui::vec2(16., 0.),
            icon,
            if active { pal.accent } else { pal.subtext },
        );
    }
    response.clicked()
}

impl AccessPanel {
    pub(in crate::app) fn select(&mut self, path: PathBuf) {
        self.page = Page::Addresses(path);
        self.clearing = false;
    }
    pub(super) fn reset_prompt(&mut self) {
        self.prompt = 0;
    }
    pub(super) fn ask(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        plugin: &str,
        domain: &str,
    ) -> Option<Verdict> {
        let mut answer = None;
        ui.set_width((ui.ctx().content_rect().width() - 64.).clamp(182., 525.));
        widgets::title(ui, pal, tr!("Разрешить доступ к адресу?"));
        ui.add_space(6.);
        ui.add(egui::Label::new(RichText::new(plugin).color(pal.text)).wrap());
        ui.add(egui::Label::new(RichText::new(domain).monospace().color(pal.accent)).wrap());
        ui.add_space(6.);
        ui.label(RichText::new(tr!("Разрешение действует только для этого плагина и адреса. Проверка запросов ассистента сохраняется.")).color(pal.subtext));
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            for (i, s) in [
                tr!("Один раз"),
                tr!("До закрытия приложения"),
                tr!("Всегда"),
            ]
            .into_iter()
            .enumerate()
            {
                if ui.selectable_label(self.prompt == i, s).clicked() {
                    self.prompt = i
                }
            }
        });
        ui.separator();
        let (text, result) = match self.prompt {
            1 => (tr!("Разрешить на сеанс"), Verdict::Session),
            2 => (tr!("Разрешить всегда"), Verdict::Always),
            _ => (tr!("Разрешить один раз"), Verdict::Allow),
        };
        ui.horizontal_wrapped(|ui| {
            if ui.add(widgets::secondary(tr!("Отмена"), pal)).clicked() {
                answer = Some(Verdict::Deny)
            }
            if ui
                .add(Button::new(
                    RichText::new(tr!("Запретить адрес")).color(pal.warn),
                ))
                .clicked()
            {
                answer = Some(Verdict::Block)
            }
            if ui.add(widgets::primary(text, pal)).clicked() {
                answer = Some(result)
            }
        });
        answer
    }
    fn start(&mut self, ctx: egui::Context, root: Option<PathBuf>, access: Access, task: Task) {
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        self.error = None;
        std::thread::spawn(move || {
            let result = match task {
                Task::Read => Ok(()),
                Task::Clear => {
                    access.clear();
                    Ok(())
                }
                Task::Edit(dir, name, d, decision) => access.edit(&dir, &name, &d, decision),
            };
            let _ = tx.send(result.map(|_| Snapshot::load(root.as_deref(), &access)));
            ctx.request_repaint();
        });
    }
    fn sidebar(&mut self, ui: &mut Ui, pal: &Palette) {
        if link(
            ui,
            pal,
            self.page == Page::All,
            Icon::Dock,
            tr!("Все плагины"),
        ) {
            self.page = Page::All;
            self.filter = 0;
        }
        ui.separator();
        for p in &self.snapshot.plugins {
            let active =
                matches!(&self.page,Page::Addresses(path)|Page::Edit(path,..) if path==&p.folder);
            if link(
                ui,
                pal,
                active,
                if p.network {
                    Icon::Server
                } else {
                    Icon::NewTab
                },
                &p.name,
            ) {
                self.page = Page::Addresses(p.folder.clone())
            }
        }
        ui.separator();
        if link(
            ui,
            pal,
            self.page == Page::Log,
            Icon::History,
            tr!("Журнал решений"),
        ) {
            self.page = Page::Log;
            self.clearing = false;
        }
    }
    fn overview(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.horizontal_wrapped(|ui| {
            widgets::title(ui, pal, tr!("Сетевой доступ"));
            for (i, s) in [tr!("Все"), tr!("Сеть"), tr!("Есть запреты")]
                .into_iter()
                .enumerate()
            {
                if ui.selectable_label(self.filter == i, s).clicked() {
                    self.filter = i
                }
            }
        });
        let wide = ui.available_width() > 550.;
        if wide {
            let width = ui.available_width() - 355.;
            ui.horizontal(|ui| {
                for (w, title) in [
                    (width, tr!("Плагин")),
                    (102., tr!("Версия")),
                    (108., tr!("Сеть")),
                ] {
                    cell(ui, w, title, pal.subtext);
                }
            });
        }
        let mut count = 0;
        for plugin in &self.snapshot.plugins {
            let blocked = plugin.blocked();
            let network = plugin.has_network();
            if self.filter == 1 && !network || self.filter == 2 && blocked == 0 {
                continue;
            }
            count += 1;
            ui.separator();
            let (label, tint) = if plugin.rows.is_err() {
                (tr!("Ошибка").to_owned(), pal.warn)
            } else if blocked > 0 {
                (
                    tf!("Запрещено · {blocked}", "Blocked · {blocked}"),
                    pal.warn,
                )
            } else if plugin.network {
                (tr!("Доступ есть").to_owned(), widgets::ok_color(ui))
            } else {
                (tr!("Нет доступа").to_owned(), pal.subtext)
            };
            let width = ui.available_width();
            let title = if network {
                tr!("Адреса")
            } else {
                tr!("Подробнее")
            };
            if !wide {
                cell(ui, width, &plugin.name, pal.text);
            }
            ui.push_id(&plugin.folder, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if wide {
                        cell(ui, width - 355., &plugin.name, pal.text);
                        cell(ui, 102., &plugin.version, pal.subtext)
                    } else {
                        ui.small(&plugin.version);
                    }
                    cell(ui, 108., &label, tint);
                    if ui.add(widgets::secondary(title, pal)).clicked() {
                        self.page = Page::Addresses(plugin.folder.clone())
                    }
                });
            });
        }
        if count == 0 {
            ui.weak(tr!("Нет подходящих плагинов"));
        }
        ui.separator();
        ui.weak(tr!("Правила действуют отдельно для каждого плагина."));
    }
    fn log(&mut self, ui: &mut Ui, pal: &Palette) -> Task {
        let mut task = Task::Read;
        ui.horizontal_wrapped(|ui| {
            widgets::title(ui, pal, tr!("Журнал решений"));
            if !self.snapshot.events.is_empty()
                && ui.add(widgets::secondary(tr!("Очистить"), pal)).clicked()
            {
                self.clearing = true
            }
        });
        if self.clearing {
            ui.label(tr!(
                "Очистить журнал решений? Все правила доступа сохранятся."
            ));
            ui.horizontal_wrapped(|ui| {
                if ui.button(tr!("Отмена")).clicked() {
                    self.clearing = false
                }
                if ui
                    .add(widgets::danger(tr!("Очистить журнал"), pal))
                    .clicked()
                {
                    self.clearing = false;
                    task = Task::Clear
                }
            });
        }
        ui.weak(tr!(
            "Последние 100 решений за сеанс. Без содержимого запросов и ключей."
        ));
        if self.snapshot.events.is_empty() {
            ui.label(tr!("Журнал пуст"));
        }
        for item in &self.snapshot.events {
            ui.separator();
            let width = ui.available_width();
            let time = chrono::DateTime::from_timestamp(item.time, 0)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%H:%M:%S")
                        .to_string()
                })
                .unwrap_or_default();
            let tint = match item.decision {
                Decision::Set(r) => color(ui, pal, r),
                _ => pal.subtext,
            };
            if width < 560. {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(time);
                    ui.colored_label(tint, item.decision.label());
                });
                cell(ui, width, &item.plugin, pal.text);
                cell(ui, width, &item.domain, pal.accent);
            } else {
                ui.horizontal(|ui| {
                    cell(ui, 80., &time, pal.subtext);
                    cell(ui, 155., &item.plugin, pal.text);
                    cell(ui, width - 440., &item.domain, pal.accent);
                    cell(ui, 155., item.decision.label(), tint);
                });
            }
        }
        task
    }
    fn body(&mut self, ui: &mut Ui, pal: &Palette) -> Task {
        let mut task = Task::Read;
        let path = match &self.page {
            Page::All => {
                self.overview(ui, pal);
                return task;
            }
            Page::Log => return self.log(ui, pal),
            Page::Addresses(path) | Page::Edit(path, ..) => path,
        };
        let Some(plugin) = self.snapshot.plugins.iter().find(|p| &p.folder == path) else {
            ui.weak(tr!("Плагин не найден"));
            if ui.button(tr!("Все плагины")).clicked() {
                self.page = Page::All
            }
            return task;
        };
        ui.horizontal_wrapped(|ui| {
            widgets::title(ui, pal, &plugin.name);
            ui.weak(&plugin.version);
        });
        let rows = match &plugin.rows {
            Ok(v) => v,
            Err(e) => {
                ui.colored_label(pal.warn, e);
                return task;
            }
        };
        if let Page::Edit(folder, domain, choice) = &mut self.page {
            let mut back = false;
            let Some(row) = rows.iter().find(|r| r.domain == *domain) else {
                self.page = Page::Addresses(folder.clone());
                return task;
            };
            ui.separator();
            ui.add(
                egui::Label::new(RichText::new(&row.domain).color(pal.accent).monospace()).wrap(),
            );
            ui.horizontal_wrapped(|ui| {
                ui.weak(tr!("Сейчас"));
                ui.colored_label(color(ui, pal, row.rule), row.rule.label());
            });
            ui.horizontal_wrapped(|ui| {
                for (rule, s) in [
                    (Rule::Allow, tr!("Разрешать")),
                    (Rule::Ask, tr!("Спрашивать")),
                    (Rule::Block, tr!("Запретить")),
                ] {
                    ui.selectable_value(choice, rule, s);
                }
            });
            ui.label(match choice {
                Rule::Block => tr!(
                    "Новые запросы к этому адресу будут отклонены. Остальные правила сохранятся."
                ),
                Rule::Ask => tr!("Перед обращением TrorPad предложит выбрать срок доступа."),
                _ => tr!(
                    "Плагин сможет обращаться к этому адресу без отдельного разрешения на домен."
                ),
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if row.custom
                    && ui
                        .button(if row.declared {
                            tr!("Вернуть правило манифеста")
                        } else {
                            tr!("Забыть решение")
                        })
                        .clicked()
                {
                    task = Task::Edit(
                        folder.clone(),
                        plugin.name.clone(),
                        domain.clone(),
                        Decision::Reset,
                    );
                    back = true;
                }
                if ui.button(tr!("Отмена")).clicked() {
                    back = true
                }
                let apply = if *choice == Rule::Block {
                    widgets::danger(tr!("Заблокировать"), pal)
                } else {
                    widgets::primary(tr!("Применить"), pal)
                };
                if ui.add_enabled(*choice != Rule::Session, apply).clicked() {
                    task = Task::Edit(
                        folder.clone(),
                        plugin.name.clone(),
                        domain.clone(),
                        Decision::Set(*choice),
                    );
                    back = true
                }
            });
            if back {
                self.page = Page::Addresses(folder.clone())
            }
            return task;
        }
        if rows.is_empty() {
            ui.separator();
            ui.label(if plugin.network {
                tr!("Пока нет адресов. При первом обращении TrorPad запросит разрешение.")
            } else {
                tr!("Прямой доступ к сети не заявлен.")
            });
        } else {
            let width = ui.available_width();
            let wide = width >= 560.;
            if wide {
                ui.horizontal(|ui| {
                    for (w, s) in [
                        (width - 390., tr!("Адрес")),
                        (115., tr!("Источник")),
                        (116., tr!("Правило")),
                    ] {
                        cell(ui, w, s, pal.subtext);
                    }
                });
            }
            for row in rows {
                ui.separator();
                if !wide {
                    cell(ui, width, &row.domain, pal.text)
                }
                ui.push_id(&row.domain, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if wide {
                            cell(ui, width - 390., &row.domain, pal.text)
                        }
                        let source = if row.declared {
                            tr!("Манифест")
                        } else {
                            tr!("Вручную")
                        };
                        if wide {
                            cell(ui, 115., source, pal.subtext);
                            cell(ui, 116., row.rule.label(), color(ui, pal, row.rule));
                        } else {
                            ui.weak(source);
                            ui.colored_label(color(ui, pal, row.rule), row.rule.label());
                        }
                        if ui.add(widgets::secondary(tr!("Изменить"), pal)).clicked() {
                            self.page = Page::Edit(
                                plugin.folder.clone(),
                                row.domain.clone(),
                                if row.rule == Rule::Session {
                                    Rule::Ask
                                } else {
                                    row.rule
                                },
                            );
                        }
                    });
                });
            }
        }
        ui.separator();
        ui.weak(tr!("Ваши правила имеют приоритет над манифестом."));
        task
    }
    pub(in crate::app) fn ui(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        (root, access): (Option<PathBuf>, Access),
    ) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    ui.spinner();
                    return;
                }
                Err(TryRecvError::Disconnected) => self.error = Some(tr!("Ошибка").into()),
                Ok(Err(e)) => self.error = Some(e),
                Ok(Ok(snapshot)) => self.snapshot = snapshot,
            }
            self.loading = None;
        }
        if self.snapshot.revision != access.revision() && self.error.is_none() {
            self.start(ui.ctx().clone(), root, access, Task::Read);
            ui.spinner();
            return;
        }
        let mut task = Task::Read;
        if let Some(e) = &self.error {
            ui.colored_label(pal.warn, e);
            if ui.button(tr!("Обновить")).clicked() {
                self.start(ui.ctx().clone(), root, access, Task::Read);
                return;
            }
        }
        let wide = ui.available_width() >= 755.;
        let size = ui.available_size();
        let mut content = |ui: &mut Ui, panel: &mut Self| {
            let salt = match panel.page {
                Page::All => 0,
                Page::Log => 1,
                Page::Edit(..) => 2,
                Page::Addresses(..) => 3,
            };
            ScrollArea::vertical()
                .id_salt(("plugin_network", salt))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if !wide {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .selectable_label(panel.page == Page::All, tr!("Все плагины"))
                                .clicked()
                            {
                                panel.page = Page::All;
                                panel.filter = 0
                            }
                            if ui
                                .selectable_label(panel.page == Page::Log, tr!("Журнал решений"))
                                .clicked()
                            {
                                panel.page = Page::Log;
                                panel.clearing = false
                            }
                        });
                        ui.separator();
                    }
                    task = panel.body(ui, pal);
                });
        };
        if wide {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(204., size.y),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt("network_plugins")
                            .auto_shrink([false, false])
                            .show(ui, |ui| self.sidebar(ui, pal));
                    },
                );
                ui.separator();
                ui.vertical(|ui| content(ui, self));
            });
        } else {
            content(ui, self);
        }
        if !matches!(task, Task::Read) {
            self.start(ui.ctx().clone(), root, access, task);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    #[test]
    #[ignore]
    fn ui_network_access_edits_manifest_and_clears_log() {
        for (width, dark) in [(248., true), (980., true), (248., false), (980., false)] {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("demo");
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("plugin.json"),r#"{"id":"demo","version":"1.0","name":"Demo","domains":["api.example.org"],"permissions":["network"]}"#).unwrap();
            let access = Access::default();
            let root = dir.path().to_owned();
            let network = access.clone();
            let state = AccessPanel {
                snapshot: Snapshot::load(Some(&root), &network),
                ..Default::default()
            };
            let mut h = Harness::builder()
                .with_context_setup(|ctx| {
                    crate::theme::install_fonts(ctx, None, None, &[], 4).unwrap()
                })
                .with_size(egui::vec2(width, 540.))
                .build_ui_state(
                    move |ui, s: &mut AccessPanel| {
                        let pal = crate::theme::palette(dark, 0, &Default::default());
                        crate::theme::apply(ui.ctx(), &pal, dark, 6, 14.);
                        s.ui(ui, &pal, (Some(root.clone()), network.clone()));
                        assert!(
                            ui.min_rect().width() <= width + 1.,
                            "{width} {dark} {:?}",
                            ui.min_rect()
                        );
                    },
                    state,
                );
            let settle = |h: &mut Harness<AccessPanel>| {
                h.run_steps(4);
                for _ in 0..100 {
                    if h.state().loading.is_none() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    h.run_steps(2);
                }
                assert!(h.state().loading.is_none());
                assert!(h.state().error.is_none());
            };
            settle(&mut h);
            h.get_by_label("Адреса").click();
            settle(&mut h);
            h.get_by_label("Разрешено");
            h.get_by_label("Изменить").click();
            settle(&mut h);
            h.get_by_label("Запретить").click();
            settle(&mut h);
            h.get_by_label("Заблокировать").click();
            settle(&mut h);
            h.get_by_label("Запрещено");
            h.get_by_label("Журнал решений").click();
            settle(&mut h);
            h.get_by_label("Очистить").click();
            settle(&mut h);
            h.get_by_label("Очистить журнал").click();
            settle(&mut h);
            h.get_by_label("Журнал пуст");
            assert_eq!(access.list(&folder, &[]).unwrap()[0].rule, Rule::Block);
            h.state_mut().select(folder.clone());
            settle(&mut h);
            h.get_by_label("Изменить").click();
            settle(&mut h);
            h.get_by_label("Вернуть правило манифеста").click();
            settle(&mut h);
            h.get_by_label("Разрешено");
        }
    }
}
