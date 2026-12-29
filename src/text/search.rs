use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, Button, Key as KeyCode, RichText, Sense, TextEdit};
use regex::{Regex, RegexBuilder};
use ropey::Rope;

use crate::text::document::{Document, EditKind};
use crate::theme::Palette;
use crate::widgets::{Icon, icon_button};

pub const MAX_MATCHES: usize = 100_000;
const SYNC_LIMIT: usize = 256 * 1024;
const BAR_ROW: f32 = 36.0;
const BAR_FIELD: f32 = 30.0;
const BAR_GAP: f32 = 6.0;
pub(crate) const BAR_MARGIN: i8 = 9;
const BAR_INSET: f32 = 2.0 * (BAR_MARGIN as f32 + 1.0);

#[derive(Clone, Copy, PartialEq)]
pub enum Pending {
    FromAnchor,
    Next,
    Prev,
    Replace,
    ReplaceAll,
    DeleteAll,
}

pub enum BarOut {
    Keep,
    Close,
    Files,
}

#[derive(Clone, PartialEq)]
struct Key {
    doc: u64,
    version: u64,
    query: String,
    case: bool,
    word: bool,
    regex: bool,
    extended: bool,
}

struct Found {
    matches: Vec<(usize, usize)>,
    truncated: bool,
}

struct Batch {
    matches: Vec<(usize, usize)>,
    percent: usize,
    done: bool,
    truncated: bool,
}

fn scan(
    rope: &Rope,
    re: &Regex,
    literal_chars: Option<usize>,
    cancel: &AtomicBool,
    mut emit: impl FnMut(Batch),
) {
    let len = rope.len_chars();
    let mut batch = Vec::new();
    let mut count = 0;
    let mut next = 0;
    let mut last = std::time::Instant::now();
    let mut report = |pos: usize, matches: &mut Vec<_>, first: bool| {
        if first || last.elapsed().as_millis() >= 40 {
            emit(Batch {
                matches: std::mem::take(matches),
                percent: (pos as u64 * 100 / len.max(1) as u64).min(99) as usize,
                done: false,
                truncated: false,
            });
            last = std::time::Instant::now();
        }
    };
    let mut base = 0;
    while base < len {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let limit = if literal_chars.is_some() {
            (base + 65536).min(len)
        } else {
            len
        };
        let start = base.saturating_sub(1);
        let end = (limit + literal_chars.unwrap_or(0) + 1).min(len);
        let slice = rope.slice(start..end);
        let mut text = String::with_capacity(slice.len_bytes());
        for chunk in slice.chunks() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            text.push_str(chunk);
        }
        let mut byte = slice.char_to_byte(next.max(base) - start);
        let cutoff = slice.char_to_byte(limit - start);
        let mut pos = next.max(base);
        while byte < cutoff {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let Some(m) = re.find_at(&text, byte) else { break };
            if m.start() >= cutoff {
                break;
            }
            pos += text[byte..m.start()].chars().count();
            if m.is_empty() {
                let Some(ch) = text[m.end()..].chars().next() else { break };
                byte = m.end() + ch.len_utf8();
                pos += 1;
                continue;
            }
            if count == MAX_MATCHES {
                emit(Batch { matches: batch, percent: 100, done: true, truncated: true });
                return;
            }
            next = pos + m.as_str().chars().count();
            batch.push((pos, next));
            pos = next;
            byte = m.end();
            count += 1;
            if count == 1 || count % 256 == 0 {
                report(pos, &mut batch, count == 1);
            }
        }
        base = limit;
        report(base.max(next), &mut batch, false);
    }
    emit(Batch { matches: batch, percent: 100, done: true, truncated: false });
}

struct Job {
    started: std::time::Instant,
    rx: Receiver<Batch>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct SearchState {
    pub open: bool,
    pub replace_mode: bool,
    replacing: bool,
    pub query: String,
    pub replacement: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub extended: bool,
    pub focus_query: bool,
    select_query: bool,
    pub pending: Option<Pending>,
    pub matches: Vec<(usize, usize)>,
    pub truncated: bool,
    pub error: Option<String>,
    pub last_replaced: Option<usize>,
    pub deleted: bool,
    pub visual: Option<(Option<usize>, usize)>,
    re: Option<Regex>,
    key: Option<Key>,
    job: Option<Job>,
    percent: usize,
    stopped: bool,
}

fn find_all(rope: &Rope, re: &Regex, cancel: &AtomicBool) -> Option<Found> {
    let text = String::from(rope);
    let mut matches = Vec::new();
    let mut truncated = false;
    let mut last_byte = 0;
    let mut last_char = 0;
    for (n, m) in re.find_iter(&text).enumerate() {
        if n % 512 == 0 && cancel.load(Ordering::Relaxed) {
            return None;
        }
        if m.is_empty() {
            continue;
        }
        if matches.len() >= MAX_MATCHES {
            truncated = true;
            break;
        }
        let start = last_char + text[last_byte..m.start()].chars().count();
        last_char = start + m.as_str().chars().count();
        last_byte = m.end();
        matches.push((start, last_char));
    }
    Some(Found { matches, truncated })
}

pub fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some(kind @ ('x' | 'u')) => {
                let len = if kind == 'x' { 2 } else { 4 };
                let digits: String = (0..len)
                    .filter_map(|_| chars.next_if(|c| c.is_ascii_hexdigit()))
                    .collect();
                match u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    Some(ch) if digits.len() == len => out.push(ch),
                    _ => {
                        out.push('\\');
                        out.push(kind);
                        out.push_str(&digits);
                    }
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out
}

fn visible_spaces(text: &str) -> String {
    text.chars().map(|ch| match ch {
        ' ' => '·',
        '\t' => '→',
        '\n' => '↵',
        '\r' => '←',
        c => c,
    }).collect()
}

fn search_field(ui: &mut egui::Ui, text: &mut String, widget_id: &str, width: f32, hint: &str) -> egui::Response {
    use egui::TextBuffer;
    let id = ui.make_persistent_id(widget_id);
    let mut inserted = false;
    if ui.memory(|m| m.has_focus(id))
        && let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), id)
    {
        ui.input_mut(|input| {
            input.events.retain(|event| {
                let value = match event {
                    egui::Event::Paste(s) if s.contains(['\n', '\r']) => s.replace("\r\n", "\n").replace('\r', "\n"),
                    egui::Event::Key { key: KeyCode::Enter, pressed: true, modifiers, .. } if modifiers.alt => "\n".into(),
                    _ => return true,
                };
                let range = state.cursor.char_range().unwrap_or_else(|| {
                    egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count()))
                });
                let mut cursor = text.delete_selected(&range);
                text.insert_text_at(&mut cursor, &value, usize::MAX);
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                inserted = true;
                false
            });
        });
        if inserted {
            state.store(ui.ctx(), id);
        }
    }
    let mut layout = |ui: &egui::Ui, text: &dyn TextBuffer, _: f32| {
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.fonts_mut(|f| f.layout_no_wrap(visible_spaces(text.as_str()), font, ui.visuals().text_color()))
    };
    let mut response = ui.add(TextEdit::singleline(text)
        .id(id)
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::ZERO)
        .min_size(egui::vec2(0.0, 20.0))
        .align(egui::Align2::LEFT_CENTER)
        .hint_text(hint)
        .layouter(&mut layout)
        .desired_width(width))
        .on_hover_text(tr!("· пробел, → табуляция, ↵ перенос строки (Alt+Enter)"));
    if inserted {
        response.mark_changed();
    }
    response
}

impl SearchState {
    pub fn open(&mut self, replace: bool, selected: Option<String>) {
        self.open = true;
        self.replace_mode = replace;
        self.replacing = replace;
        self.focus_query = true;
        self.select_query = true;
        self.last_replaced = None;
        if let Some(selected) = selected.filter(|s| !s.is_empty()) {
            self.regex = false;
            self.extended = false;
            self.word = false;
            self.query = selected;
        }
    }

    pub fn new(query: &str, regex: bool) -> Self {
        Self {
            query: query.to_owned(),
            regex,
            ..Default::default()
        }
    }

    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    pub fn matches_on(&self, start: usize, end: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let from = self.matches.partition_point(|m| m.1 <= start);
        self.matches[from..].iter().copied().take_while(move |m| m.0 <= end)
    }

    pub fn close(&mut self) {
        self.open = false;
        self.pending = None;
        if self.searching() || self.stopped {
            self.stop();
            self.key = None;
        }
    }

    pub fn has_query(&self) -> bool {
        !self.query.is_empty()
    }

    pub fn step(&mut self, pending: Pending) -> bool {
        if self.query.is_empty() {
            return false;
        }
        self.open = true;
        self.pending = Some(pending);
        true
    }

    pub fn showing_matches(&self) -> bool {
        self.open && !self.matches.is_empty()
    }

    pub fn matches_between(&self, from: usize, to: usize) -> bool {
        let at = self.matches.partition_point(|m| m.0 < from);
        self.matches.get(at).is_some_and(|m| m.0 < to)
    }

    pub fn leave_visual(&mut self) {
        self.visual = None;
    }

    pub fn visual_failed(&mut self, error: Option<String>) {
        self.pending = None;
        self.error = error;
        self.visual = Some((None, 0));
    }

    pub fn visual_start(&mut self) -> Option<Pending> {
        self.error = None;
        self.pending.take()
    }

    pub fn visual_found(&mut self, current: Option<usize>, total: usize, replaced: Option<(usize, bool)>) {
        self.visual = Some((current, total));
        if let Some((count, deleted)) = replaced {
            self.last_replaced = Some(count);
            self.deleted = deleted;
        }
    }

    pub fn key(&self) -> (String, bool, bool, bool, bool) {
        (self.query.clone(), self.case, self.word, self.regex, self.extended)
    }

    fn info(&self, pal: &Palette, selection: Option<(usize, usize)>) -> RichText {
        let s = self;
        if let Some(error) = &s.error {
            RichText::new(error).color(pal.warn)
        } else if let Some(n) = s.last_replaced {
            let verb = if s.deleted { tr!("удалено") } else { tr!("заменено") };
            RichText::new(format!("{verb}: {n}")).color(pal.subtext)
        } else if s.query.is_empty() {
            RichText::new("")
        } else if s.searching() {
            RichText::new(format!("{} · {}%", s.matches.len(), s.percent)).color(pal.subtext)
        } else if s.stopped {
            RichText::new(tf!("Найдено {}", "Found {}", s.matches.len())).color(pal.subtext)
        } else if let Some((current, total)) = s.visual {
            match (current, total) {
                (_, 0) => RichText::new(tr!("нет совпадений")).color(pal.warn),
                (Some(i), _) => RichText::new(tf!("{} из {total}", "{} of {total}", i + 1)).color(pal.subtext),
                (None, _) => RichText::new(tf!("совпадений: {total}", "matches: {total}")).color(pal.subtext),
            }
        } else if s.matches.is_empty() {
            RichText::new(tr!("нет совпадений")).color(pal.warn)
        } else {
            let total = if s.truncated { format!("{}+", s.matches.len()) } else { s.matches.len().to_string() };
            match selection.and_then(|sel| s.current(sel)) {
                Some(i) => RichText::new(tf!("{} из {total}", "{} of {total}", i + 1)),
                None => RichText::new(tf!("совпадений: {total}", "matches: {total}")),
            }
            .color(pal.subtext)
        }
    }

    pub fn bar_height(&self) -> f32 {
        BAR_INSET + BAR_ROW + if self.replacing { BAR_GAP + BAR_ROW } else { 0.0 }
    }

    pub fn bar(&mut self, ui: &mut egui::Ui, pal: &Palette, selection: Option<(usize, usize)>) -> BarOut {
        let mut out = BarOut::Keep;
        let info = self.info(pal, selection);
        let s = self;
        let replacing = s.replacing;
        let field = |ui: &mut egui::Ui, width: f32, add: &mut dyn FnMut(&mut egui::Ui)| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, BAR_FIELD), Sense::hover());
            ui.painter().rect_filled(rect, 6.0, pal.surface);
            let content = egui::Rect::from_min_max(
                rect.min + egui::vec2(8.0, 3.0),
                rect.max - egui::vec2(2.0, 3.0),
            );
            let mut field_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(content)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            field_ui.set_clip_rect(field_ui.clip_rect().intersect(rect));
            field_ui.spacing_mut().item_spacing.x = 1.0;
            field_ui.spacing_mut().button_padding = egui::vec2(3.0, 1.0);
            add(&mut field_ui);
        };
        ui.spacing_mut().item_spacing.y = 0.0;
        let row_width = ui.available_width();
        let row_layout = || egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(egui::vec2(row_width, BAR_ROW), row_layout(), |ui| {
                    ui.set_min_height(BAR_ROW);
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let (rect, toggle) = ui.allocate_exact_size(egui::vec2(20.0, 24.0), Sense::click());
                    if toggle.hovered() {
                        ui.painter().rect_filled(rect, 4.0, pal.surface);
                    }
                    crate::widgets::chevron(ui.painter(), rect.center(), replacing, pal.subtext);
                    let hint = if replacing { tr!("Скрыть замену") } else { tr!("Показать замену (Ctrl+H)") };
                    toggle.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, hint));
                    if toggle
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        s.replacing = !replacing;
                        s.replace_mode = s.replacing;
                        ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
                    }
                    let mut changed = false;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, pal, Icon::Close).on_hover_text(tr!("Закрыть (Esc)")).clicked() {
                        out = BarOut::Close;
                    }
                    if crate::widgets::icon_hint(ui, pal, Icon::Search, tr!("Искать в файлах (Ctrl+Shift+F)")).clicked() {
                        out = BarOut::Files;
                    }
                    if icon_button(ui, pal, Icon::Down).on_hover_text(tr!("Найти далее (F3)")).clicked() {
                        s.pending = Some(Pending::Next);
                    }
                    if icon_button(ui, pal, Icon::Up).on_hover_text(tr!("Найти ранее (Shift+F3)")).clicked() {
                        s.pending = Some(Pending::Prev);
                    }
                    let status_w = (ui.available_width() - 210.0).clamp(0.0, 110.0);
                    if status_w > 0.0 {
                        ui.add_sized(egui::vec2(status_w, 24.0), egui::Label::new(info.small()).truncate());
                    }
                    let width = ui.available_width().max(0.0);
                    let text_w = (width - 10.0 - 4.0 * 25.0).max(0.0);
                    ui.allocate_ui_with_layout(egui::vec2(width, BAR_FIELD), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    field(ui, width, &mut |ui| {
                        let query = search_field(ui, &mut s.query, "tror_find_query", text_w, tr!("Найти"));
                        if std::mem::take(&mut s.focus_query) {
                            query.request_focus();
                        }
                        if std::mem::take(&mut s.select_query) {
                            crate::widgets::select_all(ui, query.id, &s.query);
                        }
                        changed |= query.changed();
                        if query.lost_focus() && ui.input(|i| i.key_pressed(KeyCode::Enter)) {
                            s.pending = Some(if ui.input(|i| i.modifiers.shift) { Pending::Prev } else { Pending::Next });
                            query.request_focus();
                        }
                        changed |= crate::widgets::search_option(ui, pal, &mut s.case, "Aa", tr!("Учитывать регистр"));
                        changed |= crate::widgets::search_option(ui, pal, &mut s.word, "ab", tr!("Слово целиком"));
                        if crate::widgets::search_option(ui, pal, &mut s.regex, ".*", tr!("Регулярное выражение")) {
                            s.extended = false;
                            changed = true;
                        }
                        if crate::widgets::search_option(ui, pal, &mut s.extended, r"\n", tr!("Расширенный режим: \\n, \\r, \\t, \\0, \\xFF, \\uFFFF")) {
                            s.regex = false;
                            if s.extended && s.query.contains(['\t', '\n', '\r']) {
                                s.query = escape(&s.query);
                            }
                            if s.extended && s.replacement.contains(['\t', '\n', '\r']) {
                                s.replacement = escape(&s.replacement);
                            }
                            changed = true;
                        }
                    });
                    });
                    });
                    if changed {
                        s.pending = Some(Pending::FromAnchor);
                        s.last_replaced = None;
                    }
        });
        if !replacing {
            return out;
        }
        if ui.ctx().viewport_id() != egui::ViewportId::ROOT
            && ui.ctx().content_rect().height() + 1.0 < BAR_INSET + 2.0 * BAR_ROW + BAR_GAP
        {
            ui.ctx().request_repaint();
            return out;
        }
        ui.add_space(BAR_GAP);
        ui.allocate_ui_with_layout(egui::vec2(row_width, BAR_ROW), row_layout(), |ui| {
                    ui.set_min_height(BAR_ROW);
                    ui.spacing_mut().item_spacing.x = 3.0;
                    ui.add_space(23.0);
                    let ready = !s.query.is_empty();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let more = crate::widgets::dots_button(ui, pal).on_hover_text(tr!("Ещё"));
                    let all = ui.add_enabled(ready, Button::new(tr!("Заменить все")).min_size(egui::vec2(0.0, BAR_FIELD)));
                    let one = ui.add_enabled(ready, Button::new(tr!("Заменить")).min_size(egui::vec2(0.0, BAR_FIELD)));
                    let width = ui.available_width().max(0.0);
                    let mut enter = false;
                    ui.allocate_ui_with_layout(egui::vec2(width, BAR_FIELD), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    field(ui, width, &mut |ui| {
                        let hint = if s.regex { "$1, ${name}" } else { tr!("Заменить на") };
                        let replace = search_field(ui, &mut s.replacement, "tror_find_replacement", ui.available_width(), hint);
                        if std::mem::take(&mut s.replace_mode) {
                            replace.request_focus();
                        }
                        if replace.lost_focus() && ui.input(|i| i.key_pressed(KeyCode::Enter)) {
                            enter = true;
                            replace.request_focus();
                        }
                    });
                    });
                    if (one.clicked() || enter) && ready {
                        s.pending = Some(Pending::Replace);
                    }
                    if all.clicked() {
                        s.pending = Some(Pending::ReplaceAll);
                    }
                    egui::Popup::menu(&more)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            ui.set_min_width(260.0);
                            if ui
                                .add_enabled(
                                    ready && (!s.matches.is_empty() || s.visual.is_some_and(|v| v.1 > 0)),
                                    Button::new(tr!("Удалить все совпадения")),
                                )
                                .on_hover_text(tr!(
                                    "Удаляет все найденные совпадения. Если совпадение занимает строку целиком, \
                                     строка удаляется вместе с переводом строки."
                                ))
                                .clicked()
                            {
                                s.pending = Some(Pending::DeleteAll);
                                ui.close();
                            }
                        });
                });
            });
        out
    }

    pub fn pattern(&self) -> Result<Regex, String> {
        self.build()
    }

    pub fn replace_with(&self, re: &Regex, found: &str) -> String {
        if self.regex {
            re.replace(found, self.replacement.as_str()).into_owned()
        } else {
            self.replacement_text()
        }
    }

    fn replacement_text(&self) -> String {
        if self.extended && !self.regex {
            unescape(&self.replacement)
        } else {
            self.replacement.clone()
        }
    }

    pub fn searching(&self) -> bool {
        self.job.is_some()
    }

    pub fn progress(&self) -> Option<(usize, bool)> {
        let visible = self.job.as_ref().is_some_and(|job| job.started.elapsed().as_millis() >= 180);
        (self.open && (visible || self.stopped)).then_some((self.percent, self.stopped))
    }

    pub fn stop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            self.pending = None;
            self.stopped = true;
        }
    }

    pub fn resume(&mut self) {
        self.key = None;
        self.stopped = false;
    }

    fn build(&self) -> Result<Regex, String> {
        if self.extended && !self.regex {
            pattern(&unescape(&self.query), false, self.case, self.word)
        } else {
            pattern(&self.query, self.regex, self.case, self.word)
        }
    }

    pub fn update(&mut self, doc: &Document, ctx: Option<&egui::Context>) {
        if let Some(job) = &self.job {
            while let Ok(batch) = job.rx.try_recv() {
                self.matches.extend(batch.matches);
                self.percent = batch.percent;
                if batch.done {
                    self.truncated = batch.truncated;
                    self.job = None;
                    break;
                }
            }
        }
        let key = Key {
            doc: doc.id,
            version: doc.version,
            query: self.query.clone(),
            case: self.case,
            word: self.word,
            regex: self.regex,
            extended: self.extended,
        };
        if self.key.as_ref() == Some(&key) {
            return;
        }
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.stopped = false;
        self.percent = 0;
        self.key = Some(key);
        self.matches.clear();
        self.truncated = false;
        self.error = None;
        self.re = None;
        if self.query.is_empty() {
            return;
        }
        let re = match self.build() {
            Ok(re) => re,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        self.re = Some(re.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        match ctx {
            Some(ctx) if doc.len_bytes() > SYNC_LIMIT => {
                let (tx, rx) = channel();
                let rope = doc.rope();
                let flag = cancel.clone();
                let ctx = ctx.clone();
                ctx.request_repaint_after(std::time::Duration::from_millis(185));
                let literal = (!self.regex).then(|| {
                    if self.extended { unescape(&self.query).chars().count() } else { self.query.chars().count() }
                });
                std::thread::spawn(move || {
                    scan(&rope, &re, literal, &flag, |batch| {
                        if tx.send(batch).is_ok() {
                            ctx.request_repaint();
                        }
                    });
                });
                self.job = Some(Job { started: std::time::Instant::now(), rx, cancel });
            }
            _ => {
                if let Some(found) = find_all(&doc.rope(), &re, &cancel) {
                    self.matches = found.matches;
                    self.truncated = found.truncated;
                }
            }
        }
    }

    pub fn current(&self, selection: (usize, usize)) -> Option<usize> {
        let i = self.matches.partition_point(|m| m.0 < selection.0);
        (self.matches.get(i)? == &selection).then_some(i)
    }

    pub fn apply_pending(&mut self, doc: &mut Document, ctx: Option<&egui::Context>) {
        let Some(pending) = self.pending else {
            return;
        };
        if pending != Pending::ReplaceAll {
            self.update(doc, ctx);
        }
        match pending {
            Pending::Replace => {
                self.pending = Some(Pending::Next);
                if self.searching() {
                    return;
                }
                let range = doc.selection();
                if let Some(re) = &self.re
                    && self.current((range.start, range.end)).is_some()
                {
                    let replaced = if self.regex && self.replacement.contains('$') {
                        let rope = doc.rope();
                        let start = rope.char_to_byte(range.start);
                        let end = rope.char_to_byte(range.end);
                        let text = String::from(&rope);
                        re.captures_at(&text, start).and_then(|caps| {
                            let matched = caps.get(0)?;
                            if matched.start() != start || matched.end() != end {
                                return None;
                            }
                            let mut out = String::new();
                            caps.expand(&self.replacement, &mut out);
                            Some(out)
                        })
                    } else {
                        Some(self.replacement_text())
                    };
                    if let Some(replaced) = replaced {
                        doc.replace(range, &replaced, EditKind::Other);
                    }
                }
                self.apply_pending(doc, ctx);
            }
            Pending::DeleteAll => {
                self.pending = None;
                if let Some(re) = &self.re {
                    let text = doc.text();
                    let mut out = String::with_capacity(text.len());
                    let mut last = 0;
                    let mut count = 0;
                    for m in re.find_iter(&text) {
                        if m.is_empty() || m.start() < last {
                            continue;
                        }
                        let mut end = m.end();
                        let line_start = m.start() == 0 || text.as_bytes()[m.start() - 1] == b'\n';
                        if line_start && text[end..].starts_with("\r\n") {
                            end += 2;
                        } else if line_start && text[end..].starts_with('\n') {
                            end += 1;
                        }
                        out.push_str(&text[last..m.start()]);
                        last = end;
                        count += 1;
                    }
                    out.push_str(&text[last..]);
                    if count > 0 {
                        doc.set_text(&out);
                    }
                    self.last_replaced = Some(count);
                    self.deleted = true;
                    self.update(doc, ctx);
                }
            }
            Pending::ReplaceAll => {
                self.pending = None;
                if !self.query.is_empty() && let Ok(re) = self.build() {
                    let text = doc.text();
                    let replacement = self.replacement_text();
                    let mut out = String::with_capacity(text.len());
                    let mut count = 0;
                    let mut last = 0;
                    if self.regex && replacement.contains('$') {
                        for caps in re.captures_iter(&text) {
                            let m = caps.get(0).unwrap();
                            out.push_str(&text[last..m.start()]);
                            caps.expand(&replacement, &mut out);
                            last = m.end();
                            count += 1;
                        }
                    } else {
                        for m in re.find_iter(&text) {
                            out.push_str(&text[last..m.start()]);
                            out.push_str(&replacement);
                            last = m.end();
                            count += 1;
                        }
                    }
                    if count > 0 {
                        out.push_str(&text[last..]);
                        doc.set_text(&out);
                    }
                    self.last_replaced = Some(count);
                    self.deleted = false;
                }
                self.update(doc, ctx);
            }
            Pending::FromAnchor | Pending::Next | Pending::Prev => {
                if self.searching() && (self.matches.is_empty()
                    || (pending == Pending::FromAnchor && self.matches.last().is_some_and(|m| m.0 < doc.selection().start)))
                {
                    return;
                }
                self.pending = None;
                if self.matches.is_empty() {
                    return;
                }
                let range = doc.selection();
                let index = match pending {
                    Pending::Prev => {
                        let i = self.matches.partition_point(|m| m.1 <= range.start);
                        if i == 0 {
                            self.matches.len() - 1
                        } else {
                            i - 1
                        }
                    }
                    _ => {
                        let anchor = if pending == Pending::Next {
                            range.end
                        } else {
                            range.start
                        };
                        let i = self.matches.partition_point(|m| m.0 < anchor);
                        if i == self.matches.len() { 0 } else { i }
                    }
                };
                let (start, end) = self.matches[index];
                doc.jump_to(start, end);
            }
        }
    }
}

pub fn pattern(query: &str, regex: bool, case: bool, word: bool) -> Result<Regex, String> {
    let mut source = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    if word {
        source = format!(r"\b(?:{source})\b");
    }
    RegexBuilder::new(&source)
        .case_insensitive(!case)
        .multi_line(true)
        .build()
        .map_err(|e| tf!("Ошибка в выражении: {e}", "Error in the expression: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_bar_fits_both_native_heights() {
        use egui_kittest::{Harness, kittest::Queryable};

        let pal = crate::theme::palette(true, 0, &Default::default());
        let render = |replacing| {
            let search = SearchState { replacing, ..Default::default() };
            let height = search.bar_height();
            let harness_margin = 8.0;
            let mut harness = Harness::builder()
                .with_size(egui::vec2(540.0, height) + egui::Vec2::splat(2.0 * harness_margin))
                .build_ui_state(
                    move |ui, search: &mut SearchState| {
                        egui::Frame::new()
                            .stroke(egui::Stroke::new(1.0, pal.border))
                            .inner_margin(egui::Margin::symmetric(8, BAR_MARGIN))
                            .show(ui, |ui| { let _ = search.bar(ui, &pal, None); });
                    },
                    search,
                );
            harness.run_steps(3);
            let mut rects: Vec<_> = harness.get_all_by_role(egui::accesskit::Role::TextInput)
                .map(|node| node.rect().translate(egui::Vec2::splat(-harness_margin))).collect();
            rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
            assert_eq!(rects.len(), if replacing { 2 } else { 1 });
            assert!((rects[0].top() - (height - rects.last().unwrap().bottom())).abs() <= 2.0, "{rects:?}");
            for rect in &rects {
                assert!(rect.bottom() <= height - 10.0, "{rect:?}");
            }
            for hint in [tr!("Учитывать регистр"), tr!("Слово целиком"), tr!("Регулярное выражение"), tr!("Расширенный режим: \\n, \\r, \\t, \\0, \\xFF, \\uFFFF")] {
                let button = harness.get_by_label(hint).rect().translate(egui::Vec2::splat(-harness_margin));
                assert!((button.center().y - rects[0].center().y).abs() <= 1.0, "{button:?} vs {rects:?}");
            }
            if replacing {
                assert!(rects[1].top() - rects[0].bottom() >= BAR_GAP);
                assert!((rects[1].left() - rects[0].left()).abs() <= 1.0);
                assert!((rects[1].height() - rects[0].height()).abs() <= 1.0);
                let replace_all = harness.get_by_label(tr!("Заменить все")).rect().translate(egui::Vec2::splat(-harness_margin));
                assert!(replace_all.bottom() <= height - 6.0, "{replace_all:?} vs {height}");
                assert!((replace_all.center().y - rects[1].center().y).abs() <= 2.0);
            }
            rects[0]
        };
        let collapsed = render(false);
        let expanded = render(true);
        assert!((collapsed.top() - expanded.top()).abs() <= 1.0);
        assert!((collapsed.left() - expanded.left()).abs() <= 1.0);
        assert!((collapsed.right() - expanded.right()).abs() <= 1.0);
    }

    fn step(s: &mut SearchState, d: &mut Document, pending: Pending) {
        s.pending = Some(pending);
        s.apply_pending(d, None);
    }

    #[test]
    fn finds_in_char_indices_and_wraps() {
        let mut d = Document::from_text("тест Тест\nтест");
        let mut s = SearchState {
            query: "тест".into(),
            ..Default::default()
        };
        s.update(&d, None);
        assert_eq!(s.matches, vec![(0, 4), (5, 9), (10, 14)]);
        s.case = true;
        s.update(&d, None);
        assert_eq!(s.matches, vec![(0, 4), (10, 14)]);

        step(&mut s, &mut d, Pending::FromAnchor);
        assert_eq!(d.sel, (0, 4));
        assert_eq!(s.current(d.sel), Some(0));
        step(&mut s, &mut d, Pending::Next);
        assert_eq!(d.sel, (10, 14));
        step(&mut s, &mut d, Pending::Next);
        assert_eq!(d.sel, (0, 4));
        step(&mut s, &mut d, Pending::Prev);
        assert_eq!(d.sel, (10, 14));
    }

    #[test]
    fn selected_whitespace_is_literal_in_both_fields() {
        for needle in [" ", "\n", "\n  ", " \n\t\n", r"\n", "a.b"] {
            let mut s = SearchState { regex: true, word: true, extended: true, ..Default::default() };
            let mut d = Document::from_text(&format!("x{needle}y{needle}z"));
            s.open(false, Some(needle.into()));
            assert_eq!(s.query, needle);
            assert!(!s.regex && !s.extended && !s.word);
            s.replacement = "\n ".into();
            step(&mut s, &mut d, Pending::ReplaceAll);
            assert_eq!(d.text(), "x\n y\n z");
        }
    }

    #[test]
    fn extended_mode_and_delete_all() {
        assert_eq!(unescape(r"a\tb\nc\x41\u0416\\\q"), "a\tb\ncAЖ\\\\q");
        assert_eq!(escape("a\n\tb\\"), r"a\n\tb\\");
        let mut d = Document::from_text("x\r\nfoo\r\ny foo\r\nfoo");
        let mut s = SearchState {
            query: r"foo\r\n".into(),
            extended: true,
            ..Default::default()
        };
        s.update(&d, None);
        assert_eq!(s.matches.len(), 2);
        s.query = "foo".into();
        step(&mut s, &mut d, Pending::DeleteAll);
        assert_eq!(d.rope.to_string(), "x\r\ny \r\n");
        assert_eq!(s.last_replaced, Some(3));
        let mut d = Document::from_text("a,b");
        s.query = ",".into();
        s.replacement = r"\n".into();
        step(&mut s, &mut d, Pending::ReplaceAll);
        assert_eq!(d.rope.to_string(), "a\nb");
    }

    #[test]
    fn whole_word_and_invalid_regex() {
        let d = Document::from_text("cat concat cat_ cat");
        let mut s = SearchState {
            query: "cat".into(),
            word: true,
            ..Default::default()
        };
        s.update(&d, None);
        assert_eq!(s.matches, vec![(0, 3), (16, 19)]);
        s.regex = true;
        s.query = "(".into();
        s.update(&d, None);
        assert!(s.error.is_some());
        assert!(s.matches.is_empty());
    }

    #[test]
    fn find_after_replace_opens_collapsed() {
        let mut s = SearchState::default();
        s.open(true, None);
        assert!(s.replacing);
        s.close();
        s.open(false, None);
        assert!(!s.replacing);
        assert!(!s.replace_mode);
        s.open(true, None);
        assert!(s.replacing);
    }

    #[test]
    fn replace_one_then_all_with_groups_and_undo() {
        let mut d = Document::from_text("width: 10px; height: 20px; top: 5px");
        let mut s = SearchState {
            query: r"(\d+)px".into(),
            replacement: "${1}rem".into(),
            regex: true,
            ..Default::default()
        };
        step(&mut s, &mut d, Pending::FromAnchor);
        step(&mut s, &mut d, Pending::Replace);
        assert_eq!(d.rope.to_string(), "width: 10rem; height: 20px; top: 5px");
        assert_eq!(d.sel, (22, 26));
        step(&mut s, &mut d, Pending::ReplaceAll);
        assert_eq!(d.rope.to_string(), "width: 10rem; height: 20rem; top: 5rem");
        assert_eq!(s.last_replaced, Some(2));
        assert!(d.dirty());
        d.undo();
        assert_eq!(d.rope.to_string(), "width: 10rem; height: 20px; top: 5px");
    }

    #[test]
    fn replace_one_respects_document_match_boundaries() {
        let mut d = Document::from_text("concat cat\ncat");
        let mut s = SearchState {
            query: "cat".into(),
            replacement: "dog".into(),
            word: true,
            ..Default::default()
        };
        d.jump_to(3, 6);
        step(&mut s, &mut d, Pending::Replace);
        assert_eq!(d.text(), "concat cat\ncat");
        assert_eq!(d.selection(), 7..10);
        step(&mut s, &mut d, Pending::Replace);
        assert_eq!(d.text(), "concat dog\ncat");

        let mut d = Document::from_text("xfoo\nfoo");
        s.query = "^(foo)".into();
        s.replacement = "$1!".into();
        s.word = false;
        s.regex = true;
        d.jump_to(1, 4);
        step(&mut s, &mut d, Pending::Replace);
        assert_eq!(d.text(), "xfoo\nfoo");
        assert_eq!(d.selection(), 5..8);
        step(&mut s, &mut d, Pending::Replace);
        assert_eq!(d.text(), "xfoo\nfoo!");
        d.undo();
        assert_eq!(d.text(), "xfoo\nfoo");
    }

    #[test]
    fn replace_one_expands_groups_in_original_context() {
        let mut d = Document::from_text("якот кот");
        let mut s = SearchState {
            query: r"^(кот)|(кот)".into(),
            replacement: "<$1:$2>".into(),
            regex: true,
            ..Default::default()
        };
        d.jump_to(4, 1);
        step(&mut s, &mut d, Pending::Replace);
        assert_eq!(d.text(), "я<:кот> кот");
        d.undo();
        assert_eq!(d.text(), "якот кот");
    }

    #[test]
    fn background_replace_never_writes_into_another_tab() {
        let mut first = Document::from_text(&"foo ".repeat(SYNC_LIMIT / 4 + 1));
        first.jump_to(0, 3);
        let mut second = Document::from_text("foo");
        second.id = 2;
        second.jump_to(0, 3);
        let mut s = SearchState::new("foo", false);
        s.replacement = "bar".into();
        s.step(Pending::Replace);
        s.apply_pending(&mut first, Some(&egui::Context::default()));
        assert!(s.searching());
        s.apply_pending(&mut second, None);
        assert_eq!(second.text(), "foo");
        assert!(!first.dirty());
        assert!(!second.dirty());
    }

    #[test]
    fn closing_search_cancels_queued_replacement() {
        let mut d = Document::from_text("foo");
        d.jump_to(0, 3);
        let mut s = SearchState::new("foo", false);
        s.open(true, None);
        s.replacement = "bar".into();
        s.step(Pending::Replace);
        s.close();
        s.open(false, None);
        s.apply_pending(&mut d, None);
        assert_eq!(d.text(), "foo");
        assert!(!d.dirty());
    }

    #[test]
    fn replace_all_exceeds_preview_limit_and_keeps_unicode_positions() {
        let text = "я🦀x\n".repeat(MAX_MATCHES + 1);
        let mut d = Document::from_text(&text);
        let mut s = SearchState::new("🦀x", false);
        s.update(&d, None);
        assert!(s.truncated);
        assert_eq!(s.matches[MAX_MATCHES - 1], (4 * MAX_MATCHES - 3, 4 * MAX_MATCHES - 1));
        s.replacement = "$1".into();
        step(&mut s, &mut d, Pending::ReplaceAll);
        assert_eq!(s.last_replaced, Some(MAX_MATCHES + 1));
        assert_eq!(d.text(), "я$1\n".repeat(MAX_MATCHES + 1));
        d.undo();
        assert_eq!(d.text(), text);
    }

    #[test]
    fn plain_replacement_is_literal() {
        let mut d = Document::from_text("a.b a.b");
        let mut s = SearchState {
            query: "a.b".into(),
            replacement: "$1".into(),
            ..Default::default()
        };
        step(&mut s, &mut d, Pending::ReplaceAll);
        assert_eq!(d.rope.to_string(), "$1 $1");
    }

    #[test]
    fn background_search_delivers_results() {
        let line = "SELECT * FROM orders WHERE status = 'new';\n";
        let d = Document::from_text(&line.repeat(SYNC_LIMIT / line.len() + 10));
        let mut s = SearchState {
            query: "orders".into(),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        s.update(&d, Some(&ctx));
        assert!(s.searching());
        for _ in 0..500 {
            s.update(&d, Some(&ctx));
            if !s.searching() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(s.matches.len(), d.line_count() - 1);
        assert_eq!(s.matches[1], (line.len() + 14, line.len() + 20));
    }

    #[test]
    #[ignore]
    fn perf_replace_all_and_save() {
        let mut d = Document::open(1, std::path::Path::new("/tmp/demo/dump.sql")).unwrap();
        let mut s = SearchState {
            query: "VALUES".into(),
            replacement: "values".into(),
            case: true,
            ..Default::default()
        };
        let at = std::time::Instant::now();
        step(&mut s, &mut d, Pending::ReplaceAll);
        eprintln!(
            "заменить все: {:.0} мс, замен {:?}",
            at.elapsed().as_secs_f64() * 1e3,
            s.last_replaced
        );
        let at = std::time::Instant::now();
        let bytes = d.encoded().unwrap();
        std::fs::write("/tmp/tror_perf_save.sql", &bytes).unwrap();
        eprintln!(
            "сохранение {} МБ: {:.0} мс",
            bytes.len() / 1024 / 1024,
            at.elapsed().as_secs_f64() * 1e3
        );
        let _ = std::fs::remove_file("/tmp/tror_perf_save.sql");
    }

    #[test]
    fn chunks_keep_unicode_words_and_overlapping_boundaries() {
        for (needle, word) in [("ёж", true), ("ёж\nяблоко", false), ("ааа", false)] {
            let text = format!("{}ЁЖ\nяблоко {}аёж ёж", " ".repeat(65535), "а".repeat(65540));
            let rope = Rope::from_str(&text);
            let re = pattern(needle, false, false, word).unwrap();
            let cancel = AtomicBool::new(false);
            let expected = find_all(&rope, &re, &cancel).unwrap();
            let mut found = Vec::new();
            scan(&rope, &re, Some(needle.chars().count()), &cancel, |b| found.extend(b.matches));
            assert_eq!(found, expected.matches);
        }
    }

    #[test]
    fn cancelled_scan_keeps_first_match_and_never_completes() {
        let rope = Rope::from_str(&"ёж ".repeat(120000));
        let re = pattern("ёж", false, false, false).unwrap();
        let cancel = AtomicBool::new(false);
        let mut results = Vec::new();
        scan(&rope, &re, Some(2), &cancel, |b| {
            assert!(!b.done);
            results.extend(b.matches);
            cancel.store(true, Ordering::Relaxed);
        });
        assert_eq!(results, [(0, 2)]);
    }

    #[test]
    fn stopped_search_keeps_only_the_results_already_shown() {
        let mut d = Document::from_text("alpha beta alpha");
        let mut s = SearchState::new("alpha", false);
        s.open(false, None);
        s.update(&d, None);
        s.matches.clear();
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        s.job = Some(Job { started: std::time::Instant::now(), rx, cancel: cancel.clone() });
        assert!(tx.send(Batch { matches: vec![(0, 5)], done: false, truncated: false, percent: 40 }).is_ok());
        step(&mut s, &mut d, Pending::Next);
        assert_eq!(d.sel, (0, 5));
        assert!(s.searching());
        s.stop();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(tx.send(Batch { matches: vec![(11, 16)], done: true, truncated: false, percent: 100 }).is_err());
        s.update(&d, None);
        assert_eq!(s.matches, [(0, 5)]);
        assert_eq!(s.progress(), Some((40, true)));
        s.resume();
        s.update(&d, None);
        assert_eq!(s.matches, [(0, 5), (11, 16)]);
    }
}
