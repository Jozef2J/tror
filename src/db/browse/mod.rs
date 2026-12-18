use super::*;

#[cfg(test)]
mod tests;
mod view;

pub(super) const PAGE_SIZE: usize = 100;
const SAMPLE: usize = 256;
const TEXT_LIMIT: usize = 8 * 1024 * 1024;
pub(super) const BLOCK: usize = 4096;

pub(super) struct FieldRequest {
    pub cell: (usize, usize),
    pub source: Source,
    pub column: String,
    pub preview: Preview,
    pub start: usize,
    pub key: KeyParts,
    pub spec: Option<Browse>,
}

impl Source {
    pub(super) fn qualified(&self, kind: DbKind) -> String {
        format!("{}.{}", kind.quote(&self.schema), kind.quote(&self.table))
    }
}

impl DbKind {
    fn as_text(self, name: &str) -> String {
        match self {
            Self::MySql => format!("CAST({name} AS CHAR CHARACTER SET utf8mb4)"),
            _ => format!("CAST({name} AS TEXT)"),
        }
    }

    pub(super) fn unchanged(self, column: &str, old: Option<&str>) -> String {
        let name = self.quote(column);
        if old.is_none() {
            return format!("{name} IS NULL");
        }
        let text = self.as_text(&name);
        let value = self.data(old);
        match self {
            Self::MySql => format!("BINARY {text} = BINARY {value}"),
            Self::Postgres => format!("{text} COLLATE \"C\" = {value}"),
            Self::Sqlite => format!("{text} COLLATE BINARY = {value}"),
        }
    }

    pub(super) fn original(
        self,
        column: &str,
        value: Option<&str>,
        storage: Option<rusqlite::types::Type>,
        key: bool,
    ) -> String {
        use rusqlite::types::Type;
        let name = self.quote(column);
        let literal = self.data(value);
        match (self, storage, value) {
            (Self::Sqlite, Some(Type::Integer), Some(_)) => {
                format!("typeof({name}) = 'integer' AND {name} = CAST({literal} AS INTEGER)")
            }
            (Self::Sqlite, Some(Type::Real), Some(_)) => {
                format!("typeof({name}) = 'real' AND {name} = CAST({literal} AS REAL)")
            }
            (Self::Sqlite, Some(Type::Text), Some(_)) => {
                format!("typeof({name}) = 'text' AND {name} COLLATE BINARY = {literal}")
            }
            _ if key => format!("{name} = {literal} AND {}", self.unchanged(column, value)),
            _ => self.unchanged(column, value),
        }
    }

    fn sample(self, column: &str, ty: FieldType) -> String {
        let name = self.quote(column);
        let text = self.as_text(&name);
        let n = SAMPLE + 1;
        let value = match self {
            Self::Sqlite => format!(
                "CASE WHEN typeof({name}) IN ('integer','real') THEN {name} WHEN typeof({name})='blob' THEN 'B'||length({name}) WHEN instr({text},char(0))>0 THEN 'B'||length(CAST({name} AS BLOB)) ELSE 'V'||substr({text},1,{n}) END"
            ),
            Self::MySql if ty == FieldType::Binary => format!("CONCAT('B',OCTET_LENGTH({name}))"),
            Self::Postgres if ty == FieldType::Binary => format!("'B'||octet_length({name})"),
            Self::MySql => format!("CONCAT('V',LEFT({text},{n}))"),
            Self::Postgres => format!("'V'||left({text},{n})"),
        };
        format!("CASE WHEN {name} IS NULL THEN NULL ELSE {value} END")
    }
}

impl Filter {
    fn clause(&self, kind: DbKind) -> Result<String, String> {
        if self.column.is_empty() || (self.op == Match::Contains && self.text.is_empty()) {
            return Ok(String::new());
        }
        if self.text.contains('\0') {
            return Err(tr!("Недопустимый символ в фильтре").into());
        }
        let name = kind.quote(&self.column);
        let text = kind.as_text(&name);
        let needle = kind.data(Some(&self.text));
        let expr = match self.op {
            Match::Null => format!("{name} IS NULL"),
            Match::Empty => format!("length({text}) = 0"),
            Match::Equal => kind.unchanged(&self.column, Some(&self.text)),
            Match::Contains => match kind {
                DbKind::Postgres => format!("strpos(lower({text}),lower({needle})) > 0"),
                _ => format!("instr(lower({text}),lower({needle})) > 0"),
            },
        };
        Ok(format!(" WHERE {expr}"))
    }
}

impl Browse {
    fn tail(
        &self,
        kind: DbKind,
        columns: &[String],
        types: &[FieldType],
        keys: &[String],
    ) -> Result<String, String> {
        let mut order = Vec::new();
        if let Some((column, descending)) = &self.order {
            let Some(index) = columns.iter().position(|c| c == column) else {
                return Err(tr!("Состав таблицы изменился").into());
            };
            let mut name = kind.quote(column);
            if types[index] == FieldType::Json {
                name = kind.as_text(&name);
            }
            order.push(format!(
                "{name} {}",
                if *descending { "DESC" } else { "ASC" }
            ));
        }
        if !self.filter.column.is_empty() && !columns.contains(&self.filter.column) {
            return Err(tr!("Состав таблицы изменился").into());
        }
        if keys.is_empty() {
            for c in columns {
                let name = kind.quote(c);
                order.push(match kind {
                    DbKind::Postgres => format!("{name}::text COLLATE \"C\""),
                    DbKind::Sqlite => format!("{name} COLLATE BINARY"),
                    DbKind::MySql => format!("BINARY {name}"),
                });
            }
        } else {
            order.extend(keys.iter().map(|k| kind.quote(k)));
        }
        Ok(format!(
            "{} ORDER BY {}",
            self.filter.clause(kind)?,
            order.join(", ")
        ))
    }
}

impl Engine {
    pub(super) fn save_table(
        &mut self,
        source: &Source,
        keys: &[String],
        statements: &[String],
    ) -> Result<u64, String> {
        if keys.is_empty() || self.primary_key(source) != keys {
            return Err(tr!("Состав таблицы изменился").into());
        }
        if self.kind() == DbKind::MySql {
            let k = self.kind();
            let sql = format!(
                "SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA={} AND TABLE_NAME={}",
                k.data(Some(&source.schema)),
                k.data(Some(&source.table))
            );
            if !self
                .first_column(&sql)?
                .first()
                .is_some_and(|name| name.eq_ignore_ascii_case("InnoDB"))
            {
                return Err(tr!("Для безопасной правки нужна таблица InnoDB").into());
            }
        }
        self.save_rows(statements)
    }

    fn catalog(&mut self, source: &Source) -> Result<(Vec<String>, Vec<FieldType>), String> {
        let k = self.kind();
        let schema = k.data(Some(&source.schema));
        let name = k.data(Some(&source.table));
        let sql = match k {
            DbKind::Sqlite => format!(
                "SELECT name,type FROM pragma_table_xinfo({name},{schema}) WHERE hidden<>1 ORDER BY cid"
            ),
            DbKind::MySql => format!(
                "SELECT COLUMN_NAME,DATA_TYPE FROM information_schema.COLUMNS WHERE TABLE_SCHEMA={schema} AND TABLE_NAME={name} AND EXTRA NOT LIKE '%INVISIBLE%' ORDER BY ORDINAL_POSITION"
            ),
            DbKind::Postgres => format!(
                "SELECT a.attname,t.typname FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_type t ON t.oid=a.atttypid WHERE a.attrelid={}::regclass AND a.attnum>0 AND NOT a.attisdropped ORDER BY a.attnum",
                k.data(Some(&source.qualified(k)))
            ),
        };
        let data = self.read_sql(&sql, true)?;
        let mut columns = Vec::new();
        let mut types = Vec::new();
        for row in data.rows {
            let Some(Some(column)) = row.first().cloned() else {
                continue;
            };
            let ty = match row
                .get(1)
                .and_then(Option::as_deref)
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "json" | "jsonb" => FieldType::Json,
                "binary" | "varbinary" | "blob" | "bytea" | "mediumblob" | "tinyblob"
                | "longblob" | "geometry" => FieldType::Binary,
                "bit" if k == DbKind::MySql => FieldType::Binary,
                _ => FieldType::Plain,
            };
            columns.push(column);
            types.push(ty);
        }
        if columns.is_empty() {
            return Err(tr!("Состав таблицы изменился").into());
        }
        if k == DbKind::MySql
            && types.contains(&FieldType::Plain)
            && let Ok(ddl) =
                self.read_sql(&format!("SHOW CREATE TABLE {}", source.qualified(k)), true)
            && let Some(Some(create)) = ddl.rows.first().and_then(|row| row.get(1))
        {
            for (col, ty) in columns.iter().zip(&mut types) {
                if create.contains(&format!("json_valid({})", k.quote(col))) {
                    *ty = FieldType::Json;
                }
            }
        }
        Ok((columns, types))
    }

    pub(super) fn describe_result(&mut self, table: &mut Table, source: &Source) -> Vec<String> {
        let Ok((columns, types)) = self.catalog(source) else {
            return Vec::new();
        };
        if table.columns != columns {
            return Vec::new();
        }
        table.types = types;
        for (r, row) in table.rows.iter_mut().enumerate() {
            for (c, value) in row.iter_mut().enumerate() {
                if let Some(text) = value {
                    if table.types[c] == FieldType::Binary || text.starts_with("[BLOB,") {
                        table.previews.insert((r, c), Preview::Binary(0));
                        *text = "BLOB".into();
                    } else if text.len() >= MAX_CELL && text.ends_with('…') {
                        table.previews.insert((r, c), Preview::Text);
                    }
                }
            }
        }
        self.primary_key(source)
    }

    pub(super) fn page(&mut self, source: Source, mut spec: Browse) -> Result<Event, String> {
        let k = self.kind();
        let (columns, types) = self.catalog(&source)?;
        let keys = self.primary_key(&source);
        let fields = columns
            .iter()
            .zip(&types)
            .map(|(c, ty)| k.sample(c, *ty))
            .collect::<Vec<_>>()
            .join(",");
        let tail = spec.tail(k, &columns, &types, &keys)?;
        let full = source.qualified(k);
        let fetch = |db: &mut Self, offset| {
            db.read_sql(
                &format!(
                    "SELECT {fields} FROM {full}{tail} LIMIT {} OFFSET {offset}",
                    PAGE_SIZE + 1
                ),
                true,
            )
        };
        let mut table = fetch(self, spec.offset)?;
        if table.rows.is_empty() && spec.offset > 0 {
            spec.offset -= PAGE_SIZE.min(spec.offset);
            table = fetch(self, spec.offset)?;
        }
        let more = table.rows.len() > PAGE_SIZE;
        table.rows.truncate(PAGE_SIZE);
        table.storage.truncate(PAGE_SIZE);
        table.columns = columns;
        table.types = types;
        for (r, row) in table.rows.iter_mut().enumerate() {
            for (c, value) in row.iter_mut().enumerate() {
                let Some(text) = value else { continue };
                if matches!(
                    table.storage.get(r).and_then(|types| types.get(c)),
                    Some(rusqlite::types::Type::Integer | rusqlite::types::Type::Real)
                ) {
                    continue;
                }
                if let Some(len) = text.strip_prefix('B') {
                    let size = len.parse::<usize>().map_err(|e| e.to_string())?;
                    table.previews.insert((r, c), Preview::Binary(size));
                    *text = tf!("BLOB · {size} Б", "BLOB · {size} B");
                } else if let Some(v) = text.strip_prefix('V') {
                    if let Some((end, _)) = v.char_indices().nth(SAMPLE) {
                        table.previews.insert((r, c), Preview::Text);
                        *text = format!("{}…", &v[..end]);
                    } else {
                        *text = v.into();
                    }
                } else {
                    return Err(tr!("Состав таблицы изменился").into());
                }
            }
        }
        let mut draft = spec.filter.clone();
        if draft.column.is_empty() {
            draft.column = table.columns[0].clone();
        }
        table.page = Some(Box::new(Page { spec, draft, more }));
        Ok(Event::Result(table, Some(source), keys))
    }

    pub(super) fn field(&mut self, request: FieldRequest) -> Result<Event, String> {
        let k = self.kind();
        let (columns, types) = self.catalog(&request.source)?;
        if columns.get(request.cell.1) != Some(&request.column) {
            return Err(tr!("Состав таблицы изменился").into());
        }
        let full = request.source.qualified(k);
        let name = k.quote(&request.column);
        let text = k.as_text(&name);
        let pos = request.start + 1;
        let expr = match request.preview {
            Preview::Binary(_) => match k {
                DbKind::Postgres => format!("encode(substr({name},{pos},{BLOCK}),'hex')"),
                DbKind::Sqlite => format!("hex(substr(CAST({name} AS BLOB),{pos},{BLOCK}))"),
                DbKind::MySql => format!("HEX(SUBSTR({name},{pos},{BLOCK}))"),
            },
            Preview::Text => format!("substr({text},1,{})", TEXT_LIMIT + 1),
        };
        let tail = if !request.key.is_empty() {
            let condition = request
                .key
                .iter()
                .map(|(key, value, storage)| k.original(key, Some(value), *storage, true))
                .collect::<Vec<_>>()
                .join(" AND ");
            format!(" WHERE {condition} LIMIT 2")
        } else if let Some(spec) = &request.spec {
            let keys = self.primary_key(&request.source);
            format!(
                "{} LIMIT 1 OFFSET {}",
                spec.tail(k, &columns, &types, &keys)?,
                spec.offset + request.cell.0
            )
        } else {
            return Err(tr!("Нет однозначного ключа строки").into());
        };
        let data = self.read_sql(&format!("SELECT {expr} FROM {full}{tail}"), true)?;
        if data.rows.len() != 1 {
            return Err(tr!("Строка изменилась. Обновите таблицу.").into());
        }
        let value = data
            .rows
            .into_iter()
            .flatten()
            .next()
            .flatten()
            .ok_or_else(|| tr!("Строка изменилась. Обновите таблицу.").to_owned())?;
        if value.len() > TEXT_LIMIT {
            return Err(tr!("Поле больше 8 МиБ. Откройте часть значения запросом.").into());
        }
        Ok(Event::Field(Box::new(request), value))
    }
}

pub(super) struct Field {
    cell: (usize, usize),
    text: String,
    original: Option<String>,
    binary: Option<(usize, usize)>,
    json: bool,
    writable: bool,
    problem: Option<String>,
}

impl Table {
    pub(super) fn binary(&self, row: usize, col: usize) -> bool {
        self.types.get(col) == Some(&FieldType::Binary)
            || matches!(self.previews.get(&(row, col)), Some(Preview::Binary(_)))
    }
}
