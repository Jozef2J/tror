use crate::remote::{self, JournalHost, Profile, SearchEvent, SearchJob};
use crate::text::document::Document;
use crate::text::editor::{DecoKind, Decoration};
use crate::{theme::Palette, widgets};
use eframe::egui;
use std::sync::atomic::Ordering;
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use regex::Regex;
use std::collections::VecDeque;
use std::sync::LazyLock;

const LIMIT: usize = 512 * 1024;
const MAX_LINES: usize = 4000;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Level {
    #[default]
    All,
    Error,
    Warning,
}

fn severity(line: &str) -> Level {
    static ERROR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:fatal|error|emerg|alert|crit(?:ical)?|uncaught|panic|exception)\b")
            .unwrap()
    });
    static WARNING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:warn(?:ing)?|deprecated)\b").unwrap());
    if ERROR.is_match(line) {
        Level::Error
    } else if WARNING.is_match(line) {
        Level::Warning
    } else {
        Level::All
    }
}

fn continuation(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("Stack trace:")
        || trimmed.starts_with("thrown in ")
        || trimmed.starts_with("Next ")
        || trimmed
            .strip_prefix('#')
            .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
        || (line.len() > trimmed.len() && !trimmed.is_empty())
}

#[derive(Clone)]
struct Entry {
    text: String,
    level: Level,
    lines: usize,
}

impl Entry {
    fn append(&mut self, line: &str) {
        self.text.push_str(line);
        self.text.push('\n');
        self.lines += 1;
    }
}

#[derive(Clone, Default)]
struct Records {
    entries: VecDeque<Entry>,
    bytes: usize,
    lines: usize,
    discarded: usize,
}

impl Records {
    fn discarded(&self) -> usize {
        self.discarded
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn push(&mut self, text: &str) {
        for line in text.lines() {
            if !continuation(line) || self.entries.is_empty() {
                self.entries.push_back(Entry {
                    text: String::new(),
                    level: severity(line),
                    lines: 0,
                });
            }
            self.entries.back_mut().unwrap().append(line);
            self.bytes += line.len() + 1;
            self.lines += 1;
            while self.bytes > LIMIT || self.lines > MAX_LINES {
                let first = self.entries.pop_front().unwrap();
                self.bytes -= first.text.len();
                self.lines -= first.lines;
                self.discarded += first.lines;
            }
        }
    }

    fn render(
        &self,
        level: Level,
        query: &str,
        group: bool,
    ) -> (String, Vec<(usize, usize, Level)>) {
        let query = query.trim().to_lowercase();
        let mut text = String::with_capacity(self.bytes);
        let mut spans = Vec::new();
        let mut offset = 0;
        let mut records = self.entries.iter().peekable();
        while let Some(record) = records.next() {
            if (level != Level::All && level != record.level)
                || (!query.is_empty() && !record.text.to_lowercase().contains(&query))
            {
                continue;
            }
            let mut count = 1;
            while group && records.next_if(|next| next.text == record.text).is_some() {
                count += 1;
            }
            let start = text.len();
            if count > 1 {
                text.push_str(&format!("×{count}  "));
            }
            text.push_str(&record.text);
            let end = offset + text[start..].chars().count();
            if record.level != Level::All {
                spans.push((offset, end - 1, record.level));
            }
            offset = end;
        }
        (text, spans)
    }
}

fn location(line: &str) -> Option<(String, usize)> {
    static SOURCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?:^|[\s"'(])(/[\p{L}\p{N}_.@+/-]+\.[a-z0-9]{1,12})(?: on line |:|\()([1-9][0-9]*)\b"#).unwrap()
    });
    let caps = SOURCE.captures(line)?;
    let path = &caps[1];
    if path[1..]
        .split('/')
        .any(|v| v.is_empty() || matches!(v, "." | ".."))
    {
        return None;
    }
    Some((path.to_owned(), caps[2].parse().ok()?))
}

fn masked(doc: &Document) -> String {
    static FIELD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?im)\b(?:authorization|proxy-authorization|cookie|set-cookie|password|passwd|pwd|token|access[_-]?token|refresh[_-]?token|auth[_-]?token|api[_-]?key|secret|client[_-]?secret|session(?:id)?|phpsessid|x-api-key)\b["']?[ \t]*[:=][ \t]*(.+)"#).unwrap()
    });
    static USER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)[a-z][a-z0-9+.-]*://([^/\s@]+)@").unwrap());
    static BEARER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:bearer|basic)[ \t]+([a-z0-9./_+=~-]+)").unwrap());
    let text = doc.text();
    let (mut cursor, end) = if doc.has_selection() {
        let range = doc.selection();
        (
            doc.slice(..range.start).len_bytes(),
            doc.slice(..range.end).len_bytes(),
        )
    } else {
        (0, text.len())
    };
    let mut spans = Vec::new();
    for pattern in [&*FIELD, &*USER, &*BEARER] {
        for caps in pattern.captures_iter(&text) {
            if let Some(secret) = caps.get(1) {
                spans.push((secret.start(), secret.end()));
            }
        }
    }
    spans.sort_unstable();
    let mut out = String::new();
    for (start, stop) in spans {
        if stop <= cursor || start >= end {
            continue;
        }
        out.push_str(&text[cursor..start.max(cursor)]);
        out.push_str("***");
        cursor = stop.min(end);
    }
    out.push_str(&text[cursor..end]);
    out
}

pub(in crate::app) struct Stream {
    host: JournalHost,
    path: String,
    job: Option<SearchJob>,
    records: Records,
    paused: Option<Records>,
    level: Level,
    query: String,
    group: bool,
    changed: bool,
    last: Option<Instant>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Stream {
    pub(in crate::app) fn new(
        profile: &Profile,
        path: String,
        known: Option<String>,
        ctx: &eframe::egui::Context,
    ) -> Self {
        let mut stream = Self::empty(profile, path);
        stream.start(profile, known, ctx, false);
        stream
    }

    fn empty(profile: &Profile, path: String) -> Self {
        Self {
            host: JournalHost::from(profile),
            path,
            job: None,
            records: Records::default(),
            paused: None,
            level: Level::All,
            query: String::new(),
            group: true,
            changed: false,
            last: None,
        }
    }

    pub(in crate::app) fn matches(&self, host: &JournalHost, path: &str) -> bool {
        &self.host == host && self.path == path
    }

    pub(in crate::app) fn start(
        &mut self,
        profile: &Profile,
        known: Option<String>,
        ctx: &eframe::egui::Context,
        resume: bool,
    ) {
        if self.job.is_some() || self.host != JournalHost::from(profile) {
            return;
        }
        let wake = ctx.clone();
        self.job = Some(remote::follow(
            profile,
            known,
            &self.path,
            resume && !self.records.is_empty(),
            move || wake.request_repaint(),
        ));
        self.paused = None;
        self.invalidate(ctx);
    }

    pub(in crate::app) fn on_host(&self, host: Option<&JournalHost>) -> bool {
        host == Some(&self.host)
    }

    pub(in crate::app) fn is_source(&self, doc: &Document, path: &str) -> bool {
        doc.remote
            .as_ref()
            .is_some_and(|(name, file)| name == &self.host.name && file == path)
    }

    fn invalidate(&mut self, ctx: &egui::Context) {
        self.last = None;
        self.changed = true;
        ctx.request_repaint();
    }

    pub(in crate::app) fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        doc: &Document,
        profile: Option<(&Profile, Option<String>)>,
    ) -> Option<(String, usize)> {
        let profile = profile.filter(|(p, _)| JournalHost::from(*p) == self.host);
        let connected = profile.is_some();
        egui::Frame::new()
            .fill(pal.mantle)
            .inner_margin(8.0)
            .show(ui, |ui| {
                let width = ui.available_width();
                ui.spacing_mut().item_spacing = egui::vec2(7.0, 7.0);
                ui.horizontal_wrapped(|ui| self.controls(ui, pal, width, profile));
                ui.horizontal_wrapped(|ui| self.filters(ui, pal, width, doc, connected))
                    .inner
            })
            .inner
    }

    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        width: f32,
        profile: Option<(&Profile, Option<String>)>,
    ) {
        let space = if width > 535.0 {
            width - 326.0
        } else {
            width - 10.0
        };
        for (text, color, share) in [
            (&self.host.name, pal.text, 0.4),
            (&self.path, pal.subtext, 0.6),
        ] {
            ui.add_sized(
                [space.max(1.0) * share, 28.0],
                egui::Label::new(egui::RichText::new(text).color(color)).truncate(),
            )
            .on_hover_text(text);
        }
        let running = self.job.is_some();
        let (status, color) = if !running {
            (tr!("Остановлено"), pal.subtext)
        } else if self.paused.is_some() {
            (tr!("Пауза"), pal.warn)
        } else {
            (tr!("Идёт чтение"), widgets::ok_color(ui))
        };
        let removed = self.records.discarded();
        ui.colored_label(color, status).on_hover_text(tf!(
            "До 4000 строк или 512 КиБ. Удалено старых строк — {removed}.",
            "Up to 4000 lines or 512 KiB. Older lines removed — {removed}."
        ));
        let pause = if self.paused.is_some() {
            tr!("Продолжить")
        } else {
            tr!("Пауза")
        };
        if ui
            .add_enabled(
                running,
                widgets::secondary(pause, pal).min_size(widgets::ACTION),
            )
            .on_hover_text(tr!("Остановить показ новых строк. Чтение продолжается."))
            .clicked()
        {
            if self.paused.take().is_none() {
                self.paused = Some(self.records.clone());
            } else {
                self.invalidate(ui.ctx());
            }
        }
        if running {
            if widgets::dialog_button(ui, pal, tr!("Остановить"), false) {
                self.stop();
                self.paused = None;
                self.invalidate(ui.ctx());
            }
        } else if ui
            .add_enabled(
                profile.is_some(),
                widgets::secondary(tr!("Возобновить"), pal).min_size(widgets::ACTION),
            )
            .on_hover_text(tr!(
                "Читать с конца файла. Строки за время отключения могут быть пропущены."
            ))
            .on_disabled_hover_text(tr!("Подключитесь к этому хосту в панели."))
            .clicked()
            && let Some((profile, known)) = profile
        {
            self.start(profile, known, ui.ctx(), true);
        }
    }

    fn filters(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        width: f32,
        doc: &Document,
        connected: bool,
    ) -> Option<(String, usize)> {
        let mut changed = false;
        for (level, label) in [
            (Level::All, tr!("Все")),
            (Level::Error, tr!("Ошибки")),
            (Level::Warning, tr!("Предупреждения")),
        ] {
            if widgets::chip(ui, pal, level == self.level, None, label).clicked() {
                self.level = level;
                changed = true;
            }
        }
        changed |= ui
            .add(
                crate::widgets::search_field(&mut self.query)
                    .id_salt(("log_filter", doc.id))
                    .hint_text(tr!("Фильтр по тексту"))
                    .desired_width((width - 632.0).clamp(150.0, 340.0)),
            )
            .changed();
        changed |= ui
            .checkbox(&mut self.group, tr!("Повторы"))
            .on_hover_text(tr!("Объединять одинаковые записи подряд"))
            .changed();
        if changed {
            self.invalidate(ui.ctx());
        }
        let at = doc.cursor_line().min(doc.line_count().saturating_sub(2));
        let source = location(&doc.line(at).to_string());
        let hint = if connected {
            tr!("Поставьте курсор на строку с путём к файлу и номером строки.")
        } else {
            tr!("Подключитесь к этому хосту в панели.")
        };
        let jump = ui
            .add_enabled(
                connected && source.is_some(),
                widgets::secondary(tr!("К строке"), pal).min_size(widgets::ACTION),
            )
            .on_disabled_hover_text(hint)
            .on_hover_text(tr!("Открыть файл на этом хосте"))
            .clicked();
        let copy = widgets::secondary(tr!("Копировать с маской"), pal).min_size(widgets::ACTION);
        if ui.add_enabled(doc.len() != 0, copy)
            .on_hover_text(tr!("Скопировать выделение или отфильтрованные записи. Маска скрывает типовые пароли и токены. Проверьте результат перед отправкой."))
            .clicked()
        {
            ui.ctx().copy_text(masked(doc));
        }
        if jump { source } else { None }
    }

    fn stop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(in crate::app) fn poll(
        &mut self,
        ctx: &eframe::egui::Context,
        doc: &mut Document,
        marks: &mut Vec<Decoration>,
    ) -> Option<String> {
        let mut error = None;
        let mut read = 0;
        while let Some(job) = self.job.as_ref() {
            match job.rx.try_recv() {
                Ok(SearchEvent::Hit { text, .. }) => {
                    read += text.len();
                    self.records.push(&text);
                    self.changed |= self.paused.is_none();
                    if read >= 64 * 1024 {
                        ctx.request_repaint();
                        break;
                    }
                }
                Ok(SearchEvent::Failed(e)) => {
                    error = Some(e);
                    self.stop();
                }
                Ok(SearchEvent::Done(_)) | Err(TryRecvError::Disconnected) => self.stop(),
                Ok(SearchEvent::Status(_)) => (),
                Err(TryRecvError::Empty) => break,
            }
        }
        if self.changed {
            let delay = Duration::from_millis(120);
            if let Some(wait) = self.last.and_then(|last| delay.checked_sub(last.elapsed())) {
                ctx.request_repaint_after(wait);
            } else {
                self.refresh(doc, marks);
            }
        }
        error
    }

    fn refresh(&mut self, doc: &mut Document, marks: &mut Vec<Decoration>) {
        self.changed = false;
        self.last = Some(Instant::now());
        let (text, spans) = self.paused.as_ref().unwrap_or(&self.records).render(
            self.level,
            &self.query,
            self.group,
        );
        doc.refresh_tail(&text);
        marks.clear();
        marks.extend(spans.into_iter().map(|(start, end, level)| Decoration {
            kind: DecoKind::Highlight,
            start,
            end,
            color: Some(if level == Level::Error {
                [243, 139, 168]
            } else {
                [249, 226, 175]
            }),
            message: String::new(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_keeps_the_visible_buffer_and_drop_cancels_reading() {
        let mut stream = Stream::empty(&Profile::new("test".into()), "/error.log".into());
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        stream.job = Some(SearchJob {
            rx,
            cancel: cancel.clone(),
        });
        let ctx = eframe::egui::Context::default();
        let mut doc = Document::empty(1, 0);
        let mut marks = Vec::new();
        stream.paused = Some(stream.records.clone());
        tx.send(SearchEvent::Hit {
            path: "/error.log".into(),
            line: None,
            text: "[error] example\n".into(),
        })
        .unwrap();
        stream.poll(&ctx, &mut doc, &mut marks);
        assert!(doc.text().is_empty());
        stream.paused = None;
        stream.changed = true;
        stream.poll(&ctx, &mut doc, &mut marks);
        assert_eq!(doc.text(), "[error] example\n");
        assert_eq!(marks.len(), 1);
        assert!(!doc.dirty());
        drop(stream);
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn split_php_trace_and_server_levels() {
        let mut records = Records::default();
        for _ in 0..3 {
            records.push("PHP Fatal error: Bad call in /www/a.php on line 12\nStack trace:\n");
            records.push("#0 /www/б.php(9): abc()\n");
        }
        records.push("[warn] nginx process\n[php:error] apache\n[notice] ready\n");
        let (errors, spans) = records.render(Level::Error, "", true);
        assert!(errors.starts_with("×3  PHP Fatal"));
        assert!(errors.contains("apache"));
        assert_eq!(spans.len(), 2);
        assert_eq!(
            records
                .render(Level::Error, "б.PHP", false)
                .0
                .lines()
                .count(),
            9
        );
        assert_eq!(
            records.render(Level::Warning, "", true).0,
            "[warn] nginx process\n"
        );
    }

    #[test]
    fn limits_discard_old_entries_and_preserve_the_newest() {
        let mut records = Records::default();
        records.push(&"a\n".repeat(MAX_LINES + 1));
        assert_eq!(records.discarded, 1);
        records.push(&"large\n".repeat(90_000));
        records.push("last\n");
        assert!(records.render(Level::All, "", false).0.ends_with("last\n"));
        assert!(records.lines <= MAX_LINES && records.bytes <= LIMIT);
    }

    #[test]
    fn masked_selection_uses_context_outside_the_selection() {
        let mut doc = Document::empty(4, 0);
        doc.set_text("тест token=private1\nCookie: sid=private2; other=secret\nhttps://u:private3@host/?token=private4\nAuthorization: Bearer private5\nBasic private6\n{\"password\":\"private 7\"}");
        let out = masked(&doc);
        assert!(!out.contains("private"), "{out}");
        assert!(out.contains("тест token=***\nCookie: ***\nhttps://***@host/?token=***"));
        doc.move_to(11, false);
        doc.move_to(19, true);
        assert_eq!(masked(&doc), "***");
    }

    #[test]
    fn log_locations_only_use_absolute_paths_and_positive_lines() {
        assert_eq!(
            location("#0 /www/б.php(9): abc()"),
            Some(("/www/б.php".into(), 9))
        );
        assert_eq!(location("in /www/a.php on line 12").unwrap().1, 12);
        assert_eq!(location("[php:error] /www/a.php:42").unwrap().1, 42);
        for invalid in [
            "/a/../b.php:2",
            "https://site/a.php:4",
            "//host/a.php:5",
            "/f.php:0",
        ] {
            assert!(location(invalid).is_none());
        }
    }

    #[test]
    #[ignore]
    fn ui_live_log_controls_handle_narrow_panes_and_host_changes() {
        use egui_kittest::{
            Harness,
            kittest::{NodeT, Queryable},
        };
        for (width, dark) in [(330.0, true), (940.0, false)] {
            let pal = crate::theme::palette(dark, 0, &Default::default());
            let profile = Profile::new("site".repeat(45));
            let mut stream = Stream::empty(&profile, "/error.log".repeat(12));
            let mut doc = Document::empty(5, 0);
            stream
                .records
                .push("[warn] /www/one.php:5\n[error] /www/two.php:8\n");
            stream.refresh(&mut doc, &mut Vec::new());
            let other = Profile {
                host: "other.example".into(),
                ..profile
            };
            let mut h = Harness::builder()
                .with_size(egui::vec2(width, 440.0))
                .build_ui(move |ui| {
                    stream.toolbar(ui, &pal, &doc, Some((&other, None)));
                    stream.poll(ui.ctx(), &mut doc, &mut Vec::new());
                    ui.label(doc.text());
                });
            h.run_steps(3);
            let copy = h.get_by_label(tr!("Копировать с маской")).rect();
            assert!(copy.left() >= 0.0 && copy.right() <= width, "{copy:?}");
            assert!(
                h.get_by_label(tr!("К строке"))
                    .accesskit_node()
                    .is_disabled()
            );
            h.get_by_label(tr!("Ошибки")).click();
            h.run_steps(4);
            h.get_by_label_contains("two.php");
            assert!(h.query_by_label_contains("one.php").is_none());
        }
    }
}
