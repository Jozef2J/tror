use super::*;
use crate::remote::{Backup, HISTORY_LIMIT, JournalHost, Profile};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

enum Loaded {
    List(Vec<Backup>),
    Text(String),
}

#[derive(Default)]
pub(super) struct ServerHistory {
    key: Option<(u64, JournalHost, String, Option<u64>)>,
    copies: Vec<Backup>,
    selected: usize,
    text: Option<String>,
    pending: Option<Receiver<Result<Loaded, String>>>,
    error: Option<String>,
}

impl ServerHistory {
    fn request(&mut self, ctx: &egui::Context, job: impl FnOnce() -> Result<Loaded, String> + Send + 'static) {
        self.error = None;
        self.text = None;
        let (tx, rx) = channel();
        let wake = ctx.clone();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            if tx.send(job()).is_ok() {
                wake.request_repaint();
            }
        });
    }

    fn select(&mut self, ctx: &egui::Context, index: usize) {
        if let Some(copy) = self.copies.get(index).cloned() {
            self.selected = index;
            self.request(ctx, move || copy.text().map(Loaded::Text));
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pending else { return };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(tr!("Копия недоступна. Обновите список.").into()),
        };
        self.pending = None;
        match result {
            Ok(Loaded::List(rows)) => {
                self.copies = rows;
                self.select(ctx, 0);
            }
            Ok(Loaded::Text(text)) => self.text = Some(text),
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        doc: &mut Document,
        panels: &[RemotePanel],
        actions: &mut Vec<Action>,
    ) {
        let Some((profile, path)) = &doc.remote else { return };
        let mut refresh = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 24.0 - ui.spacing().item_spacing.x).max(0.0);
            let name = doc.title();
            ui.allocate_ui_with_layout(egui::vec2(width, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(width);
                ui.add(egui::Label::new(RichText::new(&name).size(widgets::TITLE).color(pal.text)).truncate())
                    .on_hover_text(name);
            });
            refresh = widgets::refresh_button(ui, pal).clicked();
        });
        let source = format!("{profile} · {path}");
        ui.add(egui::Label::new(RichText::new(&source).size(12.0).color(pal.subtext)).truncate()).on_hover_text(source);
        ui.separator();
        let host = panels.iter().filter_map(RemotePanel::journal_host).find(|h| h.name == *profile).cloned()
            .or_else(|| panels.iter().find_map(|p| p.store.find::<Profile>(profile)).map(JournalHost::from));
        let Some(host) = host else {
            *self = Self::default();
            caption(ui, pal, tr!("Профиль сервера не найден."));
            return;
        };
        let key = (doc.id, host.clone(), path.clone(), doc.server_hash);
        if refresh || self.key.as_ref() != Some(&key) {
            let path = path.clone();
            *self = Self { key: Some(key), ..Default::default() };
            self.request(ui.ctx(), move || host.backups(&path).map(Loaded::List));
        }
        self.poll(ui.ctx());
        let mut choice = None;
        egui::ScrollArea::vertical().id_salt("remote_versions").max_height(156.0)
            .auto_shrink([false, true]).show(ui, |ui| {
                for (i, copy) in self.copies.iter().enumerate() {
                    if line(ui, pal, &copy.label(), &size_label(copy.size), i == self.selected) {
                        choice = Some(i);
                    }
                }
            });
        if let Some(index) = choice {
            self.select(ui.ctx(), index);
        }
        if self.pending.is_some() {
            caption(ui, pal, tr!("Чтение резервных копий…"));
        } else if let Some(e) = &self.error {
            ui.colored_label(pal.warn, e);
        } else if let Some(copy) = self.copies.get(self.selected) {
            ui.separator();
            if copy.legacy {
                ui.colored_label(pal.warn, tr!("Копия из старой версии. Проверьте содержимое перед сохранением."));
            }
            if let Some(text) = &self.text {
                Self::preview(ui, pal, doc, text, actions);
            }
        } else {
            caption(ui, pal, tr!("Для этого файла пока нет резервных копий."));
        }
        if !crate::remote::backups_enabled() {
            caption(ui, pal, tr!("Копии отключены в настройках."));
        }
    }

    fn preview(ui: &mut Ui, pal: &Palette, doc: &mut Document, text: &str, actions: &mut Vec<Action>) {
        if doc.len_bytes() > HISTORY_LIMIT || text.len() > HISTORY_LIMIT {
            caption(ui, pal, tr!("Для восстановления в редакторе откройте файл и копию до 1 МБ."));
            return;
        }
        ui.label(RichText::new(tr!("Что изменится при восстановлении")).size(12.0).color(pal.subtext));
        let current = doc.text();
        changes(ui, pal, &current, text);
        ui.add_space(6.0);
        let supported = matches!(doc.encoding.name(), "UTF-8" | "UTF-16LE" | "UTF-16BE") || !doc.encoding.encode(text).2;
        if !supported {
            ui.colored_label(pal.warn, tr!("В этой кодировке часть символов потеряется. Сначала смените кодировку файла."));
        }
        if ui.add_enabled(supported && current != text, primary(tr!("Вернуть в редактор"), pal).min_size(widgets::ACTION)).clicked() {
            doc.set_text(text);
            actions.push(Action::Goto(doc.id, 1));
        }
        ui.add_space(4.0);
        ui.label(RichText::new(tr!("Ctrl+Z отменяет восстановление.\nCtrl+S сохранит файл на сервере.")).size(12.0).color(pal.subtext));
    }
}
