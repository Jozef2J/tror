use super::{DbKind, Token, tokens};
use crate::db::{Engine, Table, cell, clip, lite_cell, max_rows};
use mysql::prelude::Queryable;
use postgres::types::{Format, IsNull, ToSql, Type};
use std::time::Instant;

pub(in crate::db) type Values = Vec<(String, Option<String>)>;

fn prepare<'a>(
    kind: DbKind,
    text: &str,
    values: &'a [(String, Option<String>)],
) -> Result<(String, Vec<Option<&'a str>>), String> {
    let mut sql = String::with_capacity(text.len());
    let mut args = Vec::new();
    let mut ended = false;
    for (ty, part) in tokens(kind, text) {
        if part == ";" {
            ended = true;
        } else if ended && !matches!(ty, Token::Note | Token::Space) {
            return Err(tr!(
                "Параметры доступны для одного запроса. Выделите запрос и повторите запуск."
            )
            .into());
        }
        if ty != Token::Param {
            if (part == "?" && kind != DbKind::Postgres) || part == "$" {
                return Err(tr!("Используйте только именованные параметры вида :name.").into());
            }
            sql.push_str(part);
            continue;
        }
        let (_, value) = values
            .iter()
            .find(|(name, _)| name == &part[1..])
            .ok_or(tr!("Не задан параметр запроса"))?;
        args.push(value.as_deref());
        if kind == DbKind::Postgres {
            sql.push('$');
            sql.push_str(&args.len().to_string());
        } else {
            sql.push('?');
        }
    }
    Ok((sql, args))
}

pub(in crate::db) fn validate(kind: DbKind, text: &str, values: &Values) -> Result<(), String> {
    prepare(kind, text, values).map(|_| ())
}

struct PgValue<'a>(Option<&'a str>);

impl std::fmt::Debug for PgValue<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PgValue")
    }
}

impl ToSql for PgValue<'_> {
    fn to_sql(
        &self,
        _: &Type,
        out: &mut bytes::BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        if let Some(value) = self.0 {
            out.extend_from_slice(value.as_bytes());
            Ok(IsNull::No)
        } else {
            Ok(IsNull::Yes)
        }
    }
    fn accepts(_: &Type) -> bool {
        true
    }
    fn encode_format(&self, _: &Type) -> Format {
        Format::Text
    }
    postgres::types::to_sql_checked!();
}

struct Numeric(String);

impl<'a> postgres::types::FromSql<'a> for Numeric {
    fn accepts(ty: &Type) -> bool {
        ty == &Type::NUMERIC
    }
    fn from_sql(_: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        use std::fmt::Write;
        let mut words = raw
            .chunks_exact(2)
            .map(|w| u16::from_be_bytes([w[0], w[1]]));
        let n = words.next().ok_or("numeric")? as usize;
        let weight = words.next().ok_or("numeric")? as i16 as i32;
        let sign = words.next().ok_or("numeric")?;
        let scale = words.next().ok_or("numeric")? as usize;
        let mut out = match sign {
            0 => String::new(),
            0x4000 => "-".to_owned(),
            0xc000 => return Ok(Self("NaN".into())),
            0xd000 => return Ok(Self("Infinity".into())),
            0xf000 => return Ok(Self("-Infinity".into())),
            _ => return Err("numeric".into()),
        };
        if words.len() != n {
            return Err("numeric".into());
        }
        let digit = |power: i32| {
            words
                .clone()
                .nth((weight - power) as usize)
                .unwrap_or_default()
        };
        let top = weight.max(0);
        write!(out, "{}", digit(top))?;
        for power in (0..top).rev() {
            write!(out, "{:04}", digit(power))?;
        }
        if scale > 0 {
            out.push('.');
            let end = out.len() + scale;
            for i in 1..=scale.div_ceil(4) {
                write!(out, "{:04}", digit(-(i as i32)))?;
            }
            out.truncate(end);
        }
        Ok(Self(out))
    }
}

fn pg_cell(row: &postgres::Row, i: usize, ty: &Type) -> Result<Option<String>, postgres::Error> {
    macro_rules! value {
        ($t:ty) => {
            row.try_get::<_, Option<$t>>(i)?
                .map(|v| clip(v.to_string()))
        };
    }
    Ok(match *ty {
        Type::BOOL => value!(bool),
        Type::INT2 => value!(i16),
        Type::INT4 => value!(i32),
        Type::INT8 => value!(i64),
        Type::OID => value!(u32),
        Type::FLOAT4 => value!(f32),
        Type::FLOAT8 => value!(f64),
        Type::NUMERIC => row.try_get::<_, Option<Numeric>>(i)?.map(|v| clip(v.0)),
        Type::DATE => value!(chrono::NaiveDate),
        Type::TIME => value!(chrono::NaiveTime),
        Type::TIMESTAMP => value!(chrono::NaiveDateTime),
        Type::TIMESTAMPTZ => value!(chrono::DateTime<chrono::Utc>),
        Type::JSON | Type::JSONB => value!(serde_json::Value),
        Type::BYTEA => row
            .try_get::<_, Option<&[u8]>>(i)?
            .map(|b| tf!("[BLOB, {} Б]", "[BLOB, {} B]", b.len())),
        _ => value!(&str),
    })
}

impl Engine {
    pub(in crate::db) fn bound(
        &mut self,
        sql: &str,
        values: &[(String, Option<String>)],
    ) -> Result<Table, String> {
        let now = Instant::now();
        let (sql, args) = prepare(self.kind(), sql, values)?;
        let mut out = Table::empty();
        let error =
            || tr!("Ошибка запроса с параметрами. Проверьте SQL и типы значений.").to_owned();
        match self {
            Self::Lite(db) => {
                let mut stmt = db.prepare(&sql).map_err(|_| error())?;
                let args = rusqlite::params_from_iter(args);
                if stmt.column_count() == 0 {
                    out.affected = stmt.execute(args).map_err(|_| error())? as u64;
                } else {
                    out.columns = stmt.column_names().map(str::to_owned).collect();
                    let mut rows = stmt.query(args).map_err(|_| error())?;
                    while let Some(row) = rows.next().map_err(|_| error())? {
                        if out.rows.len() >= max_rows() {
                            out.truncated = true;
                            continue;
                        }
                        out.rows.push(
                            (0..out.columns.len())
                                .map(|i| row.get_ref(i).ok().and_then(lite_cell))
                                .collect(),
                        );
                    }
                }
            }
            Self::My(conn) => {
                let args =
                    mysql::Params::Positional(args.into_iter().map(mysql::Value::from).collect());
                let mut result = conn.exec_iter(&sql, args).map_err(|_| error())?;
                while let Some(set) = result.iter() {
                    out.affected += set.affected_rows();
                    if !set.columns().as_ref().is_empty() {
                        out.columns = set
                            .columns()
                            .as_ref()
                            .iter()
                            .map(|c| c.name_str().into_owned())
                            .collect();
                        out.rows.clear();
                        out.truncated = false;
                    }
                    for row in set {
                        let row = row.map_err(|_| error())?;
                        if out.rows.len() >= max_rows() {
                            out.truncated = true;
                            continue;
                        }
                        out.rows.push(row.unwrap().into_iter().map(cell).collect());
                    }
                }
            }
            Self::Pg(client) => {
                use postgres::fallible_iterator::FallibleIterator;
                let statement = client.prepare(&sql).map_err(|_| error())?;
                out.columns = statement
                    .columns()
                    .iter()
                    .map(|c| c.name().to_owned())
                    .collect();
                let params: Vec<_> = args.into_iter().map(PgValue).collect();
                let mut rows = client
                    .query_raw(&statement, params.iter())
                    .map_err(|_| error())?;
                while let Some(row) = rows.next().map_err(|_| error())? {
                    if out.rows.len() >= max_rows() {
                        out.truncated = true;
                        continue;
                    }
                    let cells=statement.columns().iter().enumerate().map(|(i,col)| pg_cell(&row,i,col.type_()))
                        .collect::<Result<_,_>>().map_err(|_|tr!("Тип результата PostgreSQL не поддерживается. Приведите столбец к text."))?;
                    out.rows.push(cells);
                }
                if out.columns.is_empty() {
                    out.affected = rows.rows_affected().unwrap_or_default();
                }
            }
        }
        out.elapsed = now.elapsed();
        Ok(out)
    }
}
