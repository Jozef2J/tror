use std::path::PathBuf;

use encoding_rs::Encoding;

use crate::text::document::{Document, Eol, decode, inflate};

#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub plugin: String,
    pub uri: String,
    pub label: String,
}

pub struct Handoff {
    pub owner: Owner,
    pub text: String,
    pub version: u64,
}

pub struct ClosedTab {
    pub path: Option<PathBuf>,
    pub remote: Option<(String, String)>,
    pinned: bool,
    fingerprint: Option<u64>,
    selection: (usize, usize),
    scroll: (f64, f64),
}

#[derive(Clone)]
pub struct FileImage {
    id: u64,
    path: Option<PathBuf>,
    remote: Option<(String, String)>,
    hash: Option<u64>,
    base: Option<u64>,
    text: ropey::Rope,
    mixed: Option<ropey::Rope>,
    longest: usize,
    encoding: &'static Encoding,
    bom: bool,
    eol: Eol,
    gzip: bool,
}

impl Document {
    pub fn recovery_hash(&self) -> Option<u64> {
        if self.is_remote() {
            self.server_hash.or(self.recovery_base)
        } else {
            self.recovery_base
        }
    }

    pub fn restore_snapshot(&mut self, text: &str, base: Option<u64>) -> bool {
        let protect = self.has_path() && (base.is_none() || self.recovery_base != base);
        self.recovery_base = base;
        self.set_text(text);
        protect
    }

    pub fn finish_local(&mut self, version: u64, hash: u64) {
        self.recovery_base = Some(hash);
        self.finish_upload(version, None);
    }

    pub fn local_copy(image: &FileImage, id: u64, title: String, syntax: String) -> Document {
        let mut copy = image.clone();
        copy.id = id;
        copy.path = None;
        copy.remote = None;
        copy.hash = None;
        copy.base = None;
        let mut doc = Document::from_image(copy);
        doc.present_as(title, syntax);
        doc.mark_modified();
        doc
    }

    pub fn from_image(image: FileImage) -> Self {
        let FileImage { id, path, remote, hash, base, text, mixed, longest, encoding, bom, eol, gzip } = image;
        let mut doc = Self::empty(id, 0);
        doc.path = path;
        doc.remote = remote;
        doc.server_hash = hash;
        doc.recovery_base = base;
        doc.rope = text;
        doc.max_line_chars = longest;
        doc.mixed = mixed;
        doc.encoding = encoding;
        doc.bom = bom;
        doc.eol = eol;
        doc.gzip = gzip;
        doc.bump();
        doc.mark_saved(doc.version);
        doc
    }

    pub fn file_image(&self) -> FileImage {
        FileImage {
            id: self.id, path: self.path.clone(), remote: self.remote.clone(), hash: self.server_hash, base: self.recovery_base,
            text: self.rope.clone(), mixed: self.mixed.clone(), longest: self.max_line_chars,
            encoding: self.encoding, bom: self.bom, eol: self.eol, gzip: self.gzip,
        }
    }

    fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut state = std::collections::hash_map::DefaultHasher::new();
        self.rope.hash(&mut state);
        state.finish()
    }

    pub fn restore_location(&mut self, pos: usize, x: f64, y: f64) {
        self.move_to(pos.min(self.len()), false);
        self.scroll_x = x;
        self.scroll_y = y;
        self.stop_reveal();
    }

    pub fn closed_tab(&self) -> ClosedTab {
        ClosedTab {
            path: self.path.clone(),
            remote: self.remote.clone(),
            pinned: self.pinned,
            fingerprint: self.path.as_ref().map(|_| self.fingerprint()),
            selection: self.sel,
            scroll: (self.scroll_x, self.scroll_y),
        }
    }

    pub fn restore_tab(&mut self, tab: &ClosedTab) {
        self.pinned = tab.pinned;
        if tab.fingerprint == Some(self.fingerprint()) {
            self.select(tab.selection.0, tab.selection.1);
            (self.scroll_x, self.scroll_y) = tab.scroll;
            self.reveal = false;
        } else {
            self.restore_view(&[], &[]);
        }
    }

    pub fn for_plugin(id: u64, owner: Owner, name: &str, text: &str) -> Self {
        let mut doc = Self::empty(id, 0);
        doc.name = Some(name.to_owned());
        doc.set_text(text);
        doc.forget_history();
        doc.mark_saved(doc.version);
        doc.owner = Some((owner.plugin, owner.uri, owner.label));
        doc
    }

    pub fn belongs_to(&self, plugin: &str, uri: &str) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|(p, u, _)| p == plugin && u == uri)
    }

    pub fn tag(&self) -> &str {
        self.owner
            .as_ref()
            .map_or("", |(_, _, label)| label.as_str())
    }

    pub fn handoff(&self) -> Option<Handoff> {
        let (plugin, uri, label) = self.owner.clone()?;
        Some(Handoff {
            owner: Owner { plugin, uri, label },
            text: String::from(&self.rope),
            version: self.version,
        })
    }

    pub fn reopen_as(&mut self, encoding: &'static Encoding) -> Result<(), String> {
        let path = self
            .path
            .clone()
            .ok_or(tr!("файл не сохранён на этом компьютере"))?;
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let (bytes, gzip) = inflate(bytes)?;
        self.gzip = gzip;
        let decoded = decode(bytes, Some(encoding))?;
        self.apply_decoded(decoded);
        Ok(())
    }

    pub fn recovered(
        id: u64,
        untitled: u32,
        path: Option<PathBuf>,
        remote: Option<(String, String)>,
        name: Option<String>,
    ) -> Self {
        let mut doc = Self::empty(id, untitled);
        doc.path = path;
        doc.remote = remote;
        doc.name = name;
        doc
    }

    pub fn has_path(&self) -> bool {
        self.path.is_some()
    }

    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    pub fn can_encode(&self, text: &str) -> bool {
        matches!(self.encoding.name(), "UTF-8" | "UTF-16LE" | "UTF-16BE")
            || !self.encoding.encode(text).2
    }

    pub fn is_new(&self) -> bool {
        self.path.is_none() && self.remote.is_none()
    }

    pub fn set_syntax(&mut self, syntax: String) {
        if self.syntax != syntax {
            self.syntax = syntax;
        }
    }

    pub fn prefer_html(&mut self) {
        if self.syntax == "Plain Text" {
            self.syntax = "HTML".into();
        }
    }

    pub fn present_as(&mut self, name: String, syntax: String) {
        self.remote = None;
        self.name = Some(name);
        self.set_syntax(syntax);
    }

    pub fn refresh_tail(&mut self, text: &str) {
        let previous = self.sel;
        let end = self.len();
        self.set_text(text);
        self.forget_history();
        self.mark_saved(self.version);
        if previous == (end, end) {
            self.move_to(self.len(), false);
        } else {
            self.sel = (previous.0.min(self.len()), previous.1.min(self.len()));
        }
    }

    pub fn take_server_version(&mut self, id: u64, data: Vec<u8>) -> Result<Document, String> {
        let Some((profile, path)) = &self.remote else {
            return Err(tr!("Этот файл открыт не с сервера").into());
        };
        let mut server = Self::open_remote(id, profile, path, data)?;
        server.set_syntax(self.syntax.clone());
        server.goto_line(self.cursor_line_col().0);
        let title = self.title();
        self.present_as(tf!("{title} (мои правки)", "{title} (my edits)"), self.syntax.clone());
        self.server_hash = None;
        self.set_missing(false);
        self.mark_modified();
        Ok(server)
    }

    pub fn start_as(&mut self, eol: u8, cp1251: bool) {
        match eol {
            1 => self.eol = Eol::Lf,
            2 => self.eol = Eol::Crlf,
            _ => {}
        }
        if cp1251 {
            self.encoding = encoding_rs::WINDOWS_1251;
        }
    }

    pub fn set_encoding(&mut self, encoding: &'static Encoding, bom: bool) {
        if self.encoding != encoding || self.bom != bom {
            self.encoding = encoding;
            self.bom = bom;
            self.mark_modified();
        }
    }

    pub fn reload(&mut self) -> Result<(), String> {
        self.reopen_as(self.encoding)
    }

    pub fn check_on_disk(&mut self) {
        if let Some(path) = &self.path {
            let missing = !path.exists();
            self.set_missing(missing);
        }
    }

    pub fn set_missing(&mut self, missing: bool) {
        self.missing = missing;
        self.missing_ack = self.missing_ack && missing;
    }

    pub fn ack_missing(&mut self) {
        self.missing_ack = true;
    }

    pub fn begin_save(&mut self) {
        self.format_pending = false;
    }

    pub fn finish_upload(&mut self, version: u64, saved: Option<u64>) {
        self.mark_saved(version);
        if self.format_pending { self.mark_modified(); }
        if let Some(hash) = saved {
            self.server_hash = Some(hash);
        }
    }

    pub fn save_as_path(&mut self, path: PathBuf) -> Result<(), String> {
        let previous = self.path.replace(path);
        let saved = self.save();
        if saved.is_err() {
            self.path = previous;
        }
        saved
    }

    pub fn rename_path(&mut self, path: PathBuf, syntax: String) {
        self.path = Some(path);
        self.set_syntax(syntax);
    }

    pub fn rename_remote(&mut self, path: String) {
        if let Some((_, current)) = &mut self.remote {
            *current = path;
        }
    }

    pub fn move_path(&mut self, moved: &[(PathBuf, PathBuf)]) {
        let Some(path) = self.path.clone() else {
            return;
        };
        for (from, to) in moved {
            if let Ok(rest) = path.strip_prefix(from) {
                self.path = Some(if rest.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(rest)
                });
                break;
            }
        }
    }

    pub fn toggle_pin(&mut self) {
        self.pinned = !self.pinned;
    }

    pub fn pin_if_listed(&mut self, pinned: &[PathBuf]) {
        self.pinned = self.path.as_ref().is_some_and(|p| pinned.contains(p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::document::EditKind;

    #[cfg(unix)]
    #[test]
    fn failed_safe_save_keeps_existing_content_and_unsaved_edits() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("tror-save-denied-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("example.txt");
        std::fs::write(&file, "original").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let mut doc = Document::from_text("edited");
        doc.mark_modified();
        let writable = std::fs::File::create(dir.join("probe")).is_ok();
        let result = if writable {
            None
        } else {
            Some(doc.save_as_path(file.clone()))
        };
        let persisted = std::fs::read_to_string(&file).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        if let Some(result) = result {
            assert!(result.is_err());
            assert!(doc.dirty());
            assert_eq!(persisted, "original");
        }
    }

    #[test]
    fn gzip_files_open_as_text_and_save_compressed() {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, b"GET / 200\nGET /a 404\n").unwrap();
        let bytes = gz.finish().unwrap();
        let path = std::env::temp_dir().join(format!("tror-gz-{}.log.2.gz", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let mut doc = Document::open(1, &path).unwrap();
        assert!(doc.gzip);
        assert_eq!(String::from(&doc.rope), "GET / 200\nGET /a 404\n");
        doc.replace(0..3, "POST", EditKind::Other);
        doc.save().unwrap();
        let (plain, gzip) = inflate(std::fs::read(&path).unwrap()).unwrap();
        assert!(gzip);
        assert_eq!(plain, b"POST / 200\nGET /a 404\n");
        std::fs::remove_file(&path).ok();
        let mut tar = vec![0u8; 512];
        tar[257..262].copy_from_slice(b"ustar");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        assert!(inflate(gz.finish().unwrap()).is_err());
        assert_eq!(
            inflate(b"plain".to_vec()).unwrap(),
            (b"plain".to_vec(), false)
        );
    }
}
