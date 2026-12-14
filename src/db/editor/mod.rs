mod panel;
mod stop;
pub(super) use bind::{Values, validate};
pub(super) use stop::{Execution, Stop};
mod bind;
use super::DbKind;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq)]
enum Token {
    Space,
    Note,
    Quoted,
    Word,
    Param,
    Other,
}

fn ident(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn dollar(text: &str) -> Option<usize> {
    let tag = text.strip_prefix('$')?.split_once('$')?.0;
    if tag.starts_with(|c: char| c.is_ascii_digit()) || !tag.chars().all(ident) {
        return None;
    }
    let marker = &text[..tag.len() + 2];
    Some(
        text[marker.len()..]
            .find(marker)
            .map_or(text.len(), |n| n + 2 * marker.len()),
    )
}

fn comment(text: &str, nested: bool) -> usize {
    let mut depth = 1;
    let mut pos = 2;
    let bytes = text.as_bytes();
    while pos + 1 < bytes.len() {
        match &bytes[pos..pos + 2] {
            b"/*" if nested => depth += 1,
            b"*/" => depth -= 1,
            _ => {
                pos += 1;
                continue;
            }
        }
        pos += 2;
        if depth == 0 {
            return pos;
        }
    }
    text.len()
}

fn quoted(text: &str, start: usize, end: char, escapes: bool) -> usize {
    let mut chars = text[start..].char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch == '\\' && escapes {
            chars.next();
        } else if ch == end {
            if end != ']' && chars.peek().is_some_and(|(_, c)| *c == end) {
                chars.next();
            } else {
                return start + i + ch.len_utf8();
            }
        }
    }
    text.len()
}

fn tokens(kind: DbKind, mut sql: &str) -> impl Iterator<Item = (Token, &str)> {
    use DbKind::*;
    use Token::*;
    std::iter::from_fn(move || {
        let first = sql.chars().next()?;
        let tail = &sql[first.len_utf8()..];
        let (ty, len) = match first {
            c if c.is_whitespace() => (
                Space,
                sql.find(|v: char| !v.is_whitespace()).unwrap_or(sql.len()),
            ),
            '-' if tail.starts_with('-')
                && (kind != MySql || tail[1..].chars().next().is_none_or(char::is_whitespace)) =>
            {
                (Note, sql.find(['\r', '\n']).unwrap_or(sql.len()))
            }
            '#' if kind == MySql => (Note, sql.find(['\r', '\n']).unwrap_or(sql.len())),
            '/' if tail.starts_with('*') => (Note, comment(sql, kind == Postgres)),
            '[' if kind == Sqlite => (Quoted, quoted(sql, 1, ']', false)),
            '`' if kind != Postgres => (Quoted, quoted(sql, 1, first, false)),
            '\'' | '"' => (Quoted, quoted(sql, 1, first, kind == MySql)),
            'e' | 'E' if kind == Postgres && tail.starts_with('\'') => {
                (Quoted, quoted(sql, 2, '\'', true))
            }
            '$' if kind == Postgres => dollar(sql).map_or((Other, 1), |n| (Quoted, n)),
            ':' if tail.starts_with(':') => (Other, 2),
            ':' if tail.starts_with(|c: char| c == '_' || c.is_alphabetic()) => {
                (Param, 1 + tail.find(|c| !ident(c)).unwrap_or(tail.len()))
            }
            c if ident(c) => (
                Word,
                sql.find(|v| !ident(v) && v != '$').unwrap_or(sql.len()),
            ),
            _ => (Other, first.len_utf8()),
        };
        let (token, rest) = sql.split_at(len);
        sql = rest;
        Some((ty, token))
    })
}

pub(super) fn current(kind: DbKind, text: &str, cursor: usize) -> Option<&str> {
    let mut start = 0;
    let mut pos = 0;
    let mut code = false;
    let mut create = false;
    let mut last = None;
    for (ty, token) in tokens(kind, text) {
        if token == ";" {
            if code {
                last = Some(text[start..pos].trim());
                if cursor <= pos + 1 {
                    return last;
                }
            }
            start = pos + 1;
            code = false;
            create = false;
        } else if ty == Token::Note {
            if pos <= cursor && (cursor < pos + token.len() || cursor == text.len()) {
                return None;
            }
            last = None;
        } else if ty != Token::Space {
            if ty == Token::Word {
                match token.to_ascii_uppercase().as_str() {
                    "DELIMITER" if !code => return None,
                    "CREATE" => create = true,
                    "TRIGGER" | "PROCEDURE" | "FUNCTION" | "EVENT" if create => return None,
                    _ => {}
                }
            }
            code = true;
        }
        pos += token.len();
    }
    if code {
        Some(text[start..].trim())
    } else {
        last
    }
}

pub(super) fn risky(kind: DbKind, text: &str) -> bool {
    let mut depth = 0usize;
    let mut action = None;
    for (ty, token) in tokens(kind, text) {
        match token {
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            ";" => {
                if action == Some(true) {
                    return true;
                }
                action = None;
            }
            _ if depth == 0 && ty == Token::Word => match token.to_ascii_uppercase().as_str() {
                "UPDATE" | "DELETE" if action.is_none() => action = Some(true),
                "SELECT" | "INSERT" | "CREATE" | "REPLACE" | "WHERE" => action = Some(false),
                _ => {}
            },
            _ => {}
        }
    }
    action == Some(true)
}

pub(super) fn names(kind: DbKind, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (ty, token) in tokens(kind, text) {
        if ty == Token::Param && !out.iter().any(|s| s == &token[1..]) {
            out.push(token[1..].to_owned());
        }
    }
    out
}

pub(super) fn format_sql(kind: DbKind, sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut gap = "";
    let mut prev = "";
    let mut depth = 0usize;
    for (ty, token) in tokens(kind, sql) {
        if ty == Token::Space {
            gap = token;
            continue;
        }
        let upper = if ty == Token::Word && prev != "." {
            token.to_ascii_uppercase()
        } else {
            String::new()
        };
        let clause = matches!(
            upper.as_str(),
            "FROM"
                | "WHERE"
                | "GROUP"
                | "ORDER"
                | "HAVING"
                | "LIMIT"
                | "OFFSET"
                | "UNION"
                | "RETURNING"
                | "VALUES"
                | "SET"
                | "LEFT"
                | "RIGHT"
                | "INNER"
                | "FULL"
                | "CROSS"
        ) || (upper == "JOIN"
            && !matches!(
                prev.to_ascii_uppercase().as_str(),
                "LEFT" | "RIGHT" | "INNER" | "FULL" | "OUTER" | "CROSS"
            ));
        let keyword = clause
            || matches!(
                upper.as_str(),
                "SELECT"
                    | "AS"
                    | "BY"
                    | "JOIN"
                    | "ON"
                    | "INSERT"
                    | "INTO"
                    | "UPDATE"
                    | "DELETE"
                    | "AND"
                    | "OR"
                    | "NULL"
                    | "IS"
                    | "NOT"
                    | "WITH"
                    | "DISTINCT"
                    | "ASC"
                    | "DESC"
                    | "OUTER"
                    | "ALL"
                    | "IN"
                    | "BETWEEN"
                    | "LIKE"
            );
        if out.is_empty() {
            out.push_str(gap);
        } else if !gap.is_empty()
            && (gap.contains(['\r', '\n']) || (depth == 0 && clause) || prev == ";")
        {
            out.push('\n');
        } else if !gap.is_empty() {
            out.push(' ');
        }
        if token == "(" {
            depth += 1;
        }
        if token == ")" {
            depth = depth.saturating_sub(1);
        }
        out.push_str(if keyword { &upper } else { token });
        prev = token;
        gap = "";
    }
    out.push_str(gap);
    out
}

use super::Source;

const WORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "ORDER BY",
    "GROUP BY",
    "INSERT INTO",
    "UPDATE",
    "DELETE FROM",
    "LIMIT",
    "OFFSET",
    "LEFT JOIN",
    "INNER JOIN",
    "JOIN",
    "ON",
    "AS",
    "AND",
    "OR",
    "IS NULL",
    "ORDER",
    "GROUP",
    "BY",
    "DISTINCT",
    "UNION",
    "VALUES",
    "SET",
    "HAVING",
    "COUNT",
    "SUM",
    "RETURNING",
];

pub(super) struct Hints {
    range: std::ops::Range<usize>,
    prefix: String,
    table: Option<Source>,
    items: Vec<String>,
    identifiers: Vec<String>,
}

impl Hints {
    pub(super) fn new(
        kind: DbKind,
        sql: &str,
        at: usize,
        schema: &str,
        tables: &[String],
    ) -> Option<Self> {
        let before = sql.get(..at)?;
        let mut start = at;
        let mut end = at;
        let mut offset = 0;
        for (ty, token) in tokens(kind, sql) {
            let next = offset + token.len();
            if offset < at && at <= next {
                match ty {
                    Token::Note | Token::Quoted | Token::Param => return None,
                    Token::Word => {
                        start = offset;
                        end = next;
                    }
                    _ => {}
                }
                break;
            }
            offset = next;
        }
        let prefix = before.get(start..)?.to_lowercase();
        let fragment = current(kind, sql, at).unwrap_or(sql);
        let mut take = false;
        let mut table = None;
        for (ty, part) in tokens(kind, fragment) {
            if matches!(ty, Token::Space | Token::Note) {
                continue;
            }
            if take && matches!(ty, Token::Word | Token::Quoted) {
                let name = part.trim_matches(['"', '`', '[', ']']);
                if let Some(found) = tables.iter().find(|t| t.eq_ignore_ascii_case(name)) {
                    table = Some(Source {
                        schema: schema.to_owned(),
                        table: found.to_owned(),
                    });
                    break;
                }
            }
            take = matches!(
                part.to_ascii_uppercase().as_str(),
                "FROM" | "JOIN" | "UPDATE" | "INTO"
            ) || (take && (part.eq_ignore_ascii_case(schema) || part == "."));
        }
        let mut hints = Self {
            range: start..end,
            prefix,
            table,
            items: vec![],
            identifiers: vec![],
        };
        hints.extend(tables);
        for &word in WORDS {
            if word.to_lowercase().starts_with(&hints.prefix)
                && !hints.items.iter().any(|s| s.eq_ignore_ascii_case(word))
            {
                hints.items.push(word.to_owned());
            }
        }
        Some(hints)
    }

    fn extend(&mut self, items: &[String]) {
        let mut added = 0;
        for name in items {
            if name.to_lowercase().starts_with(&self.prefix) && !self.identifiers.contains(name) {
                self.identifiers.push(name.clone());
                self.items.insert(added, name.clone());
                added += 1;
                if added == 12 {
                    break;
                }
            }
        }
    }

    pub(super) fn columns(&mut self, source: Source, names: Vec<String>) {
        if self.table.as_ref() == Some(&source) {
            self.extend(&names);
            self.table = None;
        }
    }

    fn insert(&self, sql: &mut String, item: &str, kind: DbKind) -> usize {
        let quote = self.identifiers.iter().any(|s| s == item)
            && (!item.chars().all(ident)
                || item.starts_with(|c: char| c.is_ascii_digit())
                || WORDS.iter().any(|word| word.eq_ignore_ascii_case(item))
                || (kind == DbKind::Postgres && item.to_lowercase() != item));
        let replacement = if quote {
            kind.quote(item)
        } else {
            item.to_owned()
        };
        if sql.get(self.range.clone()).is_none() {
            return sql.chars().count();
        }
        sql.replace_range(self.range.clone(), &replacement);
        sql[..self.range.start + replacement.len()].chars().count()
    }
}
