use std::cell::Cell;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Info,
    Client,
    Server,
    Error,
    Transfer,
}

static LINES: Mutex<Vec<(String, Kind)>> = Mutex::new(Vec::new());
static RECENT: Mutex<std::collections::VecDeque<String>> =
    Mutex::new(std::collections::VecDeque::new());
static POPUPS: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
thread_local! {
    static REPEAT: Cell<bool> = const { Cell::new(false) };
    static KEEPALIVE: Cell<bool> = const { Cell::new(false) };
}

pub fn ftp_keepalive<E: std::fmt::Display>(
    check: impl FnOnce() -> Result<(), E>,
) -> Result<(), String> {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            KEEPALIVE.set(self.0);
        }
    }

    let _restore = Restore(KEEPALIVE.replace(true));
    check().map_err(|error| {
        let message = error.to_string();
        line(format!("[FTP] NOOP: {message}"), true);
        message
    })
}

struct Sink;

fn ftp_line(text: &str) -> Option<String> {
    if let Some(command) = text.strip_prefix("CC OUT: ") {
        let upper = command.to_ascii_uppercase();
        return Some(if upper.starts_with("PASS ") {
            "-> PASS ********".to_owned()
        } else {
            format!("-> {}", command.trim_end())
        });
    }
    let list = text.strip_prefix("CC IN: [")?.strip_suffix(']')?;
    let bytes: Vec<u8> = list
        .split(',')
        .filter_map(|n| n.trim().parse().ok())
        .collect();
    let reply = String::from_utf8_lossy(&bytes);
    let reply = reply.trim_end();
    (!reply.is_empty()).then(|| reply.to_owned())
}

fn ftp_record(raw: &str) -> Option<(String, Kind)> {
    if raw.starts_with("Code parsed from response") {
        REPEAT.set(true);
        return None;
    }
    if raw.starts_with("CC IN") && REPEAT.replace(false) {
        return None;
    }
    let text = ftp_line(raw)?;
    let kind = if text.starts_with("-> ") {
        Kind::Client
    } else if text.starts_with(['4', '5']) {
        Kind::Error
    } else {
        Kind::Server
    };
    Some((text, kind))
}

impl log::Log for Sink {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target() == "trorpad"
            || (metadata.target().starts_with("suppaftp") && !KEEPALIVE.get())
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let text = record.args().to_string();
        if record.target() == "trorpad" {
            line(text, record.level() <= log::Level::Warn);
        } else if let Some((text, kind)) = ftp_record(&text) {
            push(text, kind);
        }
    }

    fn flush(&self) {}
}

pub fn install() {
    if log::set_logger(&Sink).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

pub fn push(text: impl Into<String>, kind: Kind) {
    let text = text.into();
    if text.is_empty() {
        return;
    }
    let stamp = chrono::Local::now().format("%H:%M:%S");
    let line = format!("{stamp}  {text}");
    if let Ok(mut recent) = RECENT.try_lock() {
        if recent.len() >= 60 {
            recent.pop_front();
        }
        recent.push_back(line.clone());
    }
    if let Ok(mut lines) = LINES.lock() {
        lines.push((line, kind));
    }
}

pub(super) fn recent() -> Vec<String> {
    RECENT
        .try_lock()
        .map(|r| r.iter().cloned().collect())
        .unwrap_or_default()
}

pub fn line(text: impl Into<String>, error: bool) {
    push(text, if error { Kind::Error } else { Kind::Info });
}

pub fn transfer(text: impl Into<String>) {
    push(text, Kind::Transfer);
}

pub fn client(text: impl Into<String>) {
    push(text, Kind::Client);
}

pub fn server(text: impl Into<String>) {
    push(text, Kind::Server);
}

pub fn take() -> Vec<(String, Kind)> {
    LINES
        .lock()
        .map(|mut lines| std::mem::take(&mut *lines))
        .unwrap_or_default()
}

pub fn popup(text: impl Into<String>, ok: bool) {
    if let Ok(mut list) = POPUPS.lock() {
        list.push((text.into(), ok));
    }
}

pub fn take_popups() -> Vec<(String, bool)> {
    POPUPS
        .lock()
        .map(|mut list| std::mem::take(&mut *list))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keepalive_only_silences_its_own_ftp_worker() {
        use log::Log;
        let enabled = |target| Sink.enabled(&log::Metadata::builder().target(target).build());
        ftp_keepalive(|| {
            assert!(!enabled("suppaftp::sync_ftp::control"));
            assert!(enabled("trorpad"));
            assert!(
                std::thread::spawn(move || enabled("suppaftp"))
                    .join()
                    .unwrap()
            );
            Ok::<_, String>(())
        })
        .unwrap();
        assert!(enabled("suppaftp"));
    }

    #[test]
    fn duplicate_replies_are_local_to_each_connection() {
        let reply = "CC IN: [50, 48, 48, 32, 79, 75, 13, 10]";
        assert!(ftp_record("Code parsed from response: 200 (OK)").is_none());
        let other = std::thread::spawn(move || ftp_record(reply))
            .join()
            .unwrap();
        assert_eq!(other, Some(("200 OK".into(), Kind::Server)));
        assert!(ftp_record(reply).is_none());
        assert_eq!(ftp_record(reply), other);
    }

    #[test]
    fn ftp_trace_becomes_raw_lines() {
        assert_eq!(ftp_line("CC OUT: CWD /www").as_deref(), Some("-> CWD /www"));
        assert_eq!(
            ftp_line("CC OUT: PASS secret").as_deref(),
            Some("-> PASS ********")
        );
        assert_eq!(
            ftp_line("CC IN: [50, 50, 54, 32, 79, 75, 13, 10]").as_deref(),
            Some("226 OK")
        );
        assert_eq!(ftp_line("Code parsed from response: 226 (x)"), None);
    }
}
