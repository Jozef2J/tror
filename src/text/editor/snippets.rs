use crate::text::document::{Document, EditKind};
use eframe::egui::{self, Event, Key};
use serde::{Deserialize, Serialize};
use std::ops::Range;

mod panel;
mod store;
#[cfg(test)]
mod tests;

const LIMIT: usize = 256 * 1024;
const EXPANDED: usize = 1024 * 1024;

#[derive(Default, Clone, Serialize, Deserialize)]
struct Item {
    name: String,
    trigger: String,
    language: String,
    category: String,
    body: String,
    #[serde(default)]
    favorite: bool,
}

#[derive(Default)]
pub struct Library {
    items: Vec<Item>,
    filter: String,
    language: String,
    category: Option<String>,
    selected: usize,
    form: Option<(Option<usize>, Item)>,
    deleting: bool,
    active: Option<Session>,
    note: String,
    io: Option<std::thread::JoinHandle<Result<Option<Vec<Item>>, String>>>,
}

struct Session {
    doc: u64,
    version: u64,
    fields: Vec<(u16, Range<usize>)>,
    order: Vec<u16>,
    step: usize,
    start: usize,
    end: usize,
}

fn tokens() -> &'static regex::Regex {
    static TOKENS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\$\{([1-9][0-9]{0,3}):([^}\r\n]*)\}|\$(FILENAME|FILEPATH|HOST|DATE|SELECTION|CLIPBOARD)\b").expect("snippet tokens")
    });
    &TOKENS
}

fn alias_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

impl Item {
    fn accepts(&self, doc: &Document) -> bool {
        self.language.is_empty() || self.language == doc.syntax
    }

    fn expand(
        &self,
        doc: &Document,
        start: usize,
        clipboard: impl FnOnce() -> Result<String, String>,
    ) -> Result<(String, Session), String> {
        let mut session = Session {
            doc: doc.id,
            version: doc.version,
            fields: Vec::new(),
            order: Vec::new(),
            step: 0,
            start,
            end: start,
        };
        let overflow = || tr!("Сниппет слишком большой").to_owned();
        let base = doc.line_to_char(doc.char_to_line(start));
        let indent: String = doc
            .slice(base..start)
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .take(1024)
            .collect();
        let mut out = String::new();
        let mut pos = start;
        let mut append = |text: &str| -> Result<usize, String> {
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    out.push('\n');
                    out.push_str(&indent);
                    pos += 1 + indent.len();
                }
                if out.len() + line.len() > EXPANDED {
                    return Err(overflow());
                }
                out.push_str(line);
                pos += line.chars().count();
            }
            Ok(pos)
        };
        let mut values = std::collections::BTreeMap::new();
        let clip = std::cell::LazyCell::new(clipboard);
        let mut last = 0;
        for cap in tokens().captures_iter(&self.body) {
            let Some(token) = cap.get(0) else { continue };
            let at = append(&self.body[last..token.start()])?;
            last = token.end();
            if let Some(n) = cap.get(1).and_then(|v| v.as_str().parse::<u16>().ok()) {
                if session.fields.len() >= 128 {
                    return Err(tr!("В сниппете больше 128 полей").into());
                }
                let value = values
                    .entry(n)
                    .or_insert_with(|| cap.get(2).map_or("", |v| v.as_str()));
                session.fields.push((n, at..append(value)?));
                continue;
            }
            match cap.get(3).map(|v| v.as_str()) {
                Some("FILENAME") => append(&doc.title())?,
                Some("FILEPATH") => append(
                    &doc.remote
                        .as_ref()
                        .map(|(_, p)| p.clone())
                        .or_else(|| doc.path.as_ref().map(|p| p.display().to_string()))
                        .unwrap_or_default(),
                )?,
                Some("HOST") => append(doc.remote.as_ref().map_or("", |(host, _)| host.as_str()))?,
                Some("DATE") => append(&chrono::Local::now().format("%Y-%m-%d").to_string())?,
                Some("SELECTION") => {
                    if doc.selection().len() > EXPANDED {
                        return Err(overflow());
                    }
                    let prefix = self.body[..token.start()]
                        .rsplit('\n')
                        .next()
                        .unwrap_or_default();
                    let inner = if prefix.trim().is_empty() { prefix } else { "" };
                    let selected = doc.selected_text();
                    let mut lines = selected.split('\n');
                    let mut end = append(lines.next().unwrap_or_default())?;
                    for line in lines {
                        append("\n")?;
                        append(inner)?;
                        end = append(line.strip_prefix(&indent).unwrap_or(line))?;
                    }
                    end
                }
                Some("CLIPBOARD") => append(clip.as_deref().map_err(Clone::clone)?)?,
                _ => append(token.as_str())?,
            };
        }
        session.end = append(&self.body[last..])?;
        session.order = values.into_keys().collect();
        Ok((out, session))
    }
}

impl Session {
    fn current(&self) -> Option<Range<usize>> {
        let n = self.order.get(self.step)?;
        self.fields
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, r)| r.clone())
    }
    fn valid(&self, doc: &Document) -> bool {
        doc.id == self.doc
            && doc.version == self.version
            && !doc.multi()
            && !doc.has_block()
            && self.end <= doc.len()
            && self.current().is_some_and(|r| {
                let s = doc.selection();
                r.start <= s.start && s.end <= r.end
            })
    }
    fn select(&self, doc: &mut Document) {
        if let Some(r) = self.current() {
            doc.move_to(r.start, false);
            doc.move_to(r.end, true);
        } else {
            doc.move_to(self.end, false)
        }
    }

    fn change(&mut self, doc: &mut Document, range: Range<usize>, text: &str) -> bool {
        let Some(field) = self.current() else {
            return false;
        };
        let key = self.order[self.step];
        let copies = self.fields.iter().filter(|(k, _)| *k == key).count();
        if text.len().saturating_mul(copies) > EXPANDED {
            crate::system::trace::popup(tr!("Сниппет слишком большой"), false);
            return true;
        }
        let offset = range.start - field.start;
        let len = text.chars().count();
        let mut edits = Vec::new();
        let mut shift = 0isize;
        for (k, r) in &mut self.fields {
            let old = r.start;
            r.start = r.start.saturating_add_signed(shift);
            if *k == key {
                let pos = old + offset;
                edits.push((pos..pos + range.len(), text.to_owned()));
                shift += len as isize - range.len() as isize;
            }
            r.end = r.end.saturating_add_signed(shift);
        }
        edits.reverse();
        let caret = range.start + len;
        doc.apply_edits(&edits, (caret, caret));
        self.end = self.end.saturating_add_signed(shift);
        self.version = doc.version;
        true
    }

    fn edit(&mut self, doc: &mut Document, event: &Event, ctx: &egui::Context) -> bool {
        let Some(field) = self.current() else {
            return false;
        };
        let mut range = doc.selection();
        let value = match event {
            Event::Text(s) | Event::Ime(egui::ImeEvent::Commit(s)) => {
                s.chars().filter(|c| !c.is_control()).collect()
            }
            Event::Paste(s) => s.replace("\r\n", "\n").replace('\r', "\n"),
            Event::Cut if !range.is_empty() => {
                ctx.copy_text(doc.selected_text());
                String::new()
            }
            Event::Key {
                key: Key::Backspace,
                pressed: true,
                modifiers,
                ..
            } => {
                if range.is_empty() {
                    range.start = if modifiers.command {
                        doc.word_left(range.start)
                    } else {
                        range.start.saturating_sub(1)
                    }
                    .max(field.start);
                }
                String::new()
            }
            Event::Key {
                key: Key::Delete,
                pressed: true,
                modifiers,
                ..
            } => {
                if range.is_empty() {
                    range.end = if modifiers.command {
                        doc.word_right(range.end)
                    } else {
                        range.end + 1
                    }
                    .min(field.end);
                }
                String::new()
            }
            _ => return false,
        };
        if value.is_empty()
            && (range.is_empty()
                || matches!(event, Event::Text(_) | Event::Ime(_) | Event::Paste(_)))
        {
            return true;
        }
        self.change(doc, range, &value)
    }
}

impl Library {
    fn shortcut(&self, doc: &Document) -> Option<(usize, Range<usize>)> {
        if doc.has_selection() || doc.multi() || doc.has_block() {
            return None;
        }
        let end = doc.sel.1;
        if end < doc.len() && alias_char(doc.char_at(end)) {
            return None;
        }
        let mut start = end;
        while start > 0 && end - start <= 32 && alias_char(doc.char_at(start - 1)) {
            start -= 1
        }
        if start == end || end - start > 32 {
            return None;
        }
        let word = doc.slice(start..end).to_string();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, s)| s.trigger == word && s.accepts(doc))
            .max_by_key(|(_, s)| !s.language.is_empty())
            .map(|(i, _)| (i, start..end))
    }

    fn insert(&mut self, doc: &mut Document, index: usize, range: Range<usize>) -> bool {
        let Some(item) = self.items.get(index) else {
            return false;
        };
        if doc.multi() || doc.has_block() || !item.accepts(doc) {
            return false;
        }
        let (body, mut session) = match item.expand(doc, range.start, || {
            arboard::Clipboard::new()
                .and_then(|mut c| c.get_text())
                .map(|s| s.replace("\r\n", "\n").replace('\r', "\n"))
                .map_err(|_| tr!("Не удалось прочитать текст из буфера обмена").into())
        }) {
            Ok(v) => v,
            Err(e) => {
                crate::system::trace::popup(e, false);
                return false;
            }
        };
        doc.replace(range, &body, EditKind::Other);
        session.version = doc.version;
        session.select(doc);
        self.active = (!session.order.is_empty()).then_some(session);
        self.selected = index;
        true
    }

    pub(super) fn editing(&self, doc: &Document) -> bool {
        self.active.as_ref().is_some_and(|s| s.valid(doc))
    }
    pub(super) fn claims_tab(&self, doc: &Document) -> bool {
        self.editing(doc) || self.shortcut(doc).is_some()
    }
    pub(super) fn event(&mut self, ctx: &egui::Context, doc: &mut Document, event: &Event) -> bool {
        if !self.editing(doc) {
            self.active = None
        }
        if let Event::Key {
            key,
            modifiers,
            pressed: true,
            ..
        } = event
        {
            if *key == Key::Escape && self.active.take().is_some() {
                doc.move_to(doc.sel.1, false);
                return true;
            }
            if *key == Key::Tab && !modifiers.command && !modifiers.alt && !modifiers.ctrl {
                if let Some(s) = self.active.as_mut() {
                    s.step = if modifiers.shift {
                        s.step.saturating_sub(1)
                    } else {
                        s.step + 1
                    };
                    s.select(doc);
                    if s.step >= s.order.len() {
                        self.active = None
                    }
                    return true;
                }
                if !modifiers.shift
                    && let Some((index, range)) = self.shortcut(doc)
                {
                    self.insert(doc, index, range);
                    return true;
                }
            }
        }
        self.active
            .as_mut()
            .is_some_and(|s| s.edit(doc, event, ctx))
    }
}
