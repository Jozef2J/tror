use ropey::Rope;
use serde_json::{Value, json};
use std::ops::Range;

pub(super) fn path_ok(path: &str, root: &str) -> bool {
    let safe = |s: &str| {
        s.starts_with('/')
            && !s.contains(['\\', '\0', '\n', '\r'])
            && !s.contains("//")
            && !s.split('/').any(|p| matches!(p, "." | ".."))
    };
    safe(path)
        && safe(root)
        && !path.ends_with('/')
        && path
            .strip_prefix(root.trim_end_matches('/'))
            .is_some_and(|s| s.starts_with('/'))
}

pub(super) fn uri(s: &str) -> String {
    let mut value = "file://".to_owned();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/.-_~".contains(&b) {
            value.push(b as char)
        } else {
            value.push_str(&format!("%{b:02X}"))
        }
    }
    value
}
pub(super) fn from_uri(value: &str, root: &str) -> Option<String> {
    let mut bytes = value.strip_prefix("file://")?.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let hex = |c: u8| (c as char).to_digit(16);
            (hex(bytes.next()?)? * 16 + hex(bytes.next()?)?) as u8
        } else {
            b
        });
    }
    let mut path = String::from_utf8(out).ok()?;
    if cfg!(windows)
        && root.as_bytes().get(2) == Some(&b':')
        && path.as_bytes().get(2) == Some(&b':')
        && root.get(1..2)?.eq_ignore_ascii_case(path.get(1..2)?)
    {
        path.replace_range(1..2, root.get(1..2)?);
    }
    path_ok(&path, root).then_some(path)
}

pub(super) fn position(text: &Rope, at: usize) -> Value {
    let at = at.min(text.len_chars());
    let line = text.char_to_line(at);
    let character = text.char_to_utf16_cu(at) - text.char_to_utf16_cu(text.line_to_char(line));
    json!({"line":line,"character":character})
}
fn offset(text: &Rope, p: &Value) -> Option<usize> {
    let line = usize::try_from(p["line"].as_u64()?).ok()?;
    let column = usize::try_from(p["character"].as_u64()?).ok()?;
    let start = text.try_line_to_char(line).ok()?;
    let units = text.char_to_utf16_cu(start).checked_add(column)?;
    let at = text.try_utf16_cu_to_char(units).ok()?;
    (text.char_to_utf16_cu(at) == units && text.char_to_line(at) == line).then_some(at)
}
pub(super) fn range(text: &Rope, v: &Value) -> Option<Range<usize>> {
    let start = offset(text, &v["start"])?;
    let end = offset(text, &v["end"])?;
    (start <= end).then_some(start..end)
}

#[derive(Clone, Debug)]
pub(super) struct Change {
    pub span: Range<usize>,
    pub insert: String,
    pub label: String,
    pub detail: String,
}
pub(super) fn word(text: &Rope, at: usize) -> Range<usize> {
    let mut a = at.min(text.len_chars());
    let mut b = a;
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    while a > 0 && ident(text.char(a - 1)) && at - a < 256 {
        a -= 1
    }
    while b < text.len_chars() && ident(text.char(b)) && b - at < 256 {
        b += 1
    }
    a..b
}
fn completion(text: &Rope, at: usize, item: &Value) -> Option<Change> {
    let label = item["label"].as_str()?;
    if item["insertTextFormat"] == 2
        || label.len() > 512
        || item["additionalTextEdits"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    {
        return None;
    }
    let edit = &item["textEdit"];
    let mut span = word(text, at);
    if !edit.is_null() {
        let p = edit.get("range").unwrap_or(&edit["replace"]);
        let r = range(text, p)?;
        if r.start > at || r.end < at || at - r.start > 512 || r.end - at > 512 {
            return None;
        }
        span = r.start..r.end.max(span.end)
    }
    let mut insert = edit["newText"]
        .as_str()
        .or_else(|| item["insertText"].as_str())
        .unwrap_or(label);
    if insert.len() > 1024 || insert.contains(['\n', '\r', '\0']) {
        return None;
    }
    if text.get_char(span.end) == Some('(') {
        insert = insert.trim_end_matches("()")
    }
    Some(Change {
        span,
        insert: insert.into(),
        label: format!(
            "{}{}",
            label,
            item["labelDetails"]["detail"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(80)
                .collect::<String>()
        ),
        detail: item["detail"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(240)
            .collect(),
    })
}

pub(super) fn choices(text: &Rope, at: usize, reply: &Value, fix: bool) -> Vec<Change> {
    let Some(list) = reply.as_array().or_else(|| reply["items"].as_array()) else {
        return Vec::new();
    };
    let span = word(text, at);
    let prefix = text.slice(span.start..at).to_string().to_lowercase();
    let target = text.slice(span.clone()).to_string().to_lowercase();
    let mut items = Vec::new();
    for v in list.iter().take(5000) {
        let Some(mut item) = completion(text, at, v) else {
            continue;
        };
        let name = item.label.trim_end_matches("()").to_lowercase();
        if fix {
            if target.is_empty()
                || name == target
                || !similar(&name, &target)
                || item.span.start != span.start
            {
                continue;
            }
            item.span = span.clone();
            if !item.insert.chars().all(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
        } else if !prefix.is_empty() && !name.contains(&prefix) {
            continue;
        }
        items.push((!name.starts_with(&prefix), name.len(), item));
    }
    items.sort_by_key(|x| (x.0, x.1));
    items.into_iter().take(80).map(|x| x.2).collect()
}
fn similar(a: &str, b: &str) -> bool {
    if a.len() > 128 || b.len() > 128 {
        return false;
    }
    let mut a = a.chars().peekable();
    let mut b = b.chars().peekable();
    while a.peek().is_some() && a.peek() == b.peek() {
        a.next();
        b.next();
    }
    a.clone().skip(1).eq(b.clone()) || a.clone().eq(b.clone().skip(1)) || a.skip(1).eq(b.skip(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf16_positions_and_paths() {
        let r = Rope::from_str("ю\n😃аб");
        assert_eq!(position(&r, 4), json!({"line":1,"character":3}));
        assert_eq!(offset(&r, &position(&r, 4)), Some(4));
        assert_eq!(offset(&r, &json!({"line":1,"character":1})), None);
        let path = "/www/тест и #.php";
        assert_eq!(from_uri(&uri(path), "/www").as_deref(), Some(path));
        for s in [
            "file:///www/%2E%2e/key",
            "file:///www2/a",
            "file://host/www/a",
            "file:///www//a",
            "file:///www/a%00",
        ] {
            assert!(from_uri(s, "/www").is_none());
        }
    }
    #[test]
    fn complete_replaces_method_without_duplicate_parentheses() {
        let r = Rope::from_str("$a->activ()");
        let v = json!({"items":[{"label":"active","insertText":"active()"},{"label":"activate"},{"label":"active","insertTextFormat":2}]});
        let list = choices(&r, 4, &v, true);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].span, 4..9);
        assert_eq!(list[0].insert, "active");
        assert!(
            choices(
                &r,
                8,
                &json!([{"label":"abc","textEdit":{"range":null}}]),
                false
            )
            .is_empty()
        );
    }
}
