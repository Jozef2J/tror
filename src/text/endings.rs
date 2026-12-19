use ropey::Rope;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Eol {
    Lf,
    Crlf,
    Cr,
}

impl Eol {
    pub fn label(self) -> &'static str {
        match self {
            Eol::Lf => "LF",
            Eol::Crlf => "CRLF",
            Eol::Cr => "CR",
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Eol::Lf => "\n",
            Eol::Crlf => "\r\n",
            Eol::Cr => "\r",
        }
    }

    pub(super) fn native() -> Self {
        if cfg!(windows) { Eol::Crlf } else { Eol::Lf }
    }

    pub(super) fn code(self) -> char {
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
        let mut out = String::with_capacity(text.len());
        let mut codes = String::new();
        for chunk in text.split_inclusive('\n') {
            let (body, ending) = if let Some(plain) = chunk.strip_suffix("\r\n") {
                (plain, Some(Eol::Crlf.code()))
            } else if let Some(plain) = chunk.strip_suffix('\n') {
                (plain, Some(Eol::Lf.code()))
            } else {
                (chunk, None)
            };
            if body.as_bytes().contains(&b'\r') {
                for piece in body.split_inclusive('\r') {
                    if let Some(prefix) = piece.strip_suffix('\r') {
                        out.push_str(prefix);
                        out.push('\n');
                        codes.push(Eol::Cr.code());
                    } else {
                        out.push_str(piece);
                    }
                }
            } else {
                out.push_str(body);
            }
            if let Some(code) = ending {
                out.push('\n');
                codes.push(code);
            }
        }
        let default = if codes.contains(Eol::Crlf.code()) {
            Eol::Crlf
        } else {
            Eol::Cr
        };
        let mixed = codes.bytes().any(|c| c != default.code() as u8);
        (out, default, mixed.then(|| Rope::from_str(&codes)))
    }
}

#[cfg(test)]
mod tests {
    use super::Eol;
    use crate::text::document::Document;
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
    fn consecutive_cr_and_adjacent_empty_lines_keep_their_bytes() {
        for text in [
            "\r\n",
            "\r",
            "a\n\r\nb\r",
            "\r\r\n\n\r\r",
            "\r\n\r\n",
            "\r\rab\n\nc",
            "x\r\ry\r",
        ] {
            let doc = Document::open_remote(1, "test", "x", text.as_bytes().to_vec()).unwrap();
            assert_eq!(doc.encoded().unwrap(), text.as_bytes());
            assert_eq!(doc.text(), text.replace("\r\n", "\n").replace('\r', "\n"));
        }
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
