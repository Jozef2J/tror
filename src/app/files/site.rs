use super::*;
use crate::db::search::SiteRows;
use crate::remote::{self, findfiles::Out, panel::snapshot::Endpoint};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TryRecvError, channel},
};

mod related;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(in crate::app) struct Links {
    target: Option<Endpoint>,
    title: String,
    rx: Option<Receiver<Result<Vec<String>, String>>>,
    names: Vec<String>,
    error: String,
}

#[derive(Default)]
pub(in crate::app) struct Site {
    pub(in crate::app) links: Option<Links>,
    rows: Option<SiteRows>,
    case: bool,
    needle: String,
    stop: Arc<AtomicBool>,
    message: String,
}

impl Site {
    fn clear(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.rows = None;
        self.message.clear();
    }

    pub(in crate::app) fn poll(&mut self, ctx: &egui::Context, db: &DbPanel, active: bool) {
        if !active
            || self.links.is_some()
            || self.rows.as_ref().is_some_and(|r| !db.rows_current(r))
        {
            self.clear();
        } else if let Some(rows) = &mut self.rows {
            rows.poll();
            if rows.waiting {
                ctx.request_repaint_after(std::time::Duration::from_millis(70));
            }
        }
        if let Some(links) = &mut self.links
            && let Some(rx) = &links.rx
        {
            match rx.try_recv() {
                Ok(Ok(files)) => {
                    links.names = files;
                    links.rx = None;
                }
                Ok(Err(message)) => {
                    links.error = message;
                    links.rx = None;
                }
                Err(TryRecvError::Disconnected) => {
                    links.error = tr!("Нет связи").into();
                    links.rx = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }
}

fn link(ui: &mut Ui, title: &str, text: &str, pal: &Palette) -> bool {
    let label = if text.is_empty() {
        title.to_owned()
    } else {
        format!("{title}   ·   {text}")
    };
    let clicked = ui
        .add(
            egui::Label::new(RichText::new(label).color(pal.accent))
                .truncate()
                .sense(Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{title}\n{text}"));
    clicked.clicked()
}

impl TrorApp {
    pub(in crate::app) fn show_related(&mut self, id: u64, ctx: &egui::Context) {
        let Some(doc) = self.docs.iter().find(|doc| doc.id == id) else {
            return;
        };
        let (target, path) = if let Some((profile, path)) = &doc.remote {
            let Some(host) = self
                .remotes
                .iter()
                .find(|p| p.connected_profile() == Some(profile))
                .and_then(|p| p.endpoint())
            else {
                self.notify(tr!("Нет связи"), ctx.input(|i| i.time));
                return;
            };
            (Some(host), path.clone())
        } else if let Some(path) = &doc.path {
            (None, path.to_string_lossy().into_owned())
        } else {
            return;
        };
        let source = doc.prefix(262144);
        let (tx, rx) = channel();
        let links = Links {
            target: target.clone(),
            title: doc.title(),
            rx: Some(rx),
            ..Default::default()
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(related::find(path, source, target));
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
        self.search.close();
        self.find.files = true;
        self.find.focus = true;
        self.site.links = Some(links);
    }

    pub(in crate::app) fn related_ui(&mut self, ui: &mut Ui, pal: &Palette) {
        let Some(links) = &mut self.site.links else {
            return;
        };
        let mut back = false;
        ui.horizontal(|ui| {
            back = ui.button(tr!("К поиску")).clicked();
            ui.strong(tr!("Связанные файлы"));
            ui.add(egui::Label::new(&links.title).truncate());
        });
        if links.rx.is_some() {
            ui.spinner();
        } else if !links.error.is_empty() {
            ui.colored_label(pal.warn, &links.error);
        } else if links.names.is_empty() {
            ui.label(tr!("Связанные файлы не найдены."));
        }
        let mut open = None;
        ScrollArea::vertical().id_salt("site_links").show(ui, |ui| {
            for path in &links.names {
                if link(ui, remote::file_name(path), path, pal) {
                    open = Some(path.clone());
                }
            }
        });
        if let Some(path) = open {
            if let Some(target) = &links.target {
                if let Some(panel) = self.remotes.iter_mut().find(|p| p.matches_endpoint(target)) {
                    panel.open_remote(path);
                } else {
                    links.error = tr!("Нет связи").into();
                }
            } else {
                self.find_out = Some(Out::Open(PathBuf::from(path), 1));
            }
        }
        if back {
            self.site.links = None;
        }
    }

    pub(in crate::app) fn database_search_ui(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        actions: &mut Vec<Action>,
    ) {
        let Some(label) = self.db.site_label() else {
            return;
        };
        let site = &mut self.site;
        let mut start = self.find_files.database_field(ui);
        let needle = self.find_files.query();
        let busy = site.rows.as_ref().is_some_and(|r| r.waiting);
        ui.horizontal(|ui| {
            if busy {
                ui.spinner();
                if ui.button(tr!("Остановить")).clicked() {
                    site.clear();
                }
            } else {
                start |= ui
                    .add_enabled(
                        !needle.is_empty(),
                        crate::widgets::primary(tr!("Найти"), pal),
                    )
                    .clicked();
            }
            if ui
                .checkbox(&mut site.case, tr!("Учитывать регистр"))
                .changed()
            {
                site.clear();
            }
            ui.add(egui::Label::new(RichText::new(&label).color(pal.subtext)).truncate())
                .on_hover_text(label);
        });
        if needle != site.needle {
            site.clear();
        }
        if start && !needle.is_empty() && !busy {
            site.clear();
            site.stop = Arc::default();
            site.needle = needle.to_owned();
            site.rows = self.db.site_search(needle, site.case, site.stop.clone());
            if site.rows.is_none() {
                site.message = tr!("База данных занята").into();
            }
        }
        if !site.message.is_empty() {
            ui.colored_label(pal.warn, &site.message);
        }
        let Some(rows) = &site.rows else { return };
        if rows.waiting {
            return;
        }
        if !rows.error.is_empty() {
            ui.colored_label(pal.warn, &rows.error);
        } else if rows.hits.is_empty() {
            ui.label(tr!("Нет совпадений"));
        } else {
            ScrollArea::vertical()
                .id_salt(("database_matches", &site.needle))
                .show_rows(ui, 24.0, rows.hits.len(), |ui, visible| {
                    for index in visible {
                        let (table, total, _) = &rows.hits[index];
                        if link(ui, table, &tf!("строк: {total}", "rows: {total}"), pal) {
                            if self.db.open_site_rows(rows, index) {
                                actions.push(Action::Show(Pane::Db));
                            } else {
                                site.message =
                                    tr!("Проверьте подключение к базе и повторите поиск.").into();
                            }
                        }
                    }
                });
        }
    }
}
