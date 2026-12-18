use super::DbKind;
use super::engine::{Source, Table};

pub(super) fn json(table: &Table) -> String {
    let rows: Vec<serde_json::Value> = table
        .rows
        .iter()
        .map(|row| {
            serde_json::Value::Object(
                table
                    .columns
                    .iter()
                    .zip(row)
                    .map(|(name, cell)| {
                        let value = match cell {
                            Some(text) => serde_json::Value::String(text.clone()),
                            None => serde_json::Value::Null,
                        };
                        (name.clone(), value)
                    })
                    .collect(),
            )
        })
        .collect();
    serde_json::to_string_pretty(&rows).unwrap_or_default()
}

pub(super) fn inserts(table: &Table, kind: DbKind, name: &str) -> String {
    let columns: Vec<String> = table.columns.iter().map(|c| kind.quote(c)).collect();
    let mut out = String::new();
    for row in &table.rows {
        let values: Vec<String> = row.iter().map(|c| kind.literal(c.as_deref())).collect();
        out.push_str(&format!(
            "INSERT INTO {} ({}) VALUES ({});\n",
            kind.quote(name),
            columns.join(", "),
            values.join(", ")
        ));
    }
    out
}

pub fn parse_csv(text: &str) -> Vec<Vec<Option<String>>> {
    let first = text.lines().next().unwrap_or_default();
    let separator = [';', ',', '\t']
        .into_iter()
        .max_by_key(|s| first.matches(*s).count())
        .unwrap_or(',');
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut was_quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let push = |field: &mut String, was_quoted: &mut bool, row: &mut Vec<Option<String>>| {
        let value = std::mem::take(field);
        row.push(if value.is_empty() && !*was_quoted { None } else { Some(value) });
        *was_quoted = false;
    };
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => {
                quoted = true;
                was_quoted = true;
            }
            '\r' => {}
            '\n' => {
                push(&mut field, &mut was_quoted, &mut row);
                rows.push(std::mem::take(&mut row));
            }
            c if c == separator => push(&mut field, &mut was_quoted, &mut row),
            c => field.push(c),
        }
    }
    if !field.is_empty() || was_quoted || !row.is_empty() {
        push(&mut field, &mut was_quoted, &mut row);
        rows.push(row);
    }
    rows.retain(|r| !(r.len() == 1 && r[0].is_none()));
    rows
}

pub(super) fn csv(table: &Table, separator: char) -> String {
    let field = |text: &str| {
        if text.contains([separator, '"', '\n', '\r']) {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text.to_owned()
        }
    };
    let mut out = String::new();
    let mut line = |cells: Vec<String>| {
        out.push_str(&cells.join(&separator.to_string()));
        out.push('\n');
    };
    line(table.columns.iter().map(|c| field(c)).collect());
    for row in &table.rows {
        line(
            row.iter()
                .map(|c| field(c.as_deref().unwrap_or("")))
                .collect(),
        );
    }
    out
}

pub fn source_of(sql: &str, current: &str) -> Option<Source> {
    let text = sql.trim().trim_end_matches(';').trim();
    let prefix = "select * from ";
    if text.contains(';') || !text.get(..prefix.len())?.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let original = &text[prefix.len()..];
    let name: String = original
        .chars()
        .take_while(|c| !c.is_whitespace())
        .collect();
    let tail = original[name.len()..].trim().to_lowercase();
    if !(tail.is_empty()
        || tail.starts_with("where ")
        || tail.starts_with("order by ")
        || tail.starts_with("limit "))
    {
        return None;
    }
    let clean = |part: &str| part.trim_matches(['`', '"', '[', ']']).to_owned();
    let mut parts = split_name(&name);
    let table = clean(&parts.pop()?);
    let schema = parts.pop().map(|p| clean(&p)).unwrap_or_else(|| current.to_owned());
    (!table.is_empty() && !schema.is_empty()).then_some(Source { schema, table })
}

pub(super) fn split_name(name: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for c in name.chars() {
        match (quote, c) {
            (None, '`' | '"') => {
                quote = Some(c);
                current.push(c);
            }
            (Some(q), c) if c == q => {
                quote = None;
                current.push(c);
            }
            (None, '.') => parts.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    parts.push(current);
    parts
}
