use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

const LATEST: &str = "https://api.github.com/repos/Jozef2J/tror/releases/latest";
const ALL: &str = "https://api.github.com/repos/Jozef2J/tror/releases?per_page=60";
const DOWNLOADS: &str = "https://github.com/Jozef2J/tror/releases/download/";
pub const PAGE: &str = "https://github.com/Jozef2J/tror/releases/latest";
pub const HELP: &str = "https://jozef2j.github.io/tror/";
pub const HELP_RU: &str = "https://jozef2j.github.io/tror/ru/";
pub const ISSUES: &str = "https://github.com/Jozef2J/tror/issues/new/choose";
const MAX_SIZE: u64 = 200 * 1024 * 1024;

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Latest {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: Vec<(String, String)>,
    pub file: Option<(String, String)>,
    pub sums: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Installer,
    Installed,
    Portable,
    Bundle,
    Page,
}

pub enum Event {
    Found(Release),
    Current,
    Failed(String),
    Ready(PathBuf, Kind),
}

pub fn parse_version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let mut out = [0; 3];
    for slot in &mut out {
        *slot = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

pub fn newer(found: &str, current: &str) -> bool {
    match (parse_version(found), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.parent()?.parent()?.parent()?;
    app.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"))
        .then(|| app.to_path_buf())
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(".tror-write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

fn managed(exe: &Path) -> bool {
    let path = exe.to_string_lossy().replace('\\', "/").to_lowercase();
    path.contains("/scoop/apps/")
        || path.contains("/cellar/")
        || [
            "/opt/homebrew/Caskroom/trorpad",
            "/usr/local/Caskroom/trorpad",
        ]
        .iter()
        .any(|dir| cfg!(target_os = "macos") && Path::new(dir).is_dir())
}

pub fn kind() -> Kind {
    if std::env::current_exe().is_ok_and(|exe| managed(&exe)) {
        return Kind::Page;
    }
    if cfg!(target_os = "macos") {
        return match bundle() {
            Some(app) if app.parent().is_some_and(writable) => Kind::Bundle,
            _ => Kind::Page,
        };
    }
    let Ok(exe) = std::env::current_exe() else {
        return Kind::Page;
    };
    let Some(dir) = exe.parent() else {
        return Kind::Page;
    };
    let writable = writable(dir);
    let installed = cfg!(windows) && dir.join("unins000.exe").is_file();
    let renamed = exe
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("trorpad.exe"));
    match (installed, writable, renamed) {
        (true, true, true) => Kind::Installed,
        (true, _, _) => Kind::Installer,
        (false, true, _) => Kind::Portable,
        (false, false, _) => Kind::Page,
    }
}

fn asset_name(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Page => None,
        Kind::Installer => Some("trorpad-setup.exe"),
        Kind::Installed => Some("trorpad.exe"),
        Kind::Bundle => Some("TrorPad-macos.zip"),
        Kind::Portable if cfg!(windows) => Some("trorpad.exe"),
        Kind::Portable => Some("trorpad-linux-x86_64"),
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .timeout_connect(Some(std::time::Duration::from_secs(15)))
        .user_agent(concat!("trorpad/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    agent()
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

fn release_of(json: &str, kind: Kind) -> Result<Release, String> {
    let latest: Latest = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let trusted = |asset: &Asset| asset.browser_download_url.starts_with(DOWNLOADS);
    let pick = |name: &str| {
        latest
            .assets
            .iter()
            .find(|a| a.name == name && trusted(a))
            .map(|a| a.browser_download_url.clone())
    };
    Ok(Release {
        version: latest.tag_name.trim_start_matches('v').to_owned(),
        notes: vec![(
            latest.tag_name.trim_start_matches('v').to_owned(),
            latest.body.clone(),
        )],
        file: asset_name(kind).and_then(|name| Some((name.to_owned(), pick(name)?))),
        sums: pick("SHA256SUMS"),
    })
}

fn missed(json: &str, current: &str, latest: &str) -> Vec<(String, String)> {
    let Ok(all) = serde_json::from_str::<Vec<Latest>>(json) else {
        return Vec::new();
    };
    let mut found: Vec<(String, String)> = all
        .into_iter()
        .map(|r| (r.tag_name.trim_start_matches('v').to_owned(), r.body))
        .filter(|(v, _)| newer(v, current) && !newer(v, latest))
        .collect();
    found.sort_by_key(|(v, _)| std::cmp::Reverse(parse_version(v)));
    found
}

fn get_json(url: &str) -> Result<String, String> {
    agent()
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())
        .and_then(|mut r| r.body_mut().read_to_string().map_err(|e| e.to_string()))
}

pub fn check() -> Receiver<Event> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let result = get_json(LATEST).and_then(|json| release_of(&json, kind()));
        let current = env!("CARGO_PKG_VERSION");
        let _ = tx.send(match result {
            Ok(mut release) if newer(&release.version, current) => {
                if let Ok(json) = get_json(ALL) {
                    let all = missed(&json, current, &release.version);
                    if !all.is_empty() {
                        release.notes = all;
                    }
                }
                Event::Found(release)
            }
            Ok(_) => Event::Current,
            Err(e) => Event::Failed(e),
        });
    });
    rx
}

fn expected_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (sum, file) = line.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name && sum.len() == 64)
            .then(|| sum.to_ascii_lowercase())
    })
}

fn fetch(release: &Release, kind: Kind) -> Result<PathBuf, String> {
    let target = match kind {
        Kind::Installer => {
            std::env::temp_dir().join(format!("trorpad-setup-{}.exe", release.version))
        }
        Kind::Bundle => std::env::temp_dir().join(format!("trorpad-{}.zip", release.version)),
        _ => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            exe.with_extension("new")
        }
    };
    fetch_to(release, &target)
}

fn fetch_to(release: &Release, target: &Path) -> Result<PathBuf, String> {
    let (name, url) = release
        .file
        .as_ref()
        .ok_or(tr!("в выпуске нет файла для этой системы"))?;
    let sums_url = release
        .sums
        .as_ref()
        .ok_or(tr!("в выпуске нет файла контрольных сумм"))?;
    let agent = agent();
    let sums = agent
        .get(sums_url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let expected = expected_sum(&sums, name).ok_or(tr!("нет контрольной суммы для файла"))?;
    let mut data = Vec::new();
    agent
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .as_reader()
        .take(MAX_SIZE)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    let actual: String = Sha256::digest(&data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual != expected {
        return Err(tr!("контрольная сумма скачанного файла не совпала").into());
    }
    std::fs::write(target, &data).map_err(|e| e.to_string())?;
    Ok(target.to_path_buf())
}

pub fn download(release: Release) -> Receiver<Event> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let kind = kind();
        let _ = tx.send(match fetch(&release, kind) {
            Ok(path) => Event::Ready(path, kind),
            Err(e) => Event::Failed(e),
        });
    });
    rx
}

pub fn swap(exe: &Path, fresh: &Path) -> Result<(), String> {
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(fresh, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(e.to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(exe, std::fs::Permissions::from_mode(0o755));
    }
    Ok(())
}

pub fn swap_bundle(app: &Path, fresh: &Path) -> Result<(), String> {
    let old = app.with_extension("app-old");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(app, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(fresh, app) {
        let _ = std::fs::rename(&old, app);
        return Err(e.to_string());
    }
    Ok(())
}

fn apply_bundle(zip: &Path) -> Result<(), String> {
    let app = bundle().ok_or(tr!("программа запущена не из TrorPad.app"))?;
    let parent = app.parent().ok_or(tr!("неверный путь"))?;
    let unpacked = parent.join(".trorpad-update");
    let _ = std::fs::remove_dir_all(&unpacked);
    let status = std::process::Command::new("ditto")
        .arg("-x")
        .arg("-k")
        .arg(zip)
        .arg(&unpacked)
        .status()
        .map_err(|e| e.to_string())?;
    let fresh = unpacked.join("TrorPad.app");
    if !status.success() || !fresh.join("Contents/MacOS/trorpad").is_file() {
        let _ = std::fs::remove_dir_all(&unpacked);
        return Err(tr!("архив обновления повреждён").into());
    }
    let result = swap_bundle(&app, &fresh);
    let _ = std::fs::remove_dir_all(&unpacked);
    let _ = std::fs::remove_file(zip);
    result
}

pub fn apply(path: &Path, version: &str) -> Result<(), String> {
    if kind() == Kind::Bundle {
        return apply_bundle(path);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    swap(&exe, path)?;
    if in_setup_dir(&exe) {
        registry_version(version);
    }
    Ok(())
}

fn in_setup_dir(exe: &Path) -> bool {
    cfg!(windows)
        && exe
            .parent()
            .is_some_and(|d| d.join("unins000.exe").is_file())
}

#[cfg(windows)]
fn registry_version(version: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("reg")
        .args([
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{8F3B6C1E-5C0A-4E4B-9A55-7A6B1C0D2E11}_is1",
            "/v",
            "DisplayVersion",
            "/d",
            version,
            "/f",
        ])
        .creation_flags(0x0800_0000)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(windows))]
fn registry_version(_version: &str) {}

pub fn notes(text: &str, english: bool) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    let mut open = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("Co-Authored-By:")
            || line.starts_with("Claude-Session:")
            || line.starts_with('🤖')
            || line.contains("claude.ai/code")
        {
            continue;
        }
        if line.is_empty() {
            open = false;
            continue;
        }
        if let Some(item) = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("• "))
        {
            out.push((true, item.trim().to_owned()));
            open = true;
        } else if open && let Some(last) = out.last_mut() {
            last.1.push(' ');
            last.1.push_str(line);
        } else {
            out.push((false, line.to_owned()));
            open = out.len() > 1;
        }
    }
    let cyrillic = |s: &str| s.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c));
    let title = |(bullet, s): &(bool, String)| {
        !bullet
            && s.strip_prefix("TrorPad ")
                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
    };
    let split = out
        .iter()
        .position(|(_, s)| cyrillic(s))
        .filter(|&at| out[..at].iter().any(|(_, s)| !s.is_empty() && !cyrillic(s)) && at > 0)
        .map(|at| {
            if at > 0 && title(&out[at - 1]) {
                at - 1
            } else {
                at
            }
        });
    let mut half = match split {
        Some(at) if english => out[..at].to_vec(),
        Some(at) => out[at..].to_vec(),
        None => out,
    };
    half.retain(|line| !title(line));
    half
}

pub fn run_setup(path: &Path) -> Result<(), String> {
    std::process::Command::new(path)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn restart() -> Result<(), String> {
    if cfg!(target_os = "macos")
        && let Some(app) = bundle()
    {
        return std::process::Command::new("open")
            .arg("-n")
            .arg(app)
            .arg("--args")
            .arg(crate::system::instance::RESTART)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe)
        .arg(crate::system::instance::RESTART)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old"));
    }
    if let Some(app) = bundle() {
        let _ = std::fs::remove_dir_all(app.with_extension("app-old"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_manager_installs_are_not_self_updated() {
        assert!(managed(Path::new(
            r"C:\Users\a\scoop\apps\trorpad\current\trorpad.exe"
        )));
        assert!(managed(Path::new(
            "/home/linuxbrew/.linuxbrew/Cellar/trorpad/0.30.1/bin/trorpad"
        )));
        assert!(!managed(Path::new(r"C:\Program Files\TrorPad\trorpad.exe")));
        assert!(!managed(Path::new("/home/a/bin/trorpad")));
    }

    #[test]
    fn notes_join_wrapped_lines_and_drop_attribution() {
        let text = "0.17.0: title\n\nFirst para\ncontinues.\n\n- one\n  more\n- two\n\nCo-Authored-By: X\nClaude-Session: https://claude.ai/code/x\n";
        assert_eq!(
            notes(text, true),
            vec![
                (false, "0.17.0: title".into()),
                (false, "First para continues.".into()),
                (true, "one more".into()),
                (true, "two".into()),
            ]
        );
    }

    #[test]
    fn notes_show_only_the_interface_language() {
        let text = "TrorPad 0.32.0\n\nPlugin API 3.\n\n- Git\n  commands.\n- Secrets.\n\nTrorPad 0.32.0\n\nAPI плагинов 3.\n\n- Git\n  команды.\n- Секреты.\n\nCo-Authored-By: X\n";
        assert_eq!(
            notes(text, true),
            vec![
                (false, "Plugin API 3.".into()),
                (true, "Git commands.".into()),
                (true, "Secrets.".into()),
            ]
        );
        assert_eq!(
            notes(text, false),
            vec![
                (false, "API плагинов 3.".into()),
                (true, "Git команды.".into()),
                (true, "Секреты.".into()),
            ]
        );
        assert_eq!(notes("Только русский.\n- пункт\n", true).len(), 2);
    }

    #[test]
    #[ignore]
    fn live_latest_release_downloads_and_matches_its_checksum() {
        let json = agent()
            .get(LATEST)
            .call()
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap();
        let release = release_of(&json, Kind::Portable).unwrap();
        assert!(parse_version(&release.version).is_some());
        let dir = std::env::temp_dir().join(format!("tror-live-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = fetch_to(&release, &dir.join("tror.new")).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 1_000_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_of_every_missed_version_are_collected() {
        let json = r#"[{"tag_name":"v0.42.0","body":"c"},{"tag_name":"v0.40.0","body":"a"},
            {"tag_name":"v0.43.0","body":"later"},{"tag_name":"v0.41.0","body":"b"},
            {"tag_name":"v0.39.0","body":"old"}]"#;
        let got = missed(json, "0.39.0", "0.42.0");
        let versions: Vec<&str> = got.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(versions, ["0.42.0", "0.41.0", "0.40.0"]);
        assert_eq!(got[2].1, "a");
        assert!(missed("not json", "0.1.0", "0.2.0").is_empty());
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(newer("v0.16.0", "0.15.1"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(!newer("0.15.1", "0.15.1"));
        assert!(!newer("0.15.0", "0.15.1"));
        assert!(!newer("latest", "0.15.1"));
        assert!(!newer("1.2", "0.15.1"));
    }

    #[test]
    fn only_assets_from_the_project_releases_are_accepted() {
        let json = r#"{"tag_name":"v9.0.0","body":"notes","assets":[
            {"name":"trorpad-setup.exe","browser_download_url":"https://evil.example/trorpad-setup.exe"},
            {"name":"SHA256SUMS","browser_download_url":"https://github.com/Jozef2J/tror/releases/download/v9.0.0/SHA256SUMS"}]}"#;
        let release = release_of(json, Kind::Installer).unwrap();
        assert_eq!(release.version, "9.0.0");
        assert_eq!(release.file, None);
        assert!(release.sums.is_some());
        let good = json.replace(
            "https://evil.example/",
            "https://github.com/Jozef2J/tror/releases/download/v9.0.0/",
        );
        assert!(release_of(&good, Kind::Installer).unwrap().file.is_some());
        assert_eq!(release_of(&good, Kind::Page).unwrap().file, None);
    }

    #[test]
    fn checksum_line_is_found_by_exact_name() {
        let sum = "a".repeat(64);
        let sums = format!(
            "{}  tror.exe.sig\n{sum}  tror.exe\nshort  tror-setup.exe\n",
            "b".repeat(64)
        );
        assert_eq!(expected_sum(&sums, "tror.exe"), Some(sum));
        assert_eq!(expected_sum(&sums, "tror-setup.exe"), None);
        assert_eq!(expected_sum(&sums, "other"), None);
    }

    #[test]
    fn swap_bundle_replaces_the_app_folder() {
        let dir = std::env::temp_dir().join(format!("tror-bundle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = dir.join("TrorPad.app");
        let fresh = dir.join("new/TrorPad.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::create_dir_all(fresh.join("Contents/MacOS")).unwrap();
        std::fs::write(app.join("Contents/MacOS/trorpad"), "old").unwrap();
        std::fs::write(fresh.join("Contents/MacOS/trorpad"), "new").unwrap();
        swap_bundle(&app, &fresh).unwrap();
        assert_eq!(
            std::fs::read_to_string(app.join("Contents/MacOS/trorpad")).unwrap(),
            "new"
        );
        assert!(dir.join("TrorPad.app-old/Contents/MacOS/trorpad").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn swap_replaces_the_program_and_keeps_the_old_copy() {
        let dir = std::env::temp_dir().join(format!("tror-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("tror.exe");
        std::fs::write(&exe, b"old").unwrap();
        std::fs::write(dir.join("tror.new"), b"new").unwrap();
        swap(&exe, &dir.join("tror.new")).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("tror.old")).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
