use super::*;
mod export;
mod reader;
pub(super) use export::save;
use reader::Statements;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

#[cfg(test)]
mod tests;

pub(super) struct Script {
    file: File,
    modified: Option<std::time::SystemTime>,
    pub size: usize,
    pub legacy: bool,
    pub preview: Vec<String>,
    kind: DbKind,
    offset: u64,
}

fn valid_utf8(input: &mut BufReader<File>) -> Result<bool, String> {
    use std::io::Read;
    loop {
        let block = input.fill_buf().map_err(|e| e.to_string())?;
        if block.is_empty() {
            return Ok(true);
        }
        match std::str::from_utf8(block) {
            Ok(_) => {
                let n = block.len();
                input.consume(n);
            }
            Err(e) if e.error_len().is_some() => return Ok(false),
            Err(e) => {
                let start = e.valid_up_to();
                let len = match block[start] {
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    _ => 4,
                };
                input.consume(start);
                let mut tail = [0; 4];
                if let Err(e) = input.read_exact(&mut tail[..len]) {
                    if e.kind() == std::io::ErrorKind::UnexpectedEof {
                        return Ok(false);
                    }
                    return Err(e.to_string());
                }
                if std::str::from_utf8(&tail[..len]).is_err() {
                    return Ok(false);
                }
            }
        }
    }
}

impl Script {
    pub(super) fn open(path: &Path, kind: DbKind) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err(tr!("Выберите обычный файл SQL").into());
        }
        let size = usize::try_from(meta.len()).map_err(|e| e.to_string())?;
        let modified = meta.modified().ok();
        let mut input = BufReader::with_capacity(65536, file);
        let first = input.fill_buf().map_err(|e| e.to_string())?;
        let offset = if first.starts_with(b"\xef\xbb\xbf") {
            3
        } else {
            0
        };
        let legacy = offset == 0 && !valid_utf8(&mut input)?;
        input
            .seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        let mut statements = Statements::new(&mut input, kind, legacy);
        let mut preview = Vec::new();
        for _ in 0..20 {
            let Some(sql) = statements.next_sql()? else {
                break;
            };
            let mut short: String = sql.chars().take(300).collect();
            if short.len() < sql.len() {
                short.push('…')
            }
            preview.push(short);
        }
        if preview.is_empty() {
            return Err(tr!("файл пустой").into());
        }
        Ok(Self {
            file: input.into_inner(),
            modified,
            size,
            legacy,
            preview,
            kind,
            offset,
        })
    }

    fn unchanged(&self) -> Result<(), String> {
        let meta = self.file.metadata().map_err(|e| e.to_string())?;
        if meta.modified().ok() != self.modified || meta.len() != self.size as u64 {
            return Err(tr!("Файл SQL изменился. Откройте его заново.").into());
        }
        Ok(())
    }

    pub(super) fn execute(
        mut self,
        engine: &mut Engine,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Event, String> {
        self.unchanged()?;
        self.file
            .seek(SeekFrom::Start(self.offset))
            .map_err(|e| e.to_string())?;
        engine.query(if self.kind == DbKind::MySql {
            "START TRANSACTION"
        } else {
            "BEGIN"
        })?;
        let mut count = 0;
        let result: Result<Event, String> = (|| {
            let mut stream = Statements::new(
                BufReader::with_capacity(65536, &self.file),
                self.kind,
                self.legacy,
            );
            let mut affected = 0;
            let mut wrapper = false;
            let mut complete = false;
            while let Some(sql) = stream.next_sql()? {
                if complete {
                    return Err(tr!("После COMMIT найдены дополнительные запросы.").into());
                }
                if count == 0
                    && !wrapper
                    && ["BEGIN", "BEGIN TRANSACTION", "START TRANSACTION"]
                        .iter()
                        .any(|s| sql.eq_ignore_ascii_case(s))
                {
                    wrapper = true;
                    continue;
                }
                if wrapper
                    && ["COMMIT", "COMMIT TRANSACTION", "END TRANSACTION", "END"]
                        .iter()
                        .any(|s| sql.eq_ignore_ascii_case(s))
                {
                    complete = true;
                    continue;
                }
                let command = sql
                    .split_ascii_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                if matches!(
                    command.as_str(),
                    "COMMIT" | "BEGIN" | "ROLLBACK" | "START" | "END" | "ABORT" | "COPY"
                ) || sql.starts_with('\\')
                {
                    return Err(tr!(
                        "Для импорта нужен SQL без управления транзакциями и команд клиента."
                    )
                    .into());
                }
                affected += engine.query(&sql)?.affected;
                count += 1;
                progress(stream.position + self.offset as usize, self.size);
            }
            if wrapper && !complete {
                return Err(tr!("Нет завершающего COMMIT. Проверьте файл SQL.").into());
            }
            self.unchanged()?;
            engine.query("COMMIT")?;
            Ok(Event::Imported(count, affected, Vec::new()))
        })();
        if let Err(e) = result {
            let _ = engine.query("ROLLBACK");
            let n = count + 1;
            return Err(tf!(
                "Импорт прерван на запросе №{n}. {e}",
                "Import stopped at statement #{n}. {e}"
            ));
        }
        result
    }
}
