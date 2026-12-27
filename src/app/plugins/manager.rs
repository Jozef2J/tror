use super::super::*;
use crate::widgets::Lit;
use crate::plugins::Package;

#[derive(Default)]
pub(in crate::app) struct Manager {
    install: Option<Package>,
    remove: Option<(PathBuf, String)>,
    log: Option<String>,
    error: Option<String>,
    browse: bool,
    search: String,
    category: String,
    versions: usize,
    enabled_only: bool,
    previous: Option<std::collections::HashMap<String, String>>,
    loading: Option<std::sync::mpsc::Receiver<Result<Vec<Entry>, String>>>,
    catalog: Option<Result<Vec<Entry>, String>>,
    downloading: Option<(String, std::sync::mpsc::Receiver<Result<Package, String>>)>,
}

use crate::plugins::catalog::Entry;

#[cfg(test)]
impl Manager {
    pub(in crate::app) fn catalog_preview(entries: Vec<Entry>) -> Self {
        Self {
            catalog: Some(Ok(entries)),
            ..Self::default()
        }
    }

    pub(in crate::app) fn pending(package: Package) -> Self {
        Self {
            install: Some(package),
            catalog: Some(Ok(Vec::new())),
            ..Self::default()
        }
    }
}

fn permission(name: &str) -> &'static str {
    match name {
        "sources" => tr!("чтение исходных файлов в открытой папке проекта без записи"),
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
        "lsp" => tr!("локальный анализ кода или запуск языкового сервера через SSH с вашего разрешения"),
        "console" => tr!(
            "выполнение команд на этом компьютере или на хостах — каждый раз с вашего подтверждения"
        ),
        _ => tr!("неизвестное разрешение"),
    }
}

type Installed = (PathBuf, Result<crate::plugins::wasm::Manifest, String>);

impl Manager {
    fn entry(&self, id: &str) -> Option<&Entry> {
        self.catalog.as_ref()?.as_ref().ok()?.iter().find(|entry| entry.id == id)
    }

    fn matches(&self, id: &str, name: &str, permissions: &[String]) -> bool {
        let entry = self.entry(id);
        let query = self.search.trim().to_lowercase();
        (self.category.is_empty() || self.category == Entry::category_for(entry, permissions))
            && (query.is_empty()
                || name.to_lowercase().contains(&query)
                || id.to_lowercase().contains(&query)
                || entry.is_some_and(|e| e.description().to_lowercase().contains(&query)))
    }

    fn filters(&mut self, ui: &mut egui::Ui, installed: &[Installed]) {
        let mut categories = std::collections::BTreeSet::new();
        if let Some(Ok(entries)) = &self.catalog {
            for entry in entries {
                categories.insert(Entry::category_for(Some(entry), entry.permissions()).to_owned());
            }
        }
        for m in installed.iter().filter_map(|(_, m)| m.as_ref().ok()) {
            categories.insert(Entry::category_for(self.entry(&m.id), &m.permissions).to_owned());
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(crate::widgets::search_field(&mut self.search)
                .hint_text(tr!("Поиск плагинов")).desired_width((ui.available_width() - 352.0).max(100.0)));
            let all = tr!("Все категории");
            let selected = if self.category.is_empty() { all } else { &self.category };
            egui::ComboBox::from_id_salt("plugin_categories").width(145.0)
                .selected_text(selected).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.category, String::new(), all);
                    for item in categories {
                        ui.selectable_value(&mut self.category, item.clone(), item);
                    }
                });
            if self.browse {
                let versions = [tr!("Все версии"), tr!("Совместимые"), tr!("Есть обновление")];
                egui::ComboBox::from_id_salt("plugin_versions").width(151.0)
                    .selected_text(versions[self.versions]).show_ui(ui, |ui| {
                        for (i, label) in versions.iter().enumerate() {
                            ui.selectable_value(&mut self.versions, i, *label);
                        }
                    });
            } else {
                ui.checkbox(&mut self.enabled_only, tr!("Только включённые"));
            }
        });
        ui.add_space(8.0);
    }
}

fn confirm_package(
    ui: &mut egui::Ui,
    pal: &Palette,
    package: &Package,
    installed: &[Installed],
) -> Option<bool> {
    let m = &package.manifest;
    let current = installed.iter().filter_map(|(_, m)| m.as_ref().ok()).find(|v| v.id == m.id);
    let mut choice = None;
    egui::Frame::new().fill(pal.surface).corner_radius(8)
        .inner_margin(egui::Margin::same(12)).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let title = if package.rollback {
                tf!("Вернуть «{}» {}?", "Restore \"{}\" {}?", m.name, m.version)
            } else if let Some(old) = current {
                tf!("Обновить «{}» с {} до {}?", "Update \"{}\" from {} to {}?", m.name, old.version, m.version)
            } else {
                format!("{} «{}» {}", tr!("Установить плагин"), m.name, m.version)
            };
            ui.horizontal_wrapped(|ui| {
                ui.strong(title);
                if package.verified {
                    ui.colored_label(crate::widgets::ok_color(ui), tr!("SHA-256 совпадает"));
                }
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("plugin_permissions").max_height(225.0).show(ui, |ui| {
                if package.rollback {
                    ui.label(tr!("Будут восстановлены данные и настройки на момент обновления."));
                    ui.colored_label(pal.warn, tr!("Изменения в плагине после обновления будут потеряны."));
                }
                let mut unchanged = Vec::new();
                for p in &m.permissions {
                    if current.is_some_and(|old| old.permissions.contains(p)) {
                        unchanged.push(permission(p));
                    } else if current.is_some() {
                        ui.colored_label(pal.warn, tf!("Новое разрешение · {}", "New permission · {}", permission(p)));
                    } else {
                        ui.label(format!("• {}", permission(p)));
                    }
                }
                for d in &m.domains {
                    if current.is_some_and(|old| old.domains.iter().any(|v| v.eq_ignore_ascii_case(d))) {
                        unchanged.push(d);
                    } else if current.is_some() {
                        ui.colored_label(pal.warn, tf!("Новый адрес · {d}", "New domain · {d}"));
                    } else {
                        ui.label(tf!("Обращается к: {d}", "Connects to: {d}"));
                    }
                }
                if !unchanged.is_empty() {
                    ui.colored_label(pal.subtext, tf!("Без изменений · {}", "Unchanged · {}", unchanged.join(", ")));
                }
                if m.permissions.is_empty() && !package.rollback {
                    ui.colored_label(pal.subtext, tr!("Плагин не просит особых разрешений: только текст открытого файла и свои настройки."));
                }
                if !m.domains.is_empty() {
                    ui.small(tr!("К другим адресам — только с вашего разрешения."));
                }
                if let Some(old) = current && !package.rollback {
                    ui.label(tf!("При отмене останется версия {}.", "Cancelling keeps version {}.", old.version));
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let action = if package.rollback {
                    tf!("Вернуть {}", "Restore {}", m.version)
                } else if current.is_some() {
                    tr!("Обновить").to_owned()
                } else {
                    tr!("Установить").to_owned()
                };
                if dialog_button(ui, pal, &action, true) {
                    choice = Some(true);
                }
                if dialog_button(ui, pal, tr!("Отмена"), false) {
                    choice = Some(false);
                }
            });
        });
    choice
}

impl Manager {
    fn poll(&mut self, ctx: &egui::Context) {
        if self.catalog.is_none() && self.loading.is_none() {
            self.loading = Some(crate::plugins::catalog::load());
        }
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(result) => {
                    self.catalog = Some(result);
                    self.loading = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200))
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.loading = None,
            }
        }
        if let Some((_, rx)) = &self.downloading {
            match rx.try_recv() {
                Ok(result) => {
                    self.downloading = None;
                    match result {
                        Ok(found) => {
                            self.install = Some(found);
                            self.error = None;
                        }
                        Err(e) => {
                            self.error =
                                Some(tf!("Не удалось скачать: {e}", "Could not download: {e}"))
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200))
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.downloading = None,
            }
        }
    }

    fn revoked(&self, id: &str) -> bool {
        matches!(&self.catalog, Some(Ok(list)) if list.iter().any(|e| e.id == id && e.revoked))
    }

    pub(in crate::app) fn show(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        plugins: &mut crate::plugins::Plugins,
        settings: &mut Settings,
        log: &[(String, crate::system::trace::Kind)],
    ) -> (bool, bool) {
        self.poll(ctx);
        let dir = plugins.dir.clone();
        let installed = dir
            .as_deref()
            .map(crate::plugins::wasm::manifests)
            .unwrap_or_default();
        if self.previous.is_none() {
            self.previous = Some(installed.iter().filter_map(|(folder, found)| {
                let id = &found.as_ref().ok()?.id;
                if folder.file_name()?.to_str()? != id {
                    return None;
                }
                let old = Package::previous(dir.as_deref()?, id).ok()?;
                Some((id.clone(), old.manifest.version))
            }).collect());
        }
        let mut restore = None;
        let mut close = false;
        let mut reload = false;
        let mut toggle: Option<(String, bool)> = None;
        let mut pick_zip = false;
        let mut open_dir: Option<PathBuf> = None;
        let mut forget: Option<(PathBuf, String)> = None;
        let mut do_install = None;
        let mut do_remove = None;
        let log_lines: Vec<String> = match &self.log {
            Some(name) => {
                let tag = format!("[plugin {name}]");
                log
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
            ui.set_width((ctx.content_rect().width() - 60.0).clamp(265.0, 620.0));
            ui.horizontal(|ui| {
                crate::widgets::title(ui, pal, tr!("Плагины"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Button::new(tr!("Перечитать"))).clicked() {
                        reload = true;
                    }
                    if ui.add(Button::new(tr!("Открыть папку"))).clicked() {
                        open_dir = dir.clone();
                    }
                    if ui.add_enabled(self.install.is_none() && self.downloading.is_none(), crate::widgets::primary(tr!("Установить из zip…"), pal)).lit(ui).clicked() {
                        pick_zip = true;
                    }
                });
            });
            ui.add_space(8.0);
            let half = ((ui.available_width() - 10.0) / 2.0).max(120.0);
            ui.horizontal(|ui| crate::widgets::segmented(ui, pal, &mut self.browse, &[(false, tr!("Установленные")), (true, tr!("Каталог"))], half));
            ui.add_space(8.0);
            if let Some(error) = &self.error {
                ui.label(RichText::new(error).color(pal.warn));
                ui.add_space(6.0);
            }
            if let Some(package) = &self.install {
                if self.revoked(&package.manifest.id) {
                    ui.colored_label(pal.warn, tr!("Этот плагин отозван из каталога как опасный. Отключите и удалите его."));
                    if ui.button(tr!("Отмена")).clicked() {
                        do_install = Some(false);
                    }
                } else {
                    do_install = confirm_package(ui, pal, package, &installed);
                }
                return;
            }
            self.filters(ui, &installed);
            if let Some((_, name)) = &self.remove {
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
            if self.browse {
                self.catalog_view(ui, pal, &installed);
            } else {
            egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                if installed.is_empty() && plugins.count() == 0 {
                    ui.label(RichText::new(tr!("Плагинов пока нет.")).color(pal.subtext));
                }
                let mut shown = std::collections::HashSet::new();
                let mut visible = 0;
                for (folder, manifest) in &installed {
                    if let Ok(m) = manifest && (!shown.insert(&m.id)
                        || !self.matches(&m.id, &m.name, &m.permissions)
                        || self.enabled_only && !plugins.enabled(&m.id))
                    {
                        continue;
                    }
                    visible += 1;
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
                                    let enabled = plugins.enabled(&m.id);
                                    let worker = plugins.workers().map(|(_, w)| w).find(|w| w.id() == m.id);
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
                                                self.remove = Some((folder.clone(), m.name.clone()));
                                            }
                                            if crate::widgets::icon_hint(ui, pal, Icon::Folder, tr!("Папка плагина")).clicked() {
                                                open_dir = Some(folder.clone());
                                            }
                                            let shown = self.log.as_deref() == Some(m.name.as_str());
                                            let hint = if shown { tr!("Скрыть журнал") } else { tr!("Журнал") };
                                            if crate::widgets::icon_hint(ui, pal, Icon::History, hint).clicked() {
                                                self.log = if shown { None } else { Some(m.name.clone()) };
                                            }
                                            let newer = match &self.catalog {
                                                Some(Ok(list)) => list.iter().find(|e| e.id == m.id && e.available() && e.newer_than(&m.version)),
                                                _ => None,
                                            };
                                            if let Some(version) = self.previous.as_ref().and_then(|p| p.get(&m.id))
                                                && !self.revoked(&m.id) && newer.is_none()
                                                && ui.add_enabled(self.downloading.is_none(), crate::widgets::secondary(tf!("Вернуть {}…", "Restore {}…", version), pal)).clicked()
                                            {
                                                restore = Some(m.id.clone());
                                            }
                                            if let Some(entry) = newer {
                                                ui.add_space(6.0);
                                                let busy = self.downloading.as_ref().is_some_and(|(id, _)| *id == m.id);
                                                let asking = self.install.as_ref().is_some_and(|p| p.manifest.id == m.id);
                                                let label = if busy {
                                                    tr!("Скачивание…").to_owned()
                                                } else if asking {
                                                    tr!("Ждёт подтверждения").to_owned()
                                                } else {
                                                    tf!("Обновить до {}", "Update to {}", entry.version)
                                                };
                                                let free = self.downloading.is_none() && self.install.is_none();
                                                if ui.add_enabled(free, crate::widgets::primary(&label, pal)).clicked() {
                                                    self.downloading = Some((entry.id.clone(), entry.download()));
                                                }
                                            }
                                        });
                                    });
                                    if let Some(version) = self.previous.as_ref().and_then(|p| p.get(&m.id))
                                        && self.entry(&m.id).is_some_and(|e| e.available() && e.newer_than(&m.version))
                                        && ui.add_enabled(self.downloading.is_none(), crate::widgets::secondary(tf!("Вернуть {}…", "Restore {}…", version), pal)).clicked()
                                    {
                                        restore = Some(m.id.clone());
                                    }
                                    let status = match (enabled, worker) {
                                        (false, _) => RichText::new(tr!("Выключен")).color(pal.subtext),
                                        (true, Some(w)) => match w.broken() {
                                            Some(reason) => RichText::new(tf!("Остановлен: {reason}", "Stopped: {reason}")).color(pal.warn),
                                            None => RichText::new(tr!("Работает")).color(crate::widgets::ok_color(ui)),
                                        },
                                        (true, None) => RichText::new(tr!("Не загружен — см. журнал программы")).color(pal.warn),
                                    };
                                    ui.label(status.small());
                                    if self.revoked(&m.id) {
                                        ui.label(RichText::new(tr!("Этот плагин отозван из каталога как опасный. Отключите и удалите его.")).color(pal.warn));
                                    }
                                    if !m.permissions.is_empty() {
                                        let list: Vec<&str> = m.permissions.iter().map(|p| permission(p)).collect();
                                        ui.label(RichText::new(tf!("Разрешения: {}", "Permissions: {}", list.join("; "))).small().color(pal.subtext));
                                    }
                                    if !m.domains.is_empty() {
                                        ui.label(RichText::new(tf!("Адреса из описания: {}", "Declared addresses: {}", m.domains.join(", "))).small().color(pal.subtext));
                                    }
                                    if let Some(Ok(list)) = &self.catalog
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
                                    if self.log.as_deref() == Some(m.name.as_str()) {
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
                if visible == 0 && !installed.is_empty() {
                    ui.label(tr!("Ничего не найдено"));
                }
                if plugins.external().next().is_some() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(tr!("Внешние программы (.json)")).small().color(pal.subtext));
                    for (_, plugin) in plugins.external() {
                        if self.matches("", &plugin.name, &[]) {
                            ui.label(format!("• {}", plugin.name));
                        }
                    }
                }
            });
            }
            ui.add_space(10.0);
            if dialog_button(ui, pal, tr!("Закрыть"), false) {
                close = true;
            }
        });
        if let Some(id) = restore && let Some(dir) = dir.as_deref() {
            match Package::previous(dir, &id) {
                Ok(package) => {
                    self.install = Some(package);
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
        if pick_zip && self.install.is_none() && self.downloading.is_none()
            && let Some(file) = crate::system::picker::files()
                .add_filter(tr!("Плагин"), &["zip"])
                .pick_file()
        {
            match crate::files::unzip(&file).and_then(Package::read) {
                Ok(m) => {
                    self.install = Some(m);
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(tf!(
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
            && let Some(package) = self.install.take()
            && yes
        {
            match plugins.install(package) {
                Ok(m) => {
                    self.error = None;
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
                    self.error =
                        Some(tf!("Не удалось установить: {e}", "Could not install: {e}"))
                }
            }
        }
        if let Some(yes) = do_remove
            && let Some((folder, name)) = self.remove.take()
            && yes
        {
            match plugins.remove(&folder) {
                Ok(()) => {
                    crate::system::trace::line(
                        tf!("[plugin {name}] удалён", "[plugin {name}] removed"),
                        false,
                    );
                    changed = true;
                }
                Err(e) => {
                    self.error = Some(tf!("Не удалось удалить: {e}", "Could not delete: {e}"))
                }
            }
        }
        if let Some((id, on)) = toggle {
            plugins
                .reload_with(settings.switch_plugin(id, on));
            changed = true;
        } else if reload {
            plugins.reload();
            changed = true;
        }
        if changed {
            self.previous = None;
        }
        (close || modal.should_close(), changed)
    }

    fn catalog_view(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        installed: &[(PathBuf, Result<crate::plugins::wasm::Manifest, String>)],
    ) {
        let list = match &self.catalog {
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
                    self.catalog = None;
                }
                return;
            }
            Some(Ok(list)) => list.clone(),
        };
        egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
            if list.is_empty() {
                ui.label(RichText::new(tr!("В каталоге пока нет плагинов.")).color(pal.subtext));
            }
            let mut visible = 0;
            for entry in &list {
                if !self.matches(&entry.id, &entry.name, entry.permissions()) {
                    continue;
                }
                let current = installed
                    .iter()
                    .find_map(|(_, m)| m.as_ref().ok().filter(|m| m.id == entry.id))
                    .map(|m| m.version.clone());
                if (self.versions == 1 && !entry.available())
                    || (self.versions == 2 && (!entry.available() || !current.as_ref().is_some_and(|v| entry.newer_than(v))))
                {
                    continue;
                }
                visible += 1;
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
                                let busy = self.downloading.as_ref().is_some_and(|(id, _)| *id == entry.id);
                                let asking = self.install.as_ref().is_some_and(|p| p.manifest.id == entry.id);
                                let label = match (&current, !entry.available()) {
                                    (_, true) => None,
                                    _ if busy => Some((tr!("Скачивание…"), false)),
                                    _ if asking => Some((tr!("Ждёт подтверждения"), false)),
                                    (None, _) => Some((tr!("Установить"), true)),
                                    (Some(v), _) if entry.newer_than(v) => Some((tr!("Обновить плагин"), true)),
                                    (Some(_), _) => Some((tr!("Установлен"), false)),
                                };
                                if let Some((label, active)) = label
                                    && ui.add_enabled(active && self.downloading.is_none() && self.install.is_none(), crate::widgets::secondary(label, pal)).clicked()
                                {
                                    self.downloading = Some((entry.id.clone(), entry.download()));
                                }
                            });
                        });
                        if entry.revoked {
                            ui.label(RichText::new(tr!("Отозван из каталога: не устанавливайте его, а установленный — отключите и удалите.")).color(pal.warn));
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.small(Entry::category_for(Some(entry), entry.permissions()));
                            if let Some(label) = entry.compatibility_label() {
                                ui.colored_label(if entry.available() { crate::widgets::ok_color(ui) } else { pal.warn }, label);
                            }
                            if let Some(v) = &current {
                                ui.small(tf!("Установлена версия {v}", "Installed version {v}"));
                            }
                        });
                        if !entry.changes().is_empty() {
                            ui.label(tf!("Что нового в {} — {}", "What's new in {} — {}", entry.version, entry.changes()));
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
            if visible == 0 && !list.is_empty() {
                ui.label(tr!("Ничего не найдено"));
            }
            if ui.link(tr!("Как добавить свой плагин в каталог")).clicked() {
                let _ = crate::text::preview::open_url(crate::plugins::catalog::PAGE);
            }
        });
    }

}
