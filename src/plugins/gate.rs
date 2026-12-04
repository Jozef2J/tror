use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub enum Question {
    Action {
        kind: String,
        title: String,
        detail: String,
        reason: String,
    },
    Domain(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verdict {
    Allow,
    Session,
    Deny,
}

pub struct Ask {
    pub plugin: String,
    pub question: Question,
    reply: Sender<Verdict>,
}

impl Ask {
    pub fn answer(self, verdict: Verdict) {
        let _ = self.reply.send(verdict);
    }
}

#[derive(Clone)]
pub struct Gate {
    asks: Sender<Ask>,
}

impl Gate {
    pub fn new() -> (Self, Receiver<Ask>) {
        let (asks, rx) = channel();
        (Self { asks }, rx)
    }

    pub fn ask(
        &self,
        plugin: &str,
        question: Question,
        wake: Option<&(dyn Fn() + Send)>,
    ) -> Verdict {
        let (reply, answer) = channel();
        let sent = self.asks.send(Ask {
            plugin: plugin.to_owned(),
            question,
            reply,
        });
        if sent.is_err() {
            return Verdict::Deny;
        }
        if let Some(wake) = wake {
            wake();
        }
        answer
            .recv_timeout(Duration::from_secs(15 * 60))
            .unwrap_or(Verdict::Deny)
    }
}

const GIT_READ: [&str; 12] = [
    "status",
    "diff",
    "log",
    "show",
    "blame",
    "branch",
    "remote",
    "rev-parse",
    "fetch",
    "add",
    "restore",
    "ls-files",
];
const GIT_WRITE: [&str; 12] = [
    "commit", "push", "pull", "merge", "checkout", "switch", "reset", "rebase", "stash", "tag",
    "clone", "rm",
];

pub(crate) fn git_checked(
    root: &Path,
    args: &[String],
    confirm: impl FnOnce(String) -> Result<(), String>,
) -> Result<Value, String> {
    if git_risky(args)? {
        let shown: Vec<String> = args
            .iter()
            .map(|a| {
                if a.is_empty() || a.contains(char::is_whitespace) {
                    format!("\"{a}\"")
                } else {
                    a.clone()
                }
            })
            .collect();
        confirm(format!("git {}", shown.join(" ")))?;
    }
    git(root, args).map_err(|e| {
        if e == "git-not-found" {
            tr!("Git не установлен. Как установить: https://jozef2j.github.io/tror/ru/#git")
                .to_owned()
        } else {
            e
        }
    })
}

fn git_risky(args: &[String]) -> Result<bool, String> {
    let command = args.first().map(String::as_str).unwrap_or_default();
    let read = GIT_READ.contains(&command);
    if !read && !GIT_WRITE.contains(&command) {
        return Err(tf!(
            "команда git «{command}» недоступна",
            "git command \"{command}\" is not available"
        ));
    }
    let banned = [
        "-c",
        "--config",
        "--exec",
        "--upload-pack",
        "--receive-pack",
        "--git-dir",
        "--work-tree",
        "-C",
        "--output",
        "--ext-diff",
        "--template",
    ];
    if let Some(arg) = args.iter().skip(1).find(|a| {
        banned
            .iter()
            .any(|b| *a == b || a.starts_with(&format!("{b}=")))
    }) {
        return Err(tf!(
            "аргумент git «{arg}» запрещён",
            "git argument \"{arg}\" is not allowed"
        ));
    }
    let restore_worktree = command == "restore" && !args.iter().any(|a| a == "--staged");
    let branch_delete = command == "branch"
        && args
            .iter()
            .any(|a| a == "-d" || a == "-D" || a == "--delete");
    Ok(!read || restore_worktree || branch_delete)
}

static GIT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn set_git(path: &str) {
    if let Ok(mut current) = GIT.lock()
        && *current != path.trim()
    {
        *current = path.trim().to_owned();
    }
}

fn git(root: &Path, args: &[String]) -> Result<Value, String> {
    let program = GIT
        .lock()
        .ok()
        .filter(|p| !p.is_empty())
        .map_or_else(|| "git".to_owned(), |p| p.clone());
    let attempt = |path: Option<&str>| {
        let mut command = Command::new(&program);
        command
            .args(args)
            .current_dir(root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_EXTERNAL_DIFF")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE");
        if let Some(path) = path {
            command.env("PATH", path);
        }
        run(command, Duration::from_secs(300))
    };
    let result = match attempt(None) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match fresh_path() {
            Some(path) => attempt(Some(&path)),
            None => Err(e),
        },
        other => other,
    };
    result.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "git-not-found".to_owned()
        } else {
            e.to_string()
        }
    })
}

#[cfg(windows)]
fn fresh_path() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let read = |key: &str| {
        Command::new("reg")
            .args(["query", key, "/v", "Path"])
            .creation_flags(0x0800_0000)
            .output()
            .ok()
            .and_then(|o| registry_value(&String::from_utf8_lossy(&o.stdout)))
    };
    let parts: Vec<String> = [
        r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        r"HKCU\Environment",
    ]
    .iter()
    .filter_map(|key| read(key))
    .collect();
    (!parts.is_empty()).then(|| expand_vars(&parts.join(";"), |name| std::env::var(name).ok()))
}

#[cfg(not(windows))]
fn fresh_path() -> Option<String> {
    None
}

#[cfg(any(windows, test))]
fn registry_value(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (_, rest) = line.split_once("REG_")?;
        let (_, value) = rest.split_once(char::is_whitespace)?;
        Some(value.trim().to_owned()).filter(|v| !v.is_empty())
    })
}

#[cfg(any(windows, test))]
fn expand_vars(text: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after
            .find('%')
            .and_then(|end| lookup(&after[..end]).map(|v| (end, v)))
        {
            Some((end, value)) => {
                out.push_str(&value);
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn shell(root: Option<&Path>, line: &str) -> Result<Value, String> {
    let mut command = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(line);
        c
    } else {
        let mut c = Command::new("sh");
        c.arg("-c").arg(line);
        c
    };
    if let Some(root) = root {
        command.current_dir(root);
    }
    run(command, Duration::from_secs(120)).map_err(|e| e.to_string())
}

fn run(mut command: Command, limit: Duration) -> std::io::Result<Value> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let pipe = |reader: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            if let Some(mut reader) = reader {
                let mut buffer = [0u8; 16384];
                while let Ok(read) = reader.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    let room = (1usize << 20).saturating_sub(kept.len());
                    kept.extend_from_slice(&buffer[..read.min(room)]);
                }
            }
            String::from_utf8_lossy(&kept).into_owned()
        })
    };
    let out = pipe(
        child
            .stdout
            .take()
            .map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
    );
    let err = pipe(
        child
            .stderr
            .take()
            .map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
    );
    let until = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    Ok(match status {
        Some(status) => {
            json!({"code": status.code().unwrap_or(-1), "stdout": stdout, "stderr": stderr})
        }
        None => {
            json!({"code": -1, "stdout": stdout, "stderr": format!("{stderr}\n{}", tr!("превышено время выполнения")), "timeout": true})
        }
    })
}

pub(super) fn domain_of(url: &str) -> Option<String> {
    url.parse::<ureq::http::Uri>()
        .ok()?
        .host()
        .map(str::to_ascii_lowercase)
}

pub(super) fn matches(pattern: &str, domain: &str) -> bool {
    let pattern = pattern.trim().to_ascii_lowercase();
    match pattern.strip_prefix("*.") {
        Some(base) => domain == base || domain.ends_with(&format!(".{base}")),
        None => domain == pattern,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_path_reads_registry_and_expands_variables() {
        let output = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment\r\n    Path    REG_EXPAND_SZ    %SystemRoot%\\system32;C:\\Program Files\\Git\\cmd\r\n";
        let value = registry_value(output).unwrap();
        assert_eq!(value, r"%SystemRoot%\system32;C:\Program Files\Git\cmd");
        let lookup = |name: &str| (name == "SystemRoot").then(|| r"C:\Windows".to_owned());
        assert_eq!(
            expand_vars(&value, lookup),
            r"C:\Windows\system32;C:\Program Files\Git\cmd"
        );
        assert_eq!(
            expand_vars("50% off %NOPE% x", |_| None),
            "50% off %NOPE% x"
        );
        assert!(registry_value("ERROR: not found").is_none());
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn git_reads_pass_and_changes_need_confirmation() {
        assert_eq!(git_risky(&args(&["status", "--porcelain"])), Ok(false));
        assert_eq!(
            git_risky(&args(&["restore", "--staged", "a.php"])),
            Ok(false)
        );
        assert_eq!(git_risky(&args(&["restore", "a.php"])), Ok(true));
        assert_eq!(git_risky(&args(&["branch", "-D", "old"])), Ok(true));
        assert_eq!(git_risky(&args(&["push", "origin", "main"])), Ok(true));
        assert_eq!(git_risky(&args(&["commit", "-m", "x"])), Ok(true));
    }

    #[test]
    fn git_rejects_commands_and_options_that_run_programs() {
        assert!(git_risky(&args(&["config", "core.pager", "sh"])).is_err());
        assert!(git_risky(&args(&["fetch", "--upload-pack=touch /tmp/x"])).is_err());
        assert!(git_risky(&args(&["status", "-c", "core.fsmonitor=x"])).is_err());
        assert!(git_risky(&args(&["diff", "--output=/etc/x"])).is_err());
        assert!(git_risky(&args(&["daemon"])).is_err());
        assert!(git_risky(&args(&[])).is_err());
    }

    #[test]
    fn domains_match_exactly_or_by_wildcard() {
        assert_eq!(
            domain_of("https://API.github.com/repos/x"),
            Some("api.github.com".into())
        );
        assert!(matches("api.github.com", "api.github.com"));
        assert!(!matches("github.com", "api.github.com"));
        assert!(matches("*.gitlab.com", "gitlab.com"));
        assert!(matches("*.gitlab.com", "x.gitlab.com"));
        assert!(!matches("*.gitlab.com", "evilgitlab.com"));
    }

    #[test]
    fn shell_returns_output_and_code() {
        let out = shell(None, "echo hello").unwrap();
        assert_eq!(out["code"], 0);
        assert_eq!(out["stdout"].as_str().unwrap().trim(), "hello");
    }
}
