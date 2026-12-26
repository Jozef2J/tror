use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui::Color32;
use ropey::Rope;
use syntect::highlighting::{Highlighter as Styler, Theme};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use two_face::theme::EmbeddedThemeName;

pub const FRAME_BUDGET: Duration = Duration::from_millis(8);
pub(super) const FULL_LIMIT: usize = 2 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 10_000;
const CHECKPOINT: usize = 16;
const WINDOW_WARMUP: usize = 200;
const WINDOW_MARGIN: usize = 250;
const WINDOW_SLACK: usize = 60;

pub const SYNTAX_PARTS: [(&str, &str); 12] = [
    ("", "Обычный текст кода"),
    ("comment", "Комментарии"),
    ("string", "Строки"),
    ("constant", "Константы"),
    ("constant.numeric", "Числа"),
    ("keyword", "Ключевые слова"),
    ("storage", "Типы и модификаторы"),
    ("entity.name.function", "Имена функций"),
    ("entity.name.tag", "Теги"),
    ("entity.other.attribute-name", "Атрибуты"),
    ("variable", "Переменные"),
    ("support", "Встроенные функции и классы"),
];

pub const DEFAULT_DARK: &str = "Catppuccin Mocha";
pub const DEFAULT_LIGHT: &str = "Catppuccin Latte";

pub struct Syntaxes {
    pub set: SyntaxSet,
    themes: two_face::theme::EmbeddedLazyThemeSet,
    theme: Theme,
    pub generation: u64,
    pub names: Vec<String>,
}

impl Syntaxes {
    fn foreground(&self) -> Color32 {
        let c = self
            .theme
            .settings
            .foreground
            .unwrap_or(syntect::highlighting::Color::WHITE);
        Color32::from_rgb(c.r, c.g, c.b)
    }

    fn styler(&self) -> Styler<'_> {
        Styler::new(&self.theme)
    }

    fn highlight_line(
        &self,
        rope: &Rope,
        line: usize,
        state: &mut State,
        styler: &Styler<'_>,
        scratch: &mut Scratch,
    ) -> Vec<Span> {
        highlight_line(rope, line, state, &self.set, styler, scratch)
    }

    pub fn print_html(&self, text: &str, syntax: &str, title: &str) -> String {
        let theme = self.themes.get(EmbeddedThemeName::InspiredGithub);
        let syntax = self.syntax(syntax);
        let body = syntect::html::highlighted_html_for_string(text, &self.set, syntax, theme)
            .unwrap_or_else(|_| format!("<pre>{}</pre>", escape(text)));
        format!(
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title><style>\
             body{{margin:0;font:12px/1.45 Consolas,'DejaVu Sans Mono',Menlo,monospace}}\
             pre{{margin:0;padding:8mm;white-space:pre-wrap;word-break:break-all;background:#fff!important}}\
             @page{{margin:12mm}}</style></head><body>{body}\
             <script>window.onload=function(){{window.print()}}</script></body></html>",
            escape(title)
        )
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn theme_names() -> Vec<&'static str> {
    two_face::theme::EmbeddedLazyThemeSet::theme_names()
        .iter()
        .map(|name| name.as_name())
        .collect()
}

impl Syntaxes {
    pub fn new() -> Self {
        let set = two_face::syntax::extra_newlines();
        let themes = two_face::theme::extra();
        let mut names: Vec<String> = set
            .syntaxes()
            .iter()
            .filter(|s| !s.hidden)
            .map(|s| s.name.clone())
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        Self {
            set,
            theme: themes.get(EmbeddedThemeName::CatppuccinMocha).clone(),
            themes,
            generation: 0,
            names,
        }
    }

    pub fn set_theme(&mut self, name: &str, colors: &BTreeMap<String, [u8; 3]>) {
        let found = two_face::theme::EmbeddedLazyThemeSet::theme_names()
            .iter()
            .find(|theme| theme.as_name() == name)
            .copied()
            .unwrap_or(EmbeddedThemeName::CatppuccinMocha);
        let mut theme = self.themes.get(found).clone();
        let mut parts: Vec<(&String, &[u8; 3])> = colors.iter().collect();
        parts.sort_by_key(|(prefix, _)| prefix.len());
        for (prefix, [r, g, b]) in parts {
            let color = syntect::highlighting::Color {
                r: *r,
                g: *g,
                b: *b,
                a: 255,
            };
            if prefix.is_empty() {
                theme.settings.foreground = Some(color);
                continue;
            }
            let matches = |scope: &syntect::parsing::Scope| {
                let name = scope.build_string();
                name == *prefix
                    || name
                        .strip_prefix(prefix.as_str())
                        .is_some_and(|rest| rest.starts_with('.'))
            };
            for item in &mut theme.scopes {
                let hit = item
                    .scope
                    .selectors
                    .iter()
                    .any(|s| s.path.as_slice().last().is_some_and(&matches));
                if hit && item.style.foreground.is_some() {
                    item.style.foreground = Some(color);
                }
            }
            if let Ok(scope) = prefix.parse() {
                theme.scopes.push(syntect::highlighting::ThemeItem {
                    scope,
                    style: syntect::highlighting::StyleModifier {
                        foreground: Some(color),
                        background: None,
                        font_style: None,
                    },
                });
            }
        }
        self.theme = theme;
        self.generation += 1;
    }

    pub fn detect(&self, path: Option<&Path>, text: &str) -> String {
        let inner = path.and_then(|p| {
            let name = p.file_name()?.to_str()?;
            let lower = name.to_ascii_lowercase();
            lower
                .ends_with(".gz")
                .then(|| p.with_file_name(&name[..name.len() - 3]))
        });
        let by_path = inner.as_deref().or(path).and_then(|p| {
            let name = p.file_name()?.to_str()?;
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let lower = ext.to_lowercase();
            let alias = match lower.as_str() {
                "twig" => Some("HTML (Twig)"),
                "tpl" | "htm" | "xhtml" => Some("HTML"),
                "phtml" | "php5" | "php7" | "php8" | "inc" | "module" => Some("PHP"),
                "mjs" | "cjs" => Some("JavaScript (Babel)"),
                _ => None,
            };
            alias
                .and_then(|n| self.set.find_syntax_by_name(n))
                .or_else(|| self.set.find_syntax_by_extension(name))
                .or_else(|| self.set.find_syntax_by_extension(ext))
                .or_else(|| self.set.find_syntax_by_extension(&lower))
        });
        if inner
            .as_deref()
            .or(path)
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("log") || e.eq_ignore_ascii_case("txt"))
        {
            return "Plain Text".into();
        }
        by_path
            .or_else(|| {
                self.set
                    .find_syntax_by_first_line(text.lines().next().unwrap_or(""))
            })
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Plain Text".into())
    }

    fn syntax(&self, name: &str) -> &SyntaxReference {
        self.set
            .find_syntax_by_name(name)
            .unwrap_or_else(|| self.set.find_syntax_plain_text())
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Span {
    pub len: u32,
    pub color: Color32,
}

type State = (ParseState, ScopeStack);

#[derive(Default)]
struct Entry {
    spans: Vec<Span>,
    state: Option<Box<State>>,
}

struct Window {
    version: u64,
    start: usize,
    entries: Vec<Vec<Span>>,
}

struct Builder {
    version: u64,
    start: usize,
    end: usize,
    state: State,
    entries: Vec<Vec<Span>>,
}

#[derive(Default)]
pub struct Highlighter {
    style: Option<(String, u64, bool)>,
    entries: Vec<Entry>,
    dirty: Option<(usize, usize)>,
    shown: Option<Window>,
    building: Option<Builder>,
    fresh: Option<usize>,
    buf: Scratch,
    pub default_color: Color32,
}

#[derive(Default)]
struct Scratch {
    line: String,
    colors: std::collections::HashMap<Vec<Scope>, Color32>,
}

fn fresh_state(syntax: &SyntaxReference) -> State {
    (ParseState::new(syntax), ScopeStack::new())
}

fn highlight_line(
    rope: &Rope,
    line: usize,
    state: &mut State,
    set: &SyntaxSet,
    styler: &Styler<'_>,
    scratch: &mut Scratch,
) -> Vec<Span> {
    let slice = rope.line(line);
    if slice.len_bytes() > MAX_LINE_BYTES {
        return Vec::new();
    }
    let buf = &mut scratch.line;
    buf.clear();
    for chunk in slice.chunks() {
        buf.push_str(chunk);
    }
    let Ok(ops) = state.0.parse_line(buf, set) else {
        return Vec::new();
    };
    let colors = &mut scratch.colors;
    let mut color_of = |stack: &ScopeStack| -> Color32 {
        if let Some(color) = colors.get(stack.as_slice()) {
            return *color;
        }
        let c = styler.style_for_stack(stack.as_slice()).foreground;
        let color = Color32::from_rgb(c.r, c.g, c.b);
        colors.insert(stack.as_slice().to_vec(), color);
        color
    };
    let mut spans: Vec<Span> = Vec::new();
    let mut push = |len: usize, color: Color32| {
        if len == 0 {
            return;
        }
        let len = len as u32;
        match spans.last_mut() {
            Some(last) if last.color == color => last.len += len,
            _ => spans.push(Span { len, color }),
        }
    };
    let mut at = 0;
    let mut color = color_of(&state.1);
    for (pos, op) in &ops {
        let pos = (*pos).min(buf.len());
        if pos > at {
            push(pos - at, color);
            at = pos;
        }
        if state.1.apply(op).is_err() {
            return Vec::new();
        }
        color = color_of(&state.1);
    }
    push(buf.len() - at, color);
    spans
}

impl Highlighter {
    pub fn reset(&mut self) {
        self.style = None;
    }

    pub fn edit(&mut self, start_line: usize, old_lines: usize, new_lines: usize) {
        if self.entries.is_empty() {
            return;
        }
        if start_line + old_lines > self.entries.len() || old_lines == 0 || new_lines == 0 {
            self.reset();
            return;
        }
        if let Some(fresh) = &mut self.fresh
            && start_line < *fresh
        {
            *fresh = (*fresh + new_lines)
                .saturating_sub(old_lines)
                .max(start_line);
        }
        let state = self.entries[start_line].state.take();
        self.entries.splice(
            start_line..start_line + old_lines,
            (0..new_lines).map(|_| Entry::default()),
        );
        self.entries[start_line].state = state;
        let last = start_line + new_lines - 1;
        self.dirty = Some(match self.dirty {
            None => (start_line, last),
            Some((from, to)) => {
                let to = if to >= start_line + old_lines {
                    to + new_lines - old_lines
                } else {
                    to
                };
                (from.min(start_line), to.max(last))
            }
        });
    }

    pub fn replace_all(&mut self, old: &Rope, new: &Rope) {
        if self.entries.is_empty() {
            return;
        }
        let a = String::from(old);
        let b = String::from(new);
        let (a, b) = (a.as_bytes(), b.as_bytes());
        let limit = a.len().min(b.len());
        let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        let suffix = a
            .iter()
            .rev()
            .zip(b.iter().rev())
            .take(limit - prefix)
            .take_while(|(x, y)| x == y)
            .count();
        let start = old.byte_to_line(prefix);
        let old_end = old.byte_to_line(a.len() - suffix);
        let new_end = new.byte_to_line(b.len() - suffix);
        self.edit(start, old_end - start + 1, new_end.max(start) - start + 1);
    }

    pub fn spans(&self, line: usize) -> &[Span] {
        if let Some(entry) = self.entries.get(line) {
            if self.fresh.is_some_and(|f| line >= f)
                && let Some(w) = &self.shown
                && line >= w.start
                && let Some(spans) = w.entries.get(line - w.start)
            {
                return spans;
            }
            return &entry.spans;
        }
        match &self.shown {
            Some(w) if line >= w.start => w
                .entries
                .get(line - w.start)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            _ => &[],
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        syn: &Syntaxes,
        rope: &Rope,
        syntax: &str,
        version: u64,
        visible: Range<usize>,
        budget: Option<Duration>,
    ) -> bool {
        let generation = syn.generation;
        self.default_color = syn.foreground();
        let full = rope.len_bytes() <= FULL_LIMIT;
        let lines = rope.len_lines();
        let stale = !matches!(&self.style, Some((s, g, f)) if s == syntax && *g == generation && *f == full)
            || (full && syntax != "Plain Text" && self.entries.len() != lines);
        if stale {
            self.style = Some((syntax.to_owned(), generation, full));
            self.buf.colors.clear();
            self.entries.clear();
            self.dirty = None;
            self.shown = None;
            self.building = None;
            self.fresh = None;
            if full && syntax != "Plain Text" {
                self.entries.resize_with(lines, Entry::default);
                self.dirty = Some((0, lines - 1));
                self.fresh = Some(0);
            }
        }
        if syntax == "Plain Text" {
            return false;
        }
        let styler = syn.styler();
        let deadline = budget.map(|b| Instant::now() + b);
        if full {
            let mut busy = false;
            if self.fresh.is_some_and(|f| visible.end > f + 1) {
                busy = self.process_window(syn, rope, syntax, &styler, version, visible, deadline);
            }
            busy |= self.process_full(syn, rope, syntax, &styler, deadline);
            if self.fresh.is_none() {
                self.shown = None;
                self.building = None;
            }
            busy
        } else {
            self.process_window(syn, rope, syntax, &styler, version, visible, deadline)
        }
    }

    fn process_full(
        &mut self,
        syn: &Syntaxes,
        rope: &Rope,
        syntax: &str,
        styler: &Styler<'_>,
        deadline: Option<Instant>,
    ) -> bool {
        let Some((from, mut to)) = self.dirty else {
            return false;
        };
        let n = self.entries.len();
        let mut i = from.min(n - 1);
        while i > 0 && self.entries[i].state.is_none() {
            i -= 1;
        }
        let first = i;
        let mut state = match self.entries[i].state.as_deref() {
            Some(state) => state.clone(),
            None => fresh_state(syn.syntax(syntax)),
        };
        loop {
            if self.fresh.is_some_and(|f| first <= f && i > f) {
                self.fresh = Some(i);
            }
            if i >= n {
                self.dirty = None;
                self.fresh = None;
                return false;
            }
            let checkpoint = self.entries[i].state.is_some() || i % CHECKPOINT == 0;
            if checkpoint {
                if i > to
                    && self.fresh.is_none()
                    && self.entries[i].state.as_deref() == Some(&state)
                {
                    self.dirty = None;
                    return false;
                }
                self.entries[i].state = Some(Box::new(state.clone()));
            }
            if i > first + CHECKPOINT && deadline.is_some_and(|d| Instant::now() > d) {
                if !checkpoint {
                    self.entries[i].state = Some(Box::new(state.clone()));
                }
                to = to.max(i);
                self.dirty = Some((i, to));
                return true;
            }
            self.entries[i].spans = syn.highlight_line(rope, i, &mut state, styler, &mut self.buf);
            i += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn process_window(
        &mut self,
        syn: &Syntaxes,
        rope: &Rope,
        syntax: &str,
        styler: &Styler<'_>,
        version: u64,
        visible: Range<usize>,
        deadline: Option<Instant>,
    ) -> bool {
        let lines = rope.len_lines();
        let want =
            visible.start.saturating_sub(WINDOW_SLACK)..(visible.end + WINDOW_SLACK).min(lines);
        let covers = |start: usize, end: usize| start <= want.start && end >= want.end;
        if let Some(w) = &self.shown
            && w.version == version
            && covers(w.start, w.start + w.entries.len())
        {
            self.building = None;
            return false;
        }
        let reusable = self
            .building
            .as_ref()
            .is_some_and(|b| b.version == version && covers(b.start, b.end));
        if !reusable {
            let name = if syntax == "PHP" {
                "PHP Source"
            } else {
                syntax
            };
            self.building = Some(Builder {
                version,
                start: visible.start.saturating_sub(WINDOW_WARMUP),
                end: (visible.end + WINDOW_MARGIN).min(lines),
                state: fresh_state(syn.syntax(name)),
                entries: Vec::new(),
            });
        }
        let Some(b) = &mut self.building else {
            return false;
        };
        let mut done = 0;
        loop {
            let line = b.start + b.entries.len();
            if line >= b.end {
                break;
            }
            if done > CHECKPOINT && deadline.is_some_and(|d| Instant::now() > d) {
                return true;
            }
            b.entries
                .push(syn.highlight_line(rope, line, &mut b.state, styler, &mut self.buf));
            done += 1;
        }
        let b = self.building.take().unwrap();
        self.shown = Some(Window {
            version: b.version,
            start: b.start,
            entries: b.entries,
        });
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(h: &mut Highlighter, syn: &Syntaxes, rope: &Rope, syntax: &str) {
        h.process(syn, rope, syntax, 0, 0..50, None);
    }

    fn all(h: &Highlighter, rope: &Rope) -> Vec<Vec<Span>> {
        (0..rope.len_lines()).map(|l| h.spans(l).to_vec()).collect()
    }

    fn reference(syn: &Syntaxes, rope: &Rope, syntax: &str) -> Vec<Vec<Span>> {
        let mut h = Highlighter::default();
        run(&mut h, syn, rope, syntax);
        all(&h, rope)
    }

    #[test]
    fn schemes_and_own_colors_change_spans() {
        let mut syn = Syntaxes::new();
        let rope = Rope::from_str("<?php\n// note\n$a = 'text';\n");
        let base = reference(&syn, &rope, "PHP");
        syn.set_theme("Dracula", &BTreeMap::new());
        let dracula = reference(&syn, &rope, "PHP");
        assert_ne!(base, dracula);
        let mut colors = BTreeMap::new();
        colors.insert("comment".to_owned(), [1, 2, 3]);
        colors.insert("string".to_owned(), [4, 5, 6]);
        colors.insert(String::new(), [7, 8, 9]);
        syn.set_theme("Dracula", &colors);
        let mut h = Highlighter::default();
        run(&mut h, &syn, &rope, "PHP");
        assert!(
            h.spans(1)
                .iter()
                .all(|s| s.color == Color32::from_rgb(1, 2, 3))
        );
        assert!(
            h.spans(2)
                .iter()
                .any(|s| s.color == Color32::from_rgb(4, 5, 6))
        );
        assert_eq!(h.default_color, Color32::from_rgb(7, 8, 9));
        assert!(theme_names().contains(&DEFAULT_DARK) && theme_names().contains(&DEFAULT_LIGHT));
        let plain = |name: &str| syn.detect(Some(Path::new(name)), "<?php");
        assert_eq!(plain("/var/log/app.log"), "Plain Text");
        assert_eq!(plain("notes.TXT"), "Plain Text");
        assert_eq!(plain("index.php"), "PHP");
    }

    #[test]
    fn required_languages_present() {
        let syn = Syntaxes::new();
        for (file, expected) in [
            ("a.php", "PHP"),
            ("a.html", "HTML"),
            ("a.js", "JavaScript (Babel)"),
            ("a.twig", "HTML (Twig)"),
            ("a.css", "CSS"),
            ("a.py", "Python"),
            ("a.rs", "Rust"),
            ("a.ts", "TypeScript"),
            ("a.json", "JSON"),
            ("a.scss", "SCSS"),
            ("a.sql", "SQL"),
            ("a.toml", "TOML"),
            ("a.yml", "YAML"),
            ("a.xml", "XML"),
            ("a.md", "Markdown"),
        ] {
            assert_eq!(syn.detect(Some(Path::new(file)), ""), expected, "{file}");
        }
        assert_eq!(syn.detect(None, "#!/usr/bin/env python3"), "Python");
        assert!(syn.set.find_syntax_by_name("PHP Source").is_some());
    }

    #[test]
    fn spans_cover_each_line() {
        let syn = Syntaxes::new();
        let rope = Rope::from_str(
            "<?php\n$a = 'привет';\nfunction f() { return 1; }\n?>\n<div class=\"x\">ok</div>",
        );
        let lines = reference(&syn, &rope, "PHP");
        assert_eq!(lines.len(), 5);
        for (i, spans) in lines.iter().enumerate() {
            let total: usize = spans.iter().map(|s| s.len as usize).sum();
            assert_eq!(total, rope.line(i).len_bytes());
        }
        assert!(lines[1].len() > 2);
    }

    fn find(doc: &crate::text::document::Document, needle: &str) -> usize {
        let text = doc.rope.to_string();
        doc.rope.byte_to_char(text.find(needle).unwrap())
    }

    #[test]
    fn far_visible_lines_are_colored_before_the_full_pass() {
        let syn = Syntaxes::new();
        let block = "<?php\n$a = ['x' => 1]; // c\nfunction f($b) { return \"s$b\"; }\n?>\n<div class=\"a\"><?= $a ?></div>\n";
        let rope = Rope::from_str(&block.repeat(2000));
        let lines = rope.len_lines();
        let visible = lines - 40..lines - 1;
        let mut h = Highlighter::default();
        let mut frames = 0;
        while h.process(&syn, &rope, "PHP", 0, visible.clone(), Some(FRAME_BUDGET)) {
            frames += 1;
            if visible
                .clone()
                .all(|l| rope.line(l).len_chars() <= 1 || !h.spans(l).is_empty())
            {
                break;
            }
        }
        assert!(h.fresh.is_some(), "full pass finished first");
        assert!(frames < 40, "{frames}");
        while h.process(&syn, &rope, "PHP", 0, visible.clone(), Some(FRAME_BUDGET)) {}
        assert!(h.fresh.is_none());
        assert_eq!(all(&h, &rope), reference(&syn, &rope, "PHP"));
    }

    #[test]
    fn edits_match_full_rehighlight() {
        let syn = Syntaxes::new();
        let mut base = String::new();
        for i in 0..200 {
            base.push_str(&format!("fn f{i}() -> u32 {{ let s = \"v{i}\"; {i} }}\n"));
        }
        let mut doc = crate::text::document::Document::from_text(&base);
        run(&mut doc.hl, &syn, &doc.rope, "Rust");
        type Edit = Box<dyn Fn(&mut crate::text::document::Document)>;
        let edits: Vec<Edit> = vec![
            Box::new(|d| {
                let at = find(d, "fn f100()");
                d.replace(at..at, "/* ", crate::text::document::EditKind::Other)
            }),
            Box::new(|d| {
                let at = find(d, "fn f150()");
                d.replace(at..at, "*/ ", crate::text::document::EditKind::Other)
            }),
            Box::new(|d| {
                let at = find(d, "fn f20()");
                let end = find(d, "fn f23()");
                d.replace(at..end, "", crate::text::document::EditKind::Other)
            }),
            Box::new(|d| {
                let at = find(d, "fn f60()");
                d.replace(
                    at..at,
                    "\n\n// note\n",
                    crate::text::document::EditKind::Other,
                )
            }),
            Box::new(|d| d.undo()),
            Box::new(|d| d.undo()),
            Box::new(|d| d.redo()),
            Box::new(|d| {
                let end = d.len();
                d.replace(end..end, "// tail", crate::text::document::EditKind::Other)
            }),
            Box::new(|d| {
                let end = d.len();
                d.replace(end / 2..end, "", crate::text::document::EditKind::Other)
            }),
            Box::new(|d| {
                let end = d.len();
                d.replace(0..end, "", crate::text::document::EditKind::Other)
            }),
            Box::new(|d| d.replace(0..0, "let x = 1;", crate::text::document::EditKind::Other)),
        ];
        for (step, edit) in edits.iter().enumerate() {
            edit(&mut doc);
            run(&mut doc.hl, &syn, &doc.rope, "Rust");
            assert_eq!(
                all(&doc.hl, &doc.rope),
                reference(&syn, &doc.rope, "Rust"),
                "step {step}"
            );
        }
    }

    #[test]
    fn budgeted_passes_converge_with_edits_in_between() {
        let syn = Syntaxes::new();
        let mut text = String::from("<?php\n");
        for i in 0..300 {
            text.push_str(&format!("/* c{i} */ $a{i} = ['k' => \"v{i}\"];\n"));
        }
        let mut doc = crate::text::document::Document::from_text(&text);
        let mut passes = 0;
        while doc
            .hl
            .process(&syn, &doc.rope, "PHP", 0, 0..50, Some(Duration::ZERO))
        {
            passes += 1;
            if passes == 3 {
                doc.replace(8..8, "x\ny", crate::text::document::EditKind::Other);
            }
            assert!(passes < 1000);
        }
        assert!(passes > 5);
        assert_eq!(all(&doc.hl, &doc.rope), reference(&syn, &doc.rope, "PHP"));
    }

    #[test]
    fn window_mode_highlights_only_near_viewport() {
        let syn = Syntaxes::new();
        let mut text = String::new();
        let mut i = 0;
        while text.len() <= FULL_LIMIT {
            text.push_str(&format!(
                "INSERT INTO t (id, name) VALUES ({i}, 'row {i}');\n"
            ));
            i += 1;
        }
        let rope = Rope::from_str(&text);
        let mut h = Highlighter::default();
        h.process(&syn, &rope, "SQL", 1, 20_000..20_050, None);
        assert!(h.spans(20_010).len() > 3);
        assert!(h.spans(100).is_empty());
        assert!(h.entries.is_empty());
        assert!(!h.process(&syn, &rope, "SQL", 1, 20_020..20_070, None));
        assert!(h.shown.as_ref().unwrap().start == 20_000 - WINDOW_WARMUP);
        h.process(&syn, &rope, "SQL", 2, 0..50, None);
        assert!(h.spans(10).len() > 3);
    }

    #[test]
    #[ignore]
    fn perf_large_file() {
        let syn = Syntaxes::new();
        let mut text = String::from("<?php\n");
        let mut i = 0;
        while text.len() < 1024 * 1024 {
            text.push_str(&format!(
                "function handler{i}(array $items, int $limit = 20): array {{\n    $result = [];\n    foreach ($items as $key => $item) {{\n        if ($key > $limit) {{ break; }}\n        $result[] = htmlspecialchars($item['NAME']) . ' #{i}';\n    }}\n    return $result;\n}}\n\n"
            ));
            i += 1;
        }
        let mut doc = crate::text::document::Document::from_text(&text);
        let t = Instant::now();
        run(&mut doc.hl, &syn, &doc.rope, "PHP");
        let full = t.elapsed();
        let middle = doc.len() / 2;
        let t = Instant::now();
        doc.replace(
            middle..middle,
            "$x = 1; ",
            crate::text::document::EditKind::Other,
        );
        run(&mut doc.hl, &syn, &doc.rope, "PHP");
        let edit = t.elapsed();
        println!("lines={} full={full:?} edit={edit:?}", doc.line_count());
    }

    #[test]
    fn random_edits_undo_redo_never_panic_and_stay_consistent() {
        let syn = Syntaxes::new();
        let mut seed = 0x2545F4914F6CDD1Du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        let pieces = [
            "x",
            "\n",
            "<?php\n$a = 1;\n",
            "/* ",
            " */",
            "'str",
            "\n\n\n",
            "function f() {\n\treturn 1;\n}\n",
            "привет",
            "<div class=\"a\">\n</div>",
            "?>\n",
            "\t",
        ];
        for round in 0..40 {
            let mut doc = crate::text::document::Document::from_text("<?php\necho 1;\n");
            doc.syntax = "PHP".into();
            for step in 0..120 {
                match next(10) {
                    0..=3 => {
                        let at = next(doc.len() + 1);
                        doc.move_to(at, false);
                        doc.insert_text(pieces[next(pieces.len())]);
                    }
                    4 => {
                        let a = next(doc.len() + 1);
                        let b = next(doc.len() + 1);
                        doc.move_to(a, false);
                        doc.move_to(b, true);
                        doc.insert_text(pieces[next(pieces.len())]);
                    }
                    5 => doc.backspace(next(2) == 0),
                    6 => doc.delete(next(2) == 0),
                    7 | 8 => doc.undo(),
                    _ => doc.redo(),
                }
                assert!(
                    doc.sel.0 <= doc.len() && doc.sel.1 <= doc.len(),
                    "{round}/{step}"
                );
                let budget = (next(3) == 0).then_some(Duration::ZERO);
                if next(4) != 0 {
                    doc.hl
                        .process(&syn, &doc.rope, "PHP", doc.version, 0..50, budget);
                }
            }
            run(&mut doc.hl, &syn, &doc.rope, "PHP");
            assert_eq!(
                all(&doc.hl, &doc.rope),
                reference(&syn, &doc.rope, "PHP"),
                "round {round}"
            );
        }
    }
}

#[cfg(test)]
mod print_tests {
    #[test]
    fn print_page_is_light_and_escaped() {
        let syn = super::Syntaxes::new();
        let html = syn.print_html("<?php echo '<b>'; ?>", "PHP", "a<b>.php");
        assert!(html.contains("window.print()"));
        assert!(html.contains("<title>a&lt;b&gt;.php</title>"));
        assert!(html.contains("&lt;b&gt;"));
        assert!(html.contains("background-color:#ffffff"));
    }
}
