use super::*;
use std::io::{BufWriter, Write};
use std::path::Path;

fn hex(data: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(data.len() * 2 + 3);
    out.push_str("X'");
    for byte in data {
        write!(out, "{byte:02x}").unwrap();
    }
    out.push('\'');
    out
}

fn sqlite_value(v: rusqlite::types::ValueRef<'_>) -> String {
    use rusqlite::types::ValueRef::*;
    match v {
        Null => "NULL".into(),
        Integer(n) => n.to_string(),
        Real(n) if n.is_infinite() => if n.is_sign_negative() {
            "-1e999"
        } else {
            "1e999"
        }
        .into(),
        Real(n) => format!("{n:?}"),
        Blob(data) => hex(data),
        Text(data) => match std::str::from_utf8(data) {
            Ok(text) if !text.contains('\0') => DbKind::Sqlite.literal(Some(text)),
            _ => format!("CAST({} AS TEXT)", hex(data)),
        },
    }
}

fn fields(engine: &mut Engine, source: &Source) -> Result<(Vec<String>, bool), String> {
    let kind = engine.kind();
    let schema = kind.data(Some(&source.schema));
    let table = kind.data(Some(&source.table));
    let sql = match kind {
        DbKind::Sqlite => format!(
            "SELECT name, 0 FROM pragma_table_xinfo({table}, {schema}) WHERE hidden=0 ORDER BY cid"
        ),
        DbKind::MySql => format!(
            "SELECT COLUMN_NAME, 0 FROM information_schema.columns WHERE table_schema={schema} AND table_name={table} AND EXTRA NOT LIKE '%VIRTUAL GENERATED%' AND EXTRA NOT LIKE '%STORED GENERATED%' AND EXTRA NOT LIKE '%PERSISTENT GENERATED%' ORDER BY ordinal_position"
        ),
        DbKind::Postgres => format!(
            "SELECT column_name, is_identity FROM information_schema.columns WHERE table_schema={schema} AND table_name={table} AND is_generated='NEVER' ORDER BY ordinal_position"
        ),
    };
    let result = engine.read_sql(&sql, true)?;
    let mut names = Vec::new();
    let mut identity = false;
    for row in result.rows {
        if let Some(name) = row[0].as_deref() {
            names.push(kind.quote(name));
        }
        identity |= row[1].as_deref() == Some("YES");
    }
    if names.is_empty() {
        return Err(tr!("Нет доступных столбцов для экспорта").into());
    }
    Ok((names, identity))
}

fn write_rows(
    engine: &mut Engine,
    source: &Source,
    file: &mut impl Write,
    progress: &mut dyn FnMut(usize),
) -> Result<usize, String> {
    let kind = engine.kind();
    let (names, identity) = fields(engine, source)?;
    let columns = names.join(", ");
    let prefix = format!(
        "INSERT INTO {} ({columns}){} VALUES (",
        source.qualified(kind),
        if identity {
            " OVERRIDING SYSTEM VALUE"
        } else {
            ""
        }
    );
    let full = source.qualified(kind);
    let mut count = 0;
    let mut write_row = |values: Vec<String>| -> Result<(), String> {
        writeln!(file, "{prefix}{});", values.join(", ")).map_err(|e| e.to_string())?;
        count += 1;
        progress(count);
        Ok(())
    };
    match engine {
        Engine::Lite(conn) => {
            let mut statement = conn
                .prepare(&format!("SELECT {columns} FROM {full}"))
                .map_err(|e| e.to_string())?;
            let mut rows = statement.query([]).map_err(|e| e.to_string())?;
            while let Some(row) = rows.next().map_err(|e| e.to_string())? {
                let values = (0..names.len())
                    .map(|i| row.get_ref(i).map(sqlite_value).map_err(|e| e.to_string()))
                    .collect::<Result<_, _>>()?;
                write_row(values)?;
            }
        }
        Engine::Pg(conn) => {
            use postgres::fallible_iterator::FallibleIterator;
            let values = names
                .iter()
                .map(|n| format!("pg_catalog.quote_nullable({n}::text)"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!("SELECT {values} FROM {full}");
            let mut rows = conn
                .query_raw(&sql, std::iter::empty::<&str>())
                .map_err(explain_pg)?;
            while let Some(row) = rows.next().map_err(explain_pg)? {
                let values = (0..names.len())
                    .map(|i| row.try_get::<_, String>(i).map_err(explain_pg))
                    .collect::<Result<_, _>>()?;
                write_row(values)?;
            }
        }
        Engine::My(conn) => {
            use mysql::prelude::Queryable;
            let rows = conn
                .query_iter(format!("SELECT {columns} FROM {full}"))
                .map_err(explain)?;
            for row in rows {
                let values = row
                    .map_err(explain)?
                    .unwrap()
                    .into_iter()
                    .map(|v| match v {
                        mysql::Value::Bytes(bytes) => match std::str::from_utf8(&bytes) {
                            Ok(s) if !s.contains(['\0', '\\', '\u{1a}']) => kind.literal(Some(s)),
                            _ => hex(&bytes),
                        },
                        other => kind.literal(cell(other).as_deref()),
                    })
                    .collect();
                write_row(values)?;
            }
        }
    }
    Ok(count)
}

pub(in crate::db) fn save(
    engine: &mut Engine,
    source: &Source,
    path: &Path,
    progress: &mut dyn FnMut(usize),
) -> Result<usize, String> {
    if path.exists() {
        return Err(tr!("Файл уже существует. Выберите новое имя для экспорта.").into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))
        .map_err(|e| e.to_string())?;
    let count = {
        let mut writer = BufWriter::new(tmp.as_file_mut());
        let count = write_rows(engine, source, &mut writer, progress)?;
        writer.flush().map_err(|e| e.to_string())?;
        count
    };
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist_noclobber(path)
        .map_err(|e| e.error.to_string())?;
    Ok(count)
}
