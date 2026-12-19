use super::*;
use std::io::BufRead;

pub(super) struct Statements<R> {
    input: R,
    kind: DbKind,
    delimiter: Vec<u8>,
    line: usize,
    cr: bool,
    pub(super) start: usize,
    pub(super) position: usize,
    pub(super) legacy: bool,
}

impl<R: BufRead> Statements<R> {
    pub(super) fn new(input: R, kind: DbKind, legacy: bool) -> Self {
        Self {
            input,
            kind,
            delimiter: vec![b';'],
            line: 1,
            cr: false,
            start: 1,
            position: 0,
            legacy,
        }
    }

    fn peek(&mut self) -> Result<Option<u8>, String> {
        Ok(self
            .input
            .fill_buf()
            .map_err(|e| e.to_string())?
            .first()
            .copied())
    }

    fn take(&mut self) -> Result<Option<u8>, String> {
        let b = self.peek()?;
        if let Some(byte) = b {
            if byte == b'\r' || (byte == b'\n' && !self.cr) {
                self.line += 1;
            }
            self.cr = byte == b'\r';
            self.input.consume(1);
            self.position += 1
        }
        Ok(b)
    }

    fn required(&mut self) -> Result<u8, String> {
        self.take()?
            .ok_or_else(|| tr!("Незавершённый фрагмент SQL в конце файла").to_owned())
    }

    fn quoted(&mut self, out: &mut Vec<u8>, start: u8) -> Result<(), String> {
        let end = if start == b'[' { b']' } else { start };
        let escapes = (self.kind == DbKind::MySql && start != 96)
            || (self.kind == DbKind::Postgres
                && start == b'\''
                && matches!(out.last(), Some(b'E' | b'e')));
        out.push(start);
        loop {
            let b = self.required()?;
            out.push(b);
            if b == end {
                if b == b']' || self.peek()? != Some(b) {
                    return Ok(());
                }
                out.push(self.required()?);
            } else if b == b'\\' && escapes {
                out.push(self.required()?);
            }
        }
    }

    fn block(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        self.take()?;
        let keep = matches!(self.peek()?, Some(b'!' | b'+'));
        if keep {
            out.extend(b"/*")
        } else if !out.is_empty() {
            out.push(b' ')
        }
        let mut depth = 1;
        while depth > 0 {
            let b = self.required()?;
            if keep {
                out.push(b)
            }
            if b == b'*' && self.peek()? == Some(b'/') {
                self.take()?;
                if keep {
                    out.push(b'/')
                }
                depth -= 1;
            } else if self.kind == DbKind::Postgres && b == b'/' && self.peek()? == Some(b'*') {
                self.take()?;
                if keep {
                    out.push(b'*')
                }
                depth += 1;
            }
        }
        Ok(())
    }

    fn dollar(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        let start = out.len();
        out.push(b'$');
        if matches!(self.peek()?, Some(b'0'..=b'9')) {
            return Ok(());
        }
        while self
            .peek()?
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b >= 128)
        {
            out.push(self.required()?);
        }
        if self.peek()? != Some(b'$') {
            return Ok(());
        }
        out.push(self.required()?);
        let tag = out[start..].to_vec();
        let body = out.len();
        loop {
            let b = self.required()?;
            out.push(b);
            if b == b'$' && out[body..].ends_with(&tag) {
                return Ok(());
            }
        }
    }

    pub(super) fn next_sql(&mut self) -> Result<Option<String>, String> {
        let mut out = Vec::new();
        while let Some(b) = self.take()? {
            if out.is_empty() && b.is_ascii_whitespace() {
                continue;
            }
            if out.is_empty() {
                self.start = self.line;
            }
            if self.kind == DbKind::MySql && out.is_empty() && b.eq_ignore_ascii_case(&b'd') {
                out.push(b);
                while self.peek()?.is_some_and(|b| b.is_ascii_alphabetic()) {
                    out.push(self.required()?)
                }
                if out.eq_ignore_ascii_case(b"DELIMITER")
                    && matches!(self.peek()?, Some(b' ' | b'\t'))
                {
                    out.clear();
                    while out.len() < 256 {
                        match self.take()? {
                            Some(b'\r' | b'\n') | None => break,
                            Some(c) => out.push(c),
                        }
                    }
                    let delimiter = out.trim_ascii();
                    if out.len() == 256
                        || delimiter.is_empty()
                        || delimiter.iter().any(u8::is_ascii_whitespace)
                    {
                        return Err(tr!("Некорректный разделитель команд SQL").into());
                    }
                    self.delimiter = delimiter.to_vec();
                    out.clear();
                }
                continue;
            }
            if b == self.delimiter[0] {
                let mut n = 1;
                while n < self.delimiter.len() && self.peek()? == Some(self.delimiter[n]) {
                    self.take()?;
                    n += 1
                }
                if n == self.delimiter.len() {
                    if out.trim_ascii().is_empty() {
                        out.clear();
                        continue;
                    }
                    break;
                }
                if n > 1 {
                    out.extend(&self.delimiter[..n]);
                    continue;
                }
            }
            match b {
                b'\'' | b'"' => self.quoted(&mut out, b)?,
                96 if self.kind != DbKind::Postgres => self.quoted(&mut out, b)?,
                b'[' if self.kind == DbKind::Sqlite => self.quoted(&mut out, b)?,
                b'$' if self.kind == DbKind::Postgres
                    && !out
                        .last()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') =>
                {
                    self.dollar(&mut out)?
                }
                b'/' if self.peek()? == Some(b'*') => self.block(&mut out)?,
                _ if (b == b'#' && self.kind == DbKind::MySql)
                    || (b == b'-' && self.peek()? == Some(b'-')) =>
                {
                    if b == b'-' {
                        self.take()?;
                        if self.kind == DbKind::MySql
                            && self.peek()?.is_some_and(|c| !c.is_ascii_whitespace())
                        {
                            out.extend(b"--");
                            continue;
                        }
                    }
                    while !matches!(self.take()?, None | Some(b'\r' | b'\n')) {}
                    if !out.is_empty() {
                        out.push(b'\n')
                    }
                }
                _ => out.push(b),
            }
        }
        out.truncate(out.trim_ascii_end().len());
        if out.is_empty() {
            return Ok(None);
        }
        if self.legacy {
            return Ok(Some(
                encoding_rs::WINDOWS_1251
                    .decode_without_bom_handling(&out)
                    .0
                    .into_owned(),
            ));
        }
        String::from_utf8(out).map(Some).map_err(|e| e.to_string())
    }
}
