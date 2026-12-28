use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::text::document::{Document, EditKind, indent_unit};

static SMART: AtomicBool = AtomicBool::new(true);
static PAIRS: AtomicBool = AtomicBool::new(false);

pub fn set_behavior(smart: bool, pairs: bool) {
    SMART.store(smart, Ordering::Relaxed);
    PAIRS.store(pairs, Ordering::Relaxed);
}

fn partner(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' | '\'' | '`' => Some(open),
        _ => None,
    }
}

pub(crate) fn closes_only(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && text
            .chars()
            .all(|c| "}])>;,".contains(c) || c.is_whitespace())
}

pub(crate) fn block_word(text: &str) -> &str {
    let mut text = text.trim();
    for prefix in ["<?php", "<?=", "<?", "{%-", "{%", "<%"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim_start();
            break;
        }
    }
    let end = text
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(text.len());
    &text[..end]
}

pub(crate) fn ends_block(text: &str) -> bool {
    let trimmed = text.trim();
    let word = block_word(trimmed);
    let alone = trimmed.split_once(word).is_some_and(|(_, rest)| {
        rest.trim_start().is_empty() || rest.trim_start().starts_with([';', '|', '<', '&', ')'])
    });
    closes_only(trimmed)
        || trimmed.starts_with("</")
        || matches!(word, "end" | "fi" | "done" | "esac") && alone
        || matches!(
            word,
            "endif"
                | "endforeach"
                | "endfor"
                | "endwhile"
                | "endswitch"
                | "enddeclare"
                | "endblock"
                | "endmacro"
                | "endembed"
                | "endapply"
                | "endwith"
                | "endfilter"
                | "endspaceless"
                | "endautoescape"
        )
}

fn dedent(indent: &str) -> String {
    let unit = indent_unit();
    if let Some(rest) = indent.strip_suffix(unit.as_str()) {
        return rest.to_owned();
    }
    if let Some(rest) = indent.strip_suffix('\t') {
        return rest.to_owned();
    }
    let spaces = indent.len() - indent.trim_end_matches(' ').len();
    indent[..indent.len() - spaces.min(unit.chars().count().max(1))].to_owned()
}

fn middle_word(body: &str) -> bool {
    matches!(
        block_word(body),
        "else" | "elseif" | "elif" | "except" | "finally"
    ) && (body.ends_with(':')
        || body.ends_with("%}")
        || body.ends_with("?>")
        || body.ends_with('{'))
}

const VOID: [&str; 15] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr", "!doctype",
];

fn open_tag(body: &str) -> Option<&str> {
    if !body.ends_with('>') || body.ends_with("/>") || body.ends_with("?>") || body.ends_with("%>")
    {
        return None;
    }
    let at = body.rfind('<')?;
    let rest = &body[at + 1..];
    let end = rest
        .find(|c: char| !c.is_alphanumeric() && c != '-' && c != ':' && c != '!')
        .unwrap_or(rest.len());
    let name = &rest[..end];
    let first = name.chars().next()?;
    if !first.is_alphabetic() && first != '!' || VOID.contains(&name.to_lowercase().as_str()) {
        return None;
    }
    Some(name)
}

fn opens_block(body: &str) -> bool {
    let body = body.trim_end();
    if body.ends_with(['{', '[', '(']) {
        return true;
    }
    let code = body.strip_suffix("?>").map_or(body, str::trim_end);
    if code.ends_with(':') && !code.ends_with("::") {
        return true;
    }
    if body.starts_with("{%") && body.ends_with("%}") {
        return matches!(
            block_word(body),
            "if" | "for"
                | "block"
                | "macro"
                | "embed"
                | "apply"
                | "with"
                | "filter"
                | "spaceless"
                | "autoescape"
                | "else"
                | "elseif"
        );
    }
    open_tag(body).is_some_and(|name| !body.contains(&format!("</{name}")))
}

fn closes_pair(body: &str, rest: &str) -> bool {
    match body.chars().last() {
        Some('{') => rest.starts_with('}'),
        Some('[') => rest.starts_with(']'),
        Some('(') => rest.starts_with(')'),
        _ => open_tag(body).is_some_and(|name| rest.starts_with(&format!("</{name}"))),
    }
}

impl Document {
    fn lead_of(&self, line: usize) -> String {
        self.rope
            .line(line)
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect()
    }

    fn closer_indent(&self, line: usize, body: &str) -> Option<(String, bool)> {
        let lead = self.lead_of(line);
        if body.starts_with(['}', ']', ')']) {
            let at = self.rope.line_to_char(line) + lead.chars().count();
            if let [_, Some(open)] = self.bracket_pair(at) {
                return Some((self.lead_of(self.rope.char_to_line(open)), true));
            }
        }
        if !ends_block(body) && !middle_word(body) {
            return None;
        }
        let above = (line.saturating_sub(200)..line)
            .rev()
            .find(|l| self.rope.line(*l).chars().any(|c| !c.is_whitespace()))?;
        let prev = self.lead_of(above);
        let text = self.rope.line(above).to_string();
        let indent = if opens_block(text.trim()) {
            prev
        } else {
            dedent(&prev)
        };
        Some((indent, false))
    }

    fn break_at(&self, start: usize, end: usize) -> (Range<usize>, String, String) {
        let line = self.rope.char_to_line(start);
        let line_start = self.rope.line_to_char(line);
        let before: String = self.rope.slice(line_start..start).chars().collect();
        let lead: String = before
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let body = before[lead.len()..].trim_end();
        if body.is_empty() || !SMART.load(Ordering::Relaxed) {
            return (start..end, format!("\n{lead}"), String::new());
        }
        let indent = match self.closer_indent(line, body) {
            Some((indent, exact)) if exact || indent.len() < lead.len() => indent,
            _ => lead.clone(),
        };
        let line_end = line_start + self.line_len(line);
        let after: String = self.rope.slice(end..line_end).chars().collect();
        let rest = after.trim_start();
        let mut head = format!("{indent}{body}\n");
        if !opens_block(body) {
            head.push_str(&indent);
            return (line_start..end, head, String::new());
        }
        head.push_str(&indent);
        head.push_str(&indent_unit());
        let skip = after.chars().count() - rest.chars().count();
        if closes_pair(body, rest) {
            (line_start..end + skip, head, format!("\n{indent}"))
        } else {
            (line_start..end + skip, head, String::new())
        }
    }

    pub fn newline(&mut self) {
        if self.multi() {
            self.edit_each(EditKind::Other, |doc, c| {
                let (range, head, _) = doc.break_at(c.0.min(c.1), c.0.max(c.1));
                (range, head)
            });
            return;
        }
        let range = self.selection();
        let (range, head, tail) = self.break_at(range.start, range.end);
        let caret = range.start + head.chars().count();
        self.replace(range, &format!("{head}{tail}"), EditKind::Other);
        self.move_to(caret, false);
    }

    pub fn type_paired(&mut self, ch: char) -> bool {
        if !PAIRS.load(Ordering::Relaxed) || self.multi() {
            return false;
        }
        let range = self.selection();
        let len = self.rope.len_chars();
        let next = (range.end < len).then(|| self.rope.char(range.end));
        let prev = (range.start > 0).then(|| self.rope.char(range.start - 1));
        let quote = matches!(ch, '"' | '\'' | '`');
        if range.is_empty() && next == Some(ch) && (quote || matches!(ch, ')' | ']' | '}')) {
            self.move_to(range.end + 1, false);
            return true;
        }
        let Some(close) = partner(ch) else {
            return false;
        };
        if !range.is_empty() {
            let inner: String = self.rope.slice(range.clone()).chars().collect();
            self.replace(
                range.clone(),
                &format!("{ch}{inner}{close}"),
                EditKind::Other,
            );
            self.move_to(range.start + 1, false);
            self.move_to(range.end + 1, true);
            return true;
        }
        let free_after = next
            .is_none_or(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';' | '>'));
        let free_before =
            !quote || prev.is_none_or(|c| !c.is_alphanumeric() && c != ch && c != '\\');
        if !free_after || !free_before {
            return false;
        }
        self.replace(range.clone(), &format!("{ch}{close}"), EditKind::Insert);
        self.move_to(range.start + 1, false);
        true
    }

    pub fn backspace_pair(&mut self) -> bool {
        if !PAIRS.load(Ordering::Relaxed) || self.multi() || self.has_selection() {
            return false;
        }
        let at = self.sel.1;
        if at == 0 || at >= self.rope.len_chars() {
            return false;
        }
        let (prev, next) = (self.rope.char(at - 1), self.rope.char(at));
        if partner(prev) != Some(next) {
            return false;
        }
        self.replace(at - 1..at + 1, "", EditKind::Other);
        self.move_to(at - 1, false);
        true
    }

    pub fn align_closer(&mut self) {
        if !SMART.load(Ordering::Relaxed) || self.multi() || self.has_selection() {
            return;
        }
        let head = self.sel.1;
        let line = self.rope.char_to_line(head);
        let line_start = self.rope.line_to_char(line);
        let before: String = self.rope.slice(line_start..head).chars().collect();
        let lead = self.lead_of(line);
        if before.len() <= lead.len() || !before.starts_with(&lead) {
            return;
        }
        let body = &before[lead.len()..];
        let Some((indent, exact)) = self.closer_indent(line, body) else {
            return;
        };
        if indent == lead || !exact && indent.len() > lead.len() {
            return;
        }
        let shift = lead.chars().count();
        self.replace(line_start..line_start + shift, &indent, EditKind::Insert);
        self.move_to(head - shift + indent.chars().count(), false);
    }
}

fn columns(lead: &str) -> usize {
    let tab = crate::theme::TAB.load(Ordering::Relaxed).max(1) as usize;
    lead.bytes().fold(0, |col, c| {
        if c == b'\t' {
            (col / tab + 1) * tab
        } else {
            col + 1
        }
    })
}

impl Document {
    fn tab_neighbor(&self, lines: impl Iterator<Item = usize>) -> Option<(usize, String)> {
        for line in lines.take(100) {
            if self.line_len(line) > 4000 {
                break;
            }
            let text = self.rope.line(line).to_string();
            if !text.trim().is_empty() {
                return Some((line, text));
            }
        }
        None
    }

    fn tab_target(&self, line: usize, body: &str) -> Option<String> {
        let below = || {
            self.tab_neighbor(line + 1..self.line_count())
                .map(|(n, _)| self.lead_of(n))
        };
        let Some((above, text)) = self.tab_neighbor((0..line).rev()) else {
            return below();
        };
        let mut base = self.lead_of(above);
        let deeper = opens_block(text.trim());
        let closing = ends_block(body) || middle_word(body);
        if closing
            && body.starts_with(['}', ']', ')'])
            && let Some((aligned, true)) = self.closer_indent(line, body)
        {
            return Some(aligned);
        }
        if closing == deeper {
            return Some(base);
        }
        if deeper
            && let Some(next) = below()
            && columns(&next) > columns(&base)
        {
            return Some(next);
        }
        let width = columns(&base);
        for n in (above.saturating_sub(100)..above).rev() {
            if self.line_len(n) > 4000 {
                break;
            }
            let parent = self.lead_of(n);
            if parent.len() == self.line_len(n) || columns(&parent) >= width {
                continue;
            }
            if closing {
                return Some(parent);
            }
            if let Some(step) = base.strip_prefix(&parent)
                && columns(step) <= 8
                && opens_block(self.rope.line(n).to_string().trim())
            {
                return Some(format!("{base}{step}"));
            }
            break;
        }
        if closing {
            return Some(dedent(&base));
        }
        if !base.is_empty() && base.len() <= 4 && base.bytes().all(|c| c == b' ') {
            return Some(base.repeat(2));
        }
        if base.ends_with('\t') {
            base.push('\t');
        } else {
            base.push_str(&indent_unit());
        }
        Some(base)
    }

    pub fn tab(&mut self) {
        if !SMART.load(Ordering::Relaxed) || self.has_selection() || self.multi() {
            return self.indent();
        }
        let head = self.sel.1;
        let line = self.rope.char_to_line(head);
        let start = self.rope.line_to_char(line);
        if self.line_len(line) > 4000 || head - start > 4000 {
            return self.indent();
        }
        let lead = self.lead_of(line);
        if head - start > lead.len() {
            return self.indent();
        }
        let text = self.rope.line(line).to_string();
        let body = text.trim();
        if let Some(target) = self.tab_target(line, body)
            && target != lead
            && (columns(&target) >= columns(&lead)
                || ends_block(body)
                || middle_word(body)
                || !lead.starts_with(&target))
        {
            self.replace(start..start + lead.len(), &target, EditKind::Other);
        } else if head < start + lead.len() {
            self.move_to(start + lead.len(), false);
        } else {
            self.indent();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(text: &str, expected: &str) {
        let at = text.chars().position(|c| c == '|').unwrap();
        let before = text.replace('|', "");
        let mut doc = Document::from_text(&before);
        doc.move_to(at, false);
        doc.tab();
        assert_eq!(doc.text(), expected.replace('|', ""));
        assert_eq!(doc.sel.1, expected.chars().position(|c| c == '|').unwrap());
        if doc.text() != before {
            doc.undo();
            assert_eq!(doc.text(), before);
        }
    }

    #[test]
    fn tab_preserves_local_prefix_and_nesting() {
        tab("   <section>\n |x", "   <section>\n      |x");
        tab("   a\n\t|b", "   a\n   |b");
        tab("    a\n\t|x", "    a\n    |x");
        tab(
            "   <section>\n      <div>\n |x",
            "   <section>\n      <div>\n         |x",
        );
        tab(
            "{% if a %}\n   {% for i in a %}\n|",
            "{% if a %}\n   {% for i in a %}\n      |",
        );
        tab("if x:\n|\n  body", "if x:\n  |\n  body");
        tab("\t\t  abc\n \n |деф", "\t\t  abc\n \n\t\t  |деф");
        tab("    a\n|    b", "    a\n    |b");
        tab("  x\n  a|b", "  x\n  a\t|b");
        tab("  x\n  |b", "  x\n  \t|b");
    }

    #[test]
    fn tab_aligns_closers_and_keeps_selection_behavior() {
        tab(
            "  {% for i in a %}\n       x\n|{% endfor %}",
            "  {% for i in a %}\n       x\n  |{% endfor %}",
        );
        tab(
            "    if (a) {\n      x\n        |}",
            "    if (a) {\n      x\n    |}",
        );
        tab("\t<div>\n|</div>", "\t<div>\n\t|</div>");
        let mut doc = Document::from_text("     a\nb\nc");
        doc.move_to(7, false);
        doc.move_to(10, true);
        doc.tab();
        assert_eq!(doc.text(), "     a\n\tb\n\tc");
        doc.undo();
        doc.set_cursors(vec![(7, 7), (9, 9)], 1);
        doc.tab();
        assert_eq!(doc.text(), "     a\n\tb\n\tc");
    }
}
