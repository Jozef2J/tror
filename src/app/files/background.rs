use super::*;
use crate::text::file::FileImage;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

pub(in crate::app) const LARGE: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub(in crate::app) struct Jobs {
    reads: Vec<Opening>,
    writes: Vec<Writing>,
    newer: std::collections::HashMap<u64, (String, bool)>,
}

struct Opening {
    path: PathBuf,
    host: Option<String>,
    result: Receiver<Result<FileImage, String>>,
    line: Option<usize>,
    cancel: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
    size: u64,
    started: std::time::Instant,
}

struct Writing {
    id: u64,
    version: u64,
    local: Option<PathBuf>,
    remote: Option<(String, String)>,
    expect: Option<u64>,
    close: bool,
    result: Receiver<Result<Vec<u8>, String>>,
}

impl Jobs {
    #[cfg(test)]
    pub(in crate::app) fn has_notice(&self, id: u64) -> bool {
        self.newer.contains_key(&id)
    }

    pub(super) fn writing(&self, id: u64) -> bool {
        self.writes.iter().any(|job| job.id == id)
    }

    pub(super) fn forget(&mut self, id: u64) {
        self.newer.remove(&id);
    }

    pub(in crate::app) fn saved(&mut self, doc: &Document, remote: bool) {
        self.forget(doc.id);
        if doc.dirty() {
            let time = chrono::Local::now().format("%H:%M").to_string();
            self.newer.insert(doc.id, (time, remote));
        }
    }

    pub(super) fn write(&mut self, ctx: &egui::Context, doc: &Document, close: bool, confirmed: Option<u64>) {
        let copy = doc.file_image();
        let local = doc.path.clone().filter(|_| !doc.is_remote());
        let target = local.clone();
        let ctx = ctx.clone();
        let (tx, result) = channel();
        std::thread::spawn(move || {
            let output = Document::from_image(copy).encoded().and_then(|bytes| {
                if let Some(path) = target {
                    crate::text::document::write_safely(&path, &bytes).map_err(|e| e.to_string())?;
                    Ok(Vec::new())
                } else {
                    Ok(bytes)
                }
            });
            let _ = tx.send(output);
            ctx.request_repaint();
        });
        self.writes.push(Writing {
            id: doc.id, version: doc.version, local, remote: doc.remote.clone(),
            expect: confirmed.or(doc.server_hash), close, result,
        });
    }

    fn open(&mut self, ctx: egui::Context, id: u64, path: PathBuf, remote: Option<(String, Vec<u8>)>, line: Option<usize>) {
        let host = remote.as_ref().map(|(host, _)| host.clone());
        if let Some(job) = self.reads.iter_mut().find(|job| {
            job.path == path && job.host == host && !job.cancel.load(Ordering::Relaxed)
        }) {
            job.line = line.or(job.line);
            return;
        }
        let size = remote.as_ref().map_or_else(
            || path.metadata().map_or(0, |m| m.len()),
            |(_, data)| data.len() as u64,
        );
        let (tx, result) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let bytes = Arc::new(AtomicU64::new(if host.is_some() { size } else { 0 }));
        self.reads.push(Opening {
            path: path.clone(), host, line, result, size, started: std::time::Instant::now(),
            cancel: cancel.clone(), bytes: bytes.clone(),
        });

        std::thread::spawn(move || {
            let doc = match remote {
                Some((host, data)) => Document::open_remote(id, &host, &path.to_string_lossy(), data),
                None => read_local(id, &path, &cancel, &bytes),
            };
            let _ = tx.send(doc.map(|d| d.file_image()));
            ctx.request_repaint();
        });
    }

    fn reading(&self) -> Option<(String, Arc<AtomicBool>, u64, u64, f32)> {
        self.reads.iter().find(|job| !job.cancel.load(Ordering::Relaxed)).map(|job| {
            let name = job.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let done = job.bytes.load(Ordering::Relaxed);
            let title = if done == job.size {
                tf!("Открытие {name}", "Opening {name}")
            } else {
                tf!("Загрузка {name}", "Loading {name}")
            };
            (title, job.cancel.clone(), done, job.size, job.started.elapsed().as_secs_f32())
        })
    }

    fn notice(&self, doc: &Document) -> Option<(String, bool)> {
        self.newer.get(&doc.id).filter(|_| doc.dirty()).cloned()
    }

    fn next_write(&mut self) -> Option<(Writing, Result<Vec<u8>, String>)> {
        for (i, job) in self.writes.iter().enumerate() {
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Err(tr!("Сохранение прервано").into()),
            };
            return Some((self.writes.remove(i), result));
        }
        None
    }

    fn next_read(&mut self) -> Option<(Opening, Result<FileImage, String>)> {
        self.reads.retain(|job| !job.cancel.load(Ordering::Relaxed));
        for (i, job) in self.reads.iter().enumerate() {
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Err(tr!("Открытие прервано").into()),
            };
            return Some((self.reads.remove(i), result));
        }
        None
    }
}

fn read_local(id: u64, path: &Path, cancel: &AtomicBool, bytes: &AtomicU64) -> Result<Document, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    if let Ok(meta) = file.metadata() {
        data.try_reserve_exact(meta.len().min(512 * 1024 * 1024) as usize).map_err(|e| e.to_string())?;
    }
    let mut buf = vec![0; 256 * 1024];
    while !cancel.load(Ordering::Relaxed) {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Document::open_bytes(id, path, data);
        }
        data.extend_from_slice(&buf[..n]);
        bytes.store(data.len() as u64, Ordering::Relaxed);
    }
    Err(tr!("Открытие прервано").into())
}

impl TrorApp {
    pub(in crate::app) fn open_interactive(&mut self, path: &Path, now: f64) {
        if self.docs.iter().any(|d| d.path.as_deref() == Some(path))
            || path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("docx"))
            || !path.metadata().is_ok_and(|m| m.is_file() && m.len() >= LARGE as u64)
        {
            self.open_path(path, now);
        } else {
            self.open_background(path.to_owned(), None, None);
        }
    }

    pub(in crate::app) fn open_background(&mut self, path: PathBuf, remote: Option<(String, Vec<u8>)>, line: Option<usize>) {
        let id = self.next_id;
        self.next_id += 1;
        self.file_jobs.open(self.ctx.clone(), id, path, remote, line);
    }

    pub(in crate::app) fn poll_files(&mut self, now: f64) {
        while let Some((job, result)) = self.file_jobs.next_read() {
            let path = &job.path;
            match result {
                Ok(image) => {
                    let mut doc = Document::from_image(image);
                    let existing = self.docs.iter().position(|d| {
                        if doc.is_remote() { d.remote == doc.remote } else { d.path == doc.path }
                    });
                    if let Some(index) = existing {
                        self.active = index;
                    } else {
                        doc.set_syntax(self.syntaxes.detect(Some(path), &doc.first_line()));
                        if doc.is_remote() {
                            self.docs.push(doc);
                            self.active = self.docs.len() - 1;
                        } else {
                            self.insert_local(doc, path);
                        }
                    }
                    if let Some(line) = job.line {
                        self.docs[self.active].goto_line(line);
                    }
                    self.focus_editor = true;
                }
                Err(e) => self.notify(tf!("Не удалось открыть {}: {e}", "Could not open {}: {e}", path.display()), now),
            }
        }
        while let Some((job, result)) = self.file_jobs.next_write() {
            let Some(i) = self.docs.iter().position(|d| d.id == job.id) else { continue };
            let doc = &mut self.docs[i];
            if doc.remote != job.remote || (job.remote.is_none() && doc.path != job.local) {
                self.notify(tr!("Путь изменился во время сохранения. Проверьте файл."), now);
                continue;
            }
            let data = match result {
                Err(e) => {
                    self.close_after_upload.remove(&job.id);
                    self.notify(tf!("Не сохранено: {e}", "Not saved: {e}"), now);
                    continue;
                }
                Ok(bytes) => bytes,
            };
            if let Some((host, path)) = job.remote {
                let panel = self.remotes.iter().position(|r| r.serves(&host)).unwrap_or(0);
                self.close_after_upload.remove(&job.id);
                match self.remotes[panel].upload(&self.ctx, &host, &path, data, (job.id, job.version), job.expect) {
                    Ok(text) => {
                        if job.close {
                            self.close_after_upload.insert(job.id, job.version);
                        }
                        self.notify(text, now);
                    }
                    Err(e) => self.notify(tf!("Не сохранено: {e}", "Not saved: {e}"), now),
                }
            } else {
                doc.finish_upload(job.version, None);
                self.file_jobs.saved(doc, false);
                self.saved_local(i, now);
            }
        }
    }
}

fn meter(ui: &mut Ui, pal: &Palette, title: &str, done: u64, total: u64, seconds: f32) {
    let width = ui.available_width();
    if total > 0 && width > 165.0 {
        let part = (done as f32 / total as f32).min(1.0);
        ui.label(RichText::new(format!("{:.0} %", part * 100.0)).color(pal.accent));
        let (bar, _) = ui.allocate_exact_size(egui::vec2((width * 0.21).min(190.0), 4.0), Sense::hover());
        ui.painter().rect_filled(bar, 2.0, pal.border);
        ui.painter().rect_filled(Rect::from_min_size(bar.min, egui::vec2(bar.width() * part, 4.0)), 2.0, pal.accent);
        if width > 470.0 {
            let a = size_label(done as usize);
            let b = size_label(total as usize);
            ui.label(RichText::new(tf!("{a} из {b}", "{a} of {b}")).small().color(pal.subtext));
        }
    }
    if done > 0 && seconds > 0.2 && width > 640.0 && done < total {
        let rate = size_label((done as f32 / seconds) as usize);
        ui.label(RichText::new(tf!("{rate}/с", "{rate}/s")).small().color(pal.subtext));
    }
    if ui.available_width() > 5.0 {
        ui.add(egui::Label::new(title).truncate()).on_hover_text(title);
    }
}

impl TrorApp {
    fn active_transfer(&self, doc: u64) -> Option<Arc<crate::remote::EditorTransfer>> {
        let transfer = self.remotes.iter().find_map(|r| r.editor_transfer(doc, true))
            .or_else(|| self.remotes.iter().find_map(|r| r.editor_transfer(doc, false)));
        transfer.filter(|t| {
            let (_, _, size, elapsed) = t.status();
            size >= LARGE as u64 || elapsed > 0.25
        })
    }

    pub(in crate::app) fn file_bar(&mut self, ui: &mut Ui, id: Option<u64>, pal: &Palette, actions: &mut Vec<Action>) {
        use crate::widgets;
        if ui.available_height() < 100.0 || ui.available_width() < 150.0 {
            return;
        }
        let doc = id.unwrap_or(u64::MAX);
        let transfer = self.active_transfer(doc);
        let reading = self.file_jobs.reading();
        let writing = self.file_jobs.writing(doc);
        let search = self.search.progress().filter(|_| id.is_some());
        let newer = self.docs.get(self.active).filter(|d| d.id == doc).and_then(|d| self.file_jobs.notice(d));
        if transfer.is_none() && reading.is_none() && !writing && search.is_none() && newer.is_none() {
            return;
        }
        if transfer.is_some() || reading.is_some() || writing {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(70));
        }
        let frame = Frame::new().fill(pal.mantle).inner_margin(Margin::symmetric(10, 4));
        Panel::bottom(egui::Id::unique(("file_progress", doc)))
            .exact_size(38.0).resizable(false).frame(frame).show_separator_line(true)
            .show(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(t) = transfer {
                        let (name, done, total, seconds) = t.status();
                        let title = if t.saving(doc) {
                            if done == 0 {
                                tr!("Проверка версии на сервере").to_owned()
                            } else if ui.available_width() > 700.0 {
                                tr!("Сохранение на сервере · Новые правки останутся во вкладке").to_owned()
                            } else {
                                tr!("Сохранение на сервере").to_owned()
                            }
                        } else {
                            if ui.add(widgets::secondary(tr!("Отменить"), pal)).clicked() {
                                t.cancel_open();
                            }
                            tf!("Загрузка {name}", "Loading {name}")
                        };
                        meter(ui, pal, &title, done, total, seconds);
                    } else if let Some((title, cancel, done, size, seconds)) = reading {
                        if ui.add(widgets::secondary(tr!("Отменить"), pal)).clicked() {
                            cancel.store(true, Ordering::Relaxed);
                        }
                        meter(ui, pal, &title, done, size, seconds);
                    } else if writing {
                        ui.spinner();
                        ui.add(egui::Label::new(tr!("Подготовка к сохранению…")).truncate());
                    } else if let Some((percent, stopped)) = search {
                        if widgets::icon_hint(ui, pal, Icon::Close, tr!("Закрыть (Esc)")).clicked() {
                            actions.push(Action::CloseSearch);
                        }
                        if stopped {
                            if ui.add(widgets::secondary(tr!("Повторить"), pal)).clicked() {
                                self.search.resume();
                            }
                        } else if ui.add(widgets::secondary(tr!("Остановить"), pal)).clicked() {
                            self.search.stop();
                        }
                        if ui.available_width() > 310.0 {
                            if icon_button(ui, pal, Icon::Down).clicked() {
                                self.search.step(Pending::Next);
                            }
                            if icon_button(ui, pal, Icon::Up).clicked() {
                                self.search.step(Pending::Prev);
                            }
                        }
                        let count = self.search.match_count();
                        let query = &self.search.query;
                        let title = if stopped {
                            tf!("Остановлено · Найдено {count}", "Stopped · Found {count}")
                        } else {
                            tf!("Найдено {count} · {query}", "Found {count} · {query}")
                        };
                        meter(ui, pal, &title, percent as u64, 100, 0.0);
                    } else if let Some((time, remote)) = newer {
                        if icon_button(ui, pal, Icon::Close).clicked() {
                            self.file_jobs.forget(doc);
                        }
                        let label = if ui.available_width() > 280.0 { tr!("Сохранить правки") } else { tr!("Сохранить") };
                        if ui.add(widgets::primary(label, pal)).clicked() {
                            actions.push(Action::Save);
                        }
                        if ui.available_width() > 620.0 {
                            ui.label(RichText::new("Ctrl + S").small().color(pal.subtext));
                        }
                        let label = if ui.available_width() > 440.0 {
                            if remote {
                                tf!("Версия сохранена на сервере в {time} · Есть более свежие правки", "Saved to the server at {time} · Newer edits pending")
                            } else {
                                tf!("Файл сохранён в {time} · Есть более свежие правки", "Saved at {time} · Newer edits pending")
                            }
                        } else {
                            tr!("Есть более свежие правки").to_owned()
                        };
                        ui.add(egui::Label::new(label).truncate());
                    }
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_preserves_mixed_endings_and_later_edits() {
        let bytes = "а\r\nб\nв\r\n".as_bytes().to_vec();
        let mut doc = Document::open_remote(5, "test", "/data", bytes.clone()).unwrap();
        doc.begin_save();
        let version = doc.version;
        let saved = Document::from_image(doc.file_image());
        doc.insert_text("ещё");
        assert_eq!(saved.encoded().unwrap(), bytes);
        doc.finish_upload(version, Some(99));
        assert!(doc.dirty());
        assert_eq!(doc.server_hash, Some(99));
        doc.undo();
        assert!(!doc.dirty());
        doc.begin_save();
        let version = doc.version;
        doc.set_encoding(encoding_rs::UTF_8, true);
        doc.finish_upload(version, Some(100));
        assert!(doc.dirty());
    }

    #[test]
    fn cancelled_remote_decode_never_opens_a_tab() {
        let mut jobs = Jobs::default();
        let (tx, result) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        jobs.reads.push(Opening {
            path: "offers.xml".into(), host: Some("example".into()), line: None, size: 23,
            cancel: cancel.clone(), result, bytes: Arc::default(), started: std::time::Instant::now(),
        });
        assert!(tx.send(Ok(Document::empty(17, 0).file_image())).is_ok());
        cancel.store(true, Ordering::Relaxed);
        assert!(jobs.next_read().is_none());
        assert!(jobs.reads.is_empty());
    }
}
