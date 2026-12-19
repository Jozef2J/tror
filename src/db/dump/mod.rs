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
    stop: editor::Stop,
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

fn location(n: usize, line: usize, reason: &str) -> String {
    tf!(
        "Запрос №{n} · строка {line}. {reason}",
        "Statement #{n} · line {line}. {reason}"
    )
}

impl Script {
    pub(super) fn handle(&self) -> editor::Stop {
        self.stop.clone()
    }

    fn check_stop(&self) -> Result<(), String> {
        if self.stop.requested() {
            return Err(tr!("Импорт остановлен.").into());
        }
        Ok(())
    }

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
        for n in 1..=20 {
            let Some(sql) = statements
                .next_sql()
                .map_err(|e| location(n, statements.start, &e))?
            else {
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
            stop: editor::Stop::default(),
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
    fn run(
        &mut self,
        query: &mut dyn FnMut(&str) -> Result<u64, String>,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<(usize, u64), String> {
        self.unchanged()?;
        self.file
            .seek(SeekFrom::Start(self.offset))
            .map_err(|e| e.to_string())?;
        let mut count = 0;
        let mut stream = Statements::new(
            BufReader::with_capacity(65536, &self.file),
            self.kind,
            self.legacy,
        );
        let mut number = 0;
        let result: Result<(usize, u64), String> = (|| {
            let mut affected = 0;
            let mut wrapper = false;
            let mut complete = false;
            loop {
                self.check_stop()?;
                number += 1;
                let Some(sql) = stream.next_sql()? else {
                    number -= 1;
                    break;
                };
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
                self.check_stop()?;
                affected += query(&sql)?;
                count += 1;
                progress(stream.position + self.offset as usize, self.size);
            }
            if wrapper && !complete {
                return Err(tr!("Нет завершающего COMMIT. Проверьте файл SQL.").into());
            }
            self.unchanged()?;
            self.check_stop()?;
            Ok((count, affected))
        })();
        result.map_err(|e| location(number.max(1), stream.start, &e))
    }
}

pub(super) fn execute(
    mut script: Script,
    engine: &mut Engine,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(usize, u64), String> {
    script.unchanged()?;
    script.check_stop()?;
    let mysql = script.kind == DbKind::MySql;
    engine.query(if mysql { "START TRANSACTION" } else { "BEGIN" })?;
    let result = script.run(&mut |sql| engine.query(sql).map(|t| t.affected), progress);
    let (error, committing) = match result {
        Ok(stats) => match engine.query("COMMIT") {
            Ok(_) => return Ok(stats),
            Err(e) => (tf!("Ошибка COMMIT. {e}", "COMMIT failed. {e}"), true),
        },
        Err(e) => (e, false),
    };
    let partial =
        tr!("Часть изменений могла сохраниться. Проверьте таблицу перед повторным импортом.");
    let outcome = match engine.query("ROLLBACK") {
        Err(e) => tf!(
            "Откат не подтверждён. {e} {partial}",
            "Rollback unconfirmed. {e} {partial}"
        ),
        Ok(_) if mysql || committing => partial.to_owned(),
        Ok(_) => tr!("Транзакция отменена.").to_owned(),
    };
    Err(format!("{error} {outcome}"))
}
