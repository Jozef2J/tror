use super::super::*;
use crate::widgets::Lit;

#[derive(Default)]
pub(in crate::app) struct Manager {
    install: Option<(PathBuf, crate::plugins::wasm::Manifest)>,
    remove: Option<(PathBuf, String)>,
    log: Option<String>,
    error: Option<String>,
    browse: bool,
    loading: Option<std::sync::mpsc::Receiver<Result<Vec<Entry>, String>>>,
    catalog: Option<Result<Vec<Entry>, String>>,
    downloading: Option<(String, std::sync::mpsc::Receiver<Result<PathBuf, String>>)>,
}

use crate::plugins::catalog::Entry;

fn poll(manager: &mut Manager, ctx: &egui::Context) {
    if manager.catalog.is_none() && manager.loading.is_none() {
        manager.loading = Some(crate::plugins::catalog::load());
    }
    if let Some(rx) = &manager.loading {
        match rx.try_recv() {
            Ok(result) => {
                manager.catalog = Some(result);
                manager.loading = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(200))
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => manager.loading = None,
        }
    }
    if let Some((id, rx)) = &manager.downloading {
        match rx.try_recv() {
            Ok(result) => {
                let id = id.clone();
                manager.downloading = None;
                match result
                    .and_then(|path| crate::plugins::peek_manifest(&path).map(|m| (path, m)))
                {
                    Ok((_, m)) if m.id != id => {
                        manager.error = Some(tf!(
                            "В архиве другой плагин: {}",
                            "The archive holds another plugin: {}",
                            m.id
                        ));
                    }
                    Ok(found) => {
                        manager.install = Some(found);
                        manager.error = None;
                    }
                    Err(e) => {
                        manager.error =
                            Some(tf!("Не удалось скачать: {e}", "Could not download: {e}"))
                    }
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(200))
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => manager.downloading = None,
        }
    }
}

fn revoked(manager: &Manager, id: &str) -> bool {
    matches!(&manager.catalog, Some(Ok(list)) if list.iter().any(|e| e.id == id && e.revoked))
}

fn permission(name: &str) -> &'static str {
    match name {
        "fs" => tr!("чтение и запись файлов в открытой папке проекта"),
        "network" => tr!("запросы в интернет (HTTP)"),
        "hosts" => {
            tr!("файлы на удалённых хостах из ваших профилей (пароли плагину не передаются)")
        }
        "db" => tr!(
            "запросы к базам данных из ваших профилей — каждый раз с вашего подтверждения (пароли плагину не передаются)"
        ),
        "git" => tr!(
            "команды Git в папке проекта — изменения и отправка с вашего подтверждения (нужен установленный Git)"
        ),
        "console" => tr!(
            "выполнение команд на этом компьютере или на хостах — каждый раз с вашего подтверждения"
        ),
        _ => tr!("неизвестное разрешение"),
    }
}

pub(in crate::app) struct UpdateCheck(std::sync::mpsc::Receiver<Result<Vec<Entry>, String>>);

impl TrorApp {
    pub(in crate::app) fn check_plugin_updates(&mut self, now: f64) {
        if self.plugin_check.is_none() && self.settings.plugin_updates && !self.plugin_checked {
            self.plugin_checked = true;
            self.plugin_check = Some(UpdateCheck(crate::plugins::catalog::load()));
        }
        let Some(UpdateCheck(rx)) = &self.plugin_check else {
            return;
        };
        let Ok(result) = rx.try_recv() else {
            return;
        };
        self.plugin_check = None;
        let Ok(list) = result else {
            return;
        };
        let installed = self
            .plugins
            .dir
            .as_deref()
            .map(crate::plugins::wasm::manifests)
            .unwrap_or_default();
        let names: Vec<String> = list
            .iter()
            .filter(|entry| {
                installed
                    .iter()
                    .filter_map(|(_, m)| m.as_ref().ok())
                    .any(|m| m.id == entry.id && entry.newer_than(&m.version))
            })
            .map(|entry| entry.name.clone())
            .collect();
        if !names.is_empty() {
            self.notify(
                tf!(
                    "Есть обновления плагинов: {} — Плагины → Управление плагинами",
                    "Plugin updates available: {} — Plugins → Manage plugins",
                    names.join(", ")
                ),
                now,
            );
        }
    }

    pub(in crate::app) fn plugin_manager(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(manager) = &mut self.manager else {
            return;
        };
        poll(manager, ctx);
        let dir = self.plugins.dir.clone();
        let installed = dir
            .as_deref()
            .map(crate::plugins::wasm::manifests)
            .unwrap_or_default();
        let mut close = false;
        let mut reload = false;
        let mut toggle: Option<(String, bool)> = None;
        let mut pick_zip = false;
        let mut open_dir: Option<PathBuf> = None;
        let mut forget: Option<(PathBuf, String)> = None;
        let mut do_install = None;
        let mut do_remove = None;
        let log_lines: Vec<String> = match &manager.log {
            Some(name) => {
                let tag = format!("[plugin {name}]");
                self.log
                    .iter()
                    .filter(|(line, _)| line.contains(&tag))
                    .map(|(line, _)| line.clone())
                    .rev()
                    .take(200)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect()
            }
            None => Vec::new(),
        };
        let modal = dialog("tror_plugin_manager", pal).show(ctx, |ui| {
            ui.set_width(620.0);
            ui.horizontal(|ui| {
                crate::widgets::title(ui, pal, tr!("Плагины"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Button::new(tr!("Перечитать"))).clicked() {
                        reload = true;
                    }
                    if ui.add(Button::new(tr!("Открыть папку"))).clicked() {
                        open_dir = dir.clone();
                    }
                    if ui.add(crate::widgets::primary(tr!("Установить из zip…"), pal)).lit(ui).clicked() {
                        pick_zip = true;
                    }
                });
            });
            ui.add_space(8.0);
            let half = ((ui.available_width() - 10.0) / 2.0).max(120.0);
            ui.horizontal(|ui| crate::widgets::segmented(ui, pal, &mut manager.browse, &[(false, tr!("Установленные")), (true, tr!("Каталог"))], half));
            ui.add_space(8.0);
            if let Some(error) = &manager.error {
                ui.label(RichText::new(error).color(pal.warn));
                ui.add_space(6.0);
            }
            if let Some((_, manifest)) = &manager.install {
                egui::Frame::new()
                    .fill(pal.surface)
                    .corner_radius(8)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let exists = installed
                            .iter()
                            .any(|(_, m)| m.as_ref().is_ok_and(|m| m.id == manifest.id));
                        ui.label(
                            RichText::new(format!(
                                "{} «{}» {}",
                                if exists { tr!("Обновить плагин") } else { tr!("Установить плагин") },
                                manifest.name,
                                manifest.version
                            ))
                            .strong(),
                        );
                        ui.add_space(4.0);
                        if manifest.permissions.is_empty() {
                            ui.label(RichText::new(tr!("Плагин не просит особых разрешений: только текст открытого файла и свои настройки.")).color(pal.subtext));
                        } else {
                            ui.label(tr!("Плагин просит разрешения:"));
                            for p in &manifest.permissions {
                                ui.label(RichText::new(format!("• {}", permission(p))).color(pal.text));
                            }
                        }
                        if !manifest.domains.is_empty() {
                            ui.add_space(4.0);
                            ui.label(tf!("Обращается к: {}", "Connects to: {}", manifest.domains.join(", ")));
                            ui.label(RichText::new(tr!("К другим адресам — только с вашего разрешения.")).small().color(pal.subtext));
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if dialog_button(ui, pal, if exists { tr!("Обновить") } else { tr!("Установить") }, true) {
                                do_install = Some(true);
                            }
                            if dialog_button(ui, pal, tr!("Отмена"), false) {
                                do_install = Some(false);
                            }
                        });
                    });
                ui.add_space(8.0);
            }
            if let Some((_, name)) = &manager.remove {
                egui::Frame::new()
                    .fill(pal.surface)
                    .corner_radius(8)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(tf!("Удалить плагин «{name}» вместе с его настройками и данными?", "Delete plugin \"{name}\" together with its settings and data?"));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if dialog_button(ui, pal, tr!("Удалить"), true) {
                                do_remove = Some(true);
                            }
                            if dialog_button(ui, pal, tr!("Отмена"), false) {
                                do_remove = Some(false);
                            }
                        });
                    });
                ui.add_space(8.0);
            }
            if manager.browse {
                catalog_view(ui, pal, manager, &installed);
            } else {
            egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                if installed.is_empty() && self.plugins.count() == 0 {
                    ui.label(RichText::new(tr!("Плагинов пока нет.")).color(pal.subtext));
                }
                for (folder, manifest) in &installed {
                    egui::Frame::new()
                        .stroke(Stroke::new(1.0, pal.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let folder_name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            match manifest {
                                Err(e) => {
                                    ui.label(RichText::new(&folder_name).strong());
                                    ui.label(RichText::new(e).color(pal.warn));
                                }
                                Ok(m) => {
                                    let enabled = self.plugins.enabled(&m.id);
                                    let worker = self.plugins.workers().map(|(_, w)| w).find(|w| w.id() == m.id);
                                    ui.horizontal(|ui| {
                                        let mut on = enabled;
                                        if ui.checkbox(&mut on, "").on_hover_text(tr!("Включён")).changed() {
                                            toggle = Some((m.id.clone(), on));
                                        }
                                        ui.label(RichText::new(&m.name).strong());
                                        ui.label(RichText::new(format!("{} · {}", m.version, m.id)).small().color(pal.subtext));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.spacing_mut().item_spacing.x = 2.0;
                                            if crate::widgets::icon_hint(ui, pal, Icon::Trash, tr!("Удалить…")).clicked() {
                                                manager.remove = Some((folder.clone(), m.name.clone()));
                                            }
                                            if crate::widgets::icon_hint(ui, pal, Icon::Folder, tr!("Папка плагина")).clicked() {
                                                open_dir = Some(folder.clone());
                                            }
                                            let shown = manager.log.as_deref() == Some(m.name.as_str());
                                            let hint = if shown { tr!("Скрыть журнал") } else { tr!("Журнал") };
                                            if crate::widgets::icon_hint(ui, pal, Icon::History, hint).clicked() {
                                                manager.log = if shown { None } else { Some(m.name.clone()) };
                                            }
                                            let newer = match &manager.catalog {
                                                Some(Ok(list)) => list.iter().find(|e| e.id == m.id && !e.revoked && e.newer_than(&m.version)),
                                                _ => None,
                                            };
                                            if let Some(entry) = newer {
                                                ui.add_space(6.0);
                                                let busy = manager.downloading.as_ref().is_some_and(|(id, _)| *id == m.id);
                                                let asking = manager.install.as_ref().is_some_and(|(_, w)| w.id == m.id);
                                                let label = if busy {
                                                    tr!("Скачивание…").to_owned()
                                                } else if asking {
                                                    tr!("Ждёт подтверждения").to_owned()
                                                } else {
                                                    tf!("Обновить до {}", "Update to {}", entry.version)
                                                };
                                                let free = manager.downloading.is_none() && manager.install.is_none();
                                                if ui.add_enabled(free, crate::widgets::primary(&label, pal)).clicked() {
                                                    manager.downloading = Some((entry.id.clone(), entry.download()));
                                                }
                                            }
                                        });
                                    });
                                    let status = match (enabled, worker) {
                                        (false, _) => RichText::new(tr!("Выключен")).color(pal.subtext),
                                        (true, Some(w)) => match w.broken() {
                                            Some(reason) => RichText::new(tf!("Остановлен: {reason}", "Stopped: {reason}")).color(pal.warn),
                                            None => RichText::new(tr!("Работает")).color(crate::widgets::ok_color(ui)),
                                        },
                                        (true, None) => RichText::new(tr!("Не загружен — см. журнал программы")).color(pal.warn),
                                    };
                                    ui.label(status.small());
                                    if revoked(manager, &m.id) {
                                        ui.label(RichText::new(tr!("Этот плагин отозван из каталога как опасный. Отключите и удалите его.")).color(pal.warn));
                                    }
                                    if !m.permissions.is_empty() {
                                        let list: Vec<&str> = m.permissions.iter().map(|p| permission(p)).collect();
                                        ui.label(RichText::new(tf!("Разрешения: {}", "Permissions: {}", list.join("; "))).small().color(pal.subtext));
                                    }
                                    if !m.domains.is_empty() {
                                        ui.label(RichText::new(tf!("Адреса из описания: {}", "Declared addresses: {}", m.domains.join(", "))).small().color(pal.subtext));
                                    }
                                    if let Some(Ok(list)) = &manager.catalog
                                        && let Some(entry) = list.iter().find(|e| e.id == m.id && e.has_guide())
                                        && ui.link(RichText::new(tr!("Инструкция")).small().color(pal.accent)).clicked()
                                    {
                                        entry.open_guide();
                                    }
                                    let grants = crate::plugins::wasm::grants(folder);
                                    if !grants.is_empty() {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(RichText::new(tr!("Ваши ответы:")).small().color(pal.subtext));
                                            for (domain, allowed) in grants {
                                                let mark = if allowed { tr!("разрешён") } else { tr!("запрещён") };
                                                if ui
                                                    .small_button(format!("{domain} — {mark} ×"))
                                                    .on_hover_text(tr!("Забыть ответ: плагин спросит снова"))
                                                    .clicked()
                                                {
                                                    forget = Some((folder.clone(), domain));
                                                }
                                            }
                                        });
                                    }
                                    if manager.log.as_deref() == Some(m.name.as_str()) {
                                        egui::Frame::new().fill(pal.crust).corner_radius(4).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            if log_lines.is_empty() {
                                                ui.label(RichText::new(tr!("Записей нет")).small().color(pal.subtext));
                                            }
                                            for line in &log_lines {
                                                ui.label(RichText::new(line).monospace().small());
                                            }
                                        });
                                    }
                                }
                            }
                        });
                    ui.add_space(6.0);
                }
                if self.plugins.external().next().is_some() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(tr!("Внешние программы (.json)")).small().color(pal.subtext));
                    for (_, plugin) in self.plugins.external() {
                        ui.label(format!("• {}", plugin.name));
                    }
                }
            });
            }
            ui.add_space(10.0);
            if dialog_button(ui, pal, tr!("Закрыть"), false) {
                close = true;
            }
        });
        if pick_zip
            && let Some(file) = crate::system::picker::files()
                .add_filter(tr!("Плагин"), &["zip"])
                .pick_file()
        {
            match crate::plugins::peek_manifest(&file) {
                Ok(m) => {
                    manager.install = Some((file, m));
                    manager.error = None;
                }
                Err(e) => {
                    manager.error = Some(tf!(
                        "Не удалось прочитать архив: {e}",
                        "Could not read the archive: {e}"
                    ))
                }
            }
        }
        if let Some((folder, domain)) = forget {
            crate::plugins::wasm::forget_grant(&folder, &domain);
        }
        if let Some(path) = open_dir {
            let _ = std::fs::create_dir_all(&path);
            let _ = crate::text::preview::open_folder(&path);
        }
        let mut changed = false;
        if let Some(yes) = do_install
            && let Some((file, _)) = manager.install.take()
            && yes
        {
            match self.plugins.install(&file) {
                Ok(m) => {
                    manager.error = None;
                    crate::system::trace::line(
                        tf!(
                            "[plugin {}] установлен {}",
                            "[plugin {}] installed {}",
                            m.name,
                            m.version
                        ),
                        false,
                    );
                    changed = true;
                }
                Err(e) => {
                    manager.error =
                        Some(tf!("Не удалось установить: {e}", "Could not install: {e}"))
                }
            }
        }
        if let Some(yes) = do_remove
            && let Some((folder, name)) = manager.remove.take()
            && yes
        {
            match self.plugins.remove(&folder) {
                Ok(()) => {
                    crate::system::trace::line(
                        tf!("[plugin {name}] удалён", "[plugin {name}] removed"),
                        false,
                    );
                    changed = true;
                }
                Err(e) => {
                    manager.error = Some(tf!("Не удалось удалить: {e}", "Could not delete: {e}"))
                }
            }
        }
        if let Some((id, on)) = toggle {
            self.plugins
                .reload_with(self.settings.switch_plugin(id, on));
            changed = true;
        } else if reload {
            self.plugins.reload();
            changed = true;
        }
        if changed {
            self.plugin_decos.clear();
            self.decorations.clear();
            self.plugin_active = None;
            self.sync_plugin_panels();
        }
        if close || modal.should_close() {
            self.manager = None;
        }
    }
}

fn catalog_view(
    ui: &mut Ui,
    pal: &Palette,
    manager: &mut Manager,
    installed: &[(PathBuf, Result<crate::plugins::wasm::Manifest, String>)],
) {
    let list = match &manager.catalog {
        None => {
            ui.label(RichText::new(tr!("Загрузка каталога…")).color(pal.subtext));
            return;
        }
        Some(Err(e)) => {
            ui.label(
                RichText::new(tf!(
                    "Каталог недоступен: {e}",
                    "The catalog is not available: {e}"
                ))
                .color(pal.warn),
            );
            if ui.button(tr!("Повторить")).clicked() {
                manager.catalog = None;
            }
            return;
        }
        Some(Ok(list)) => list.clone(),
    };
    egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
        if list.is_empty() {
            ui.label(RichText::new(tr!("В каталоге пока нет плагинов.")).color(pal.subtext));
        }
        for entry in &list {
            let current = installed
                .iter()
                .find_map(|(_, m)| m.as_ref().ok().filter(|m| m.id == entry.id))
                .map(|m| m.version.clone());
            egui::Frame::new()
                .stroke(Stroke::new(1.0, pal.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&entry.name).strong());
                        ui.label(RichText::new(&entry.version).small().color(pal.subtext));
                        if !entry.author().is_empty() {
                            ui.label(RichText::new(entry.author()).small().color(pal.faint));
                        }
                        if entry.reviewed {
                            ui.label(RichText::new(tr!("проверен")).small().color(crate::widgets::ok_color(ui)))
                                .on_hover_text(tr!("Исходный код плагина просмотрен перед добавлением в каталог"));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let busy = manager.downloading.as_ref().is_some_and(|(id, _)| *id == entry.id);
                            let asking = manager.install.as_ref().is_some_and(|(_, m)| m.id == entry.id);
                            let label = match (&current, entry.revoked) {
                                (_, true) => None,
                                _ if busy => Some((tr!("Скачивание…"), false)),
                                _ if asking => Some((tr!("Ждёт подтверждения"), false)),
                                (None, _) => Some((tr!("Установить"), true)),
                                (Some(v), _) if entry.newer_than(v) => Some((tr!("Обновить плагин"), true)),
                                (Some(_), _) => Some((tr!("Установлен"), false)),
                            };
                            if let Some((label, active)) = label
                                && ui.add_enabled(active && manager.downloading.is_none() && manager.install.is_none(), crate::widgets::secondary(label, pal)).clicked()
                            {
                                manager.downloading = Some((entry.id.clone(), entry.download()));
                            }
                        });
                    });
                    if entry.revoked {
                        ui.label(RichText::new(tr!("Отозван из каталога: не устанавливайте его, а установленный — отключите и удалите.")).color(pal.warn));
                    }
                    if !entry.description().is_empty() {
                        ui.label(RichText::new(entry.description()).color(pal.subtext));
                    }
                    if entry.has_guide() && ui.link(RichText::new(tr!("Инструкция")).small().color(pal.accent)).clicked() {
                        entry.open_guide();
                    }
                    if !entry.permissions().is_empty() {
                        let names: Vec<&str> = entry.permissions().iter().map(|p| permission(p)).collect();
                        ui.label(RichText::new(tf!("Разрешения: {}", "Permissions: {}", names.join("; "))).small().color(pal.faint));
                    }
                    if !entry.domains().is_empty() {
                        ui.label(RichText::new(tf!("Обращается к: {}", "Connects to: {}", entry.domains().join(", "))).small().color(pal.faint));
                    }
                });
            ui.add_space(6.0);
        }
        if ui.link(tr!("Как добавить свой плагин в каталог")).clicked() {
            let _ = crate::text::preview::open_url(crate::plugins::catalog::PAGE);
        }
    });
}

impl TrorApp {
    pub(in crate::app) fn open_scm(&mut self) {
        let plugin = self.plugins.workers().find(|(_,w)| w.id()=="git").map(|(i,_)| i);
        if let Some(plugin) = plugin {
            self.open_plugin_panel(plugin,0);
        } else {
            self.manager = Some(Manager::default());
        }
    }
}
