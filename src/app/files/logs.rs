use crate::remote::{self, JournalHost, Profile, SearchEvent, SearchJob};
use crate::text::document::Document;
use crate::text::editor::{DecoKind, Decoration};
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

#[derive(Default)]
struct Records {
    entries: VecDeque<Entry>,
    bytes: usize,
    lines: usize,
    discarded: usize,
}

impl Records {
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

pub(in crate::app) struct Stream {
    host: JournalHost,
    path: String,
    job: Option<SearchJob>,
    records: Records,
    paused: bool,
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
            paused: false,
            level: Level::All,
            query: String::new(),
            group: false,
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
        self.paused = false;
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
                    self.changed = true;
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
        if !self.paused && self.changed {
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
        let (text, spans) = self.records.render(self.level, &self.query, self.group);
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
        stream.paused = true;
        tx.send(SearchEvent::Hit {
            path: "/error.log".into(),
            line: None,
            text: "[error] example\n".into(),
        })
        .unwrap();
        stream.poll(&ctx, &mut doc, &mut marks);
        assert!(doc.text().is_empty());
        stream.paused = false;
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
}
