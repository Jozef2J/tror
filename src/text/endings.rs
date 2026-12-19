use super::document::{Document, Eol};
use ropey::Rope;

impl Eol {
    fn code(self) -> char {
        match self {
            Self::Crlf => 'w',
            Self::Cr => 'r',
            Self::Lf => 'n',
        }
    }

    pub(super) fn normalize(text: String) -> (String, Eol, Option<Rope>) {
        let bytes = text.as_bytes();
        if memchr::memchr(b'\r', bytes).is_none() {
            let eol = if memchr::memchr(b'\n', bytes).is_some() {
                Eol::Lf
            } else {
                Eol::native()
            };
            return (text, eol, None);
        }
        let mut normalized = text.replace("\r\n", "\n");
        let pairs = text.len() - normalized.len();
        let default = if pairs > 0 { Eol::Crlf } else { Eol::Cr };
        let has_cr = memchr::memchr(b'\r', normalized.as_bytes()).is_some();
        let mixed = (pairs > 0 && has_cr) || memchr::memchr_iter(b'\n', bytes).count() != pairs;
        if has_cr {
            normalized = normalized.replace('\r', "\n");
        }
        let codes = mixed.then(|| {
            let mut codes = String::new();
            for at in memchr::memchr2_iter(b'\n', b'\r', bytes) {
                if bytes[at] == b'\r' {
                    codes.push(if bytes.get(at + 1) == Some(&b'\n') {
                        Eol::Crlf.code()
                    } else {
                        Eol::Cr.code()
                    });
                } else if at == 0 || bytes[at - 1] != b'\r' {
                    codes.push(Eol::Lf.code());
                }
            }
            Rope::from_str(&codes)
        });
        (normalized, default, codes)
    }
}

impl Document {
    pub(super) fn adjust_endings(&mut self, old: usize, new: usize) {
        if let Some(codes) = &mut self.mixed {
            if new < old {
                codes.remove(new..old);
            } else if new > old {
                codes.insert(old, &self.eol.code().to_string().repeat(new - old));
            }
        }
    }

    pub(super) fn output_text(&self) -> (String, Eol) {
        let Some(codes) = &self.mixed else {
            return (self.rope.to_string(), self.eol);
        };
        let mut codes = codes.chars();
        let mut out = String::with_capacity(self.rope.len_bytes());
        for chunk in self.rope.chunks() {
            let mut start = 0;
            for at in memchr::memchr_iter(b'\n', chunk.as_bytes()) {
                out.push_str(&chunk[start..at]);
                out.push_str(match codes.next() {
                    Some('w') => "\r\n",
                    Some('r') => "\r",
                    _ => "\n",
                });
                start = at + 1;
            }
            out.push_str(&chunk[start..]);
        }
        (out, Eol::Lf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{UTF_8, WINDOWS_1251};

    #[test]
    fn mixed_newlines_survive_save_edits_and_undo_until_explicit_conversion() {
        let original = "\u{feff}а\r\nb\nc\rd\r\n";
        let mut doc =
            Document::open_remote(1, "sample", "a.txt", original.as_bytes().to_vec()).unwrap();
        assert_eq!(doc.encoded().unwrap(), original.as_bytes());
        doc.move_to(2, false);
        doc.insert_text("🚀\n");
        assert_eq!(
            doc.encoded().unwrap(),
            "\u{feff}а\r\n🚀\r\nb\nc\rd\r\n".as_bytes()
        );
        doc.undo();
        assert_eq!(doc.encoded().unwrap(), original.as_bytes());
        doc.set_eol(Eol::Lf);
        doc.redo();
        assert_eq!(
            doc.encoded().unwrap(),
            "\u{feff}а\n🚀\nb\nc\nd\n".as_bytes()
        );
    }

    #[test]
    fn impossible_encoding_keeps_local_file_and_rejects_upload_payload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.txt");
        std::fs::write(&path, b"one\r\ntwo\nthree\r").unwrap();
        let mut doc = Document::open(1, &path).unwrap();
        doc.save().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"one\r\ntwo\nthree\r");
        doc.set_encoding(WINDOWS_1251, false);
        doc.insert_text("🚀");
        assert!(doc.encoded().is_err());
        assert!(doc.save().is_err());
        assert!(doc.dirty());
        assert_eq!(std::fs::read(&path).unwrap(), b"one\r\ntwo\nthree\r");
        doc.set_encoding(UTF_8, false);
        doc.save().unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            "🚀one\r\ntwo\nthree\r".as_bytes()
        );
        doc.reload().unwrap();
        assert_eq!(doc.text(), "🚀one\ntwo\nthree\n");
    }
}
