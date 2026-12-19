use super::Package;
use serde::Deserialize;
use std::sync::mpsc::{Receiver, channel};

pub const URL: &str = "https://raw.githubusercontent.com/Jozef2J/trorpad-plugins/main/catalog.json";
pub const PAGE: &str = "https://github.com/Jozef2J/trorpad-plugins";

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    pub download: String,
    pub sha256: String,
    #[serde(default)]
    permissions: Vec<String>,
    #[serde(default)]
    domains: Vec<String>,
    #[serde(default)]
    description: String,
    #[serde(default)]
    description_ru: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    homepage: String,
    #[serde(default)]
    pub reviewed: bool,
    #[serde(default)]
    pub revoked: bool,
}

#[derive(Deserialize)]
struct Catalog {
    plugins: Vec<Entry>,
}

impl Entry {
    pub fn author(&self) -> &str {
        self.author.trim()
    }

    pub fn permissions(&self) -> &[String] {
        &self.permissions
    }

    pub fn domains(&self) -> &[String] {
        &self.domains
    }

    pub fn description(&self) -> &str {
        if crate::i18n::english() || self.description_ru.is_empty() {
            &self.description
        } else {
            &self.description_ru
        }
    }

    pub fn open_guide(&self) {
        if self.homepage.starts_with("https://") {
            let _ = crate::text::preview::open_url(&self.homepage);
        }
    }

    pub fn has_guide(&self) -> bool {
        self.homepage.starts_with("https://")
    }

    pub fn newer_than(&self, installed: &str) -> bool {
        let parts = |v: &str| -> Vec<u64> {
            v.trim_start_matches('v')
                .split(['.', '-'])
                .map(|p| p.parse().unwrap_or(0))
                .collect()
        };
        parts(&self.version) > parts(installed)
    }

    pub fn download(&self) -> Receiver<Result<Package, String>> {
        let (tx, rx) = channel();
        let entry = self.clone();
        std::thread::spawn(move || {
            let _ = tx.send(fetch_archive(&entry));
        });
        rx
    }
}

pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    serde_json::from_str::<Catalog>(text)
        .map(|c| c.plugins)
        .map_err(|e| e.to_string())
}

pub fn load() -> Receiver<Result<Vec<Entry>, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let result = crate::system::update::get_bytes(URL, 4 << 20)
            .and_then(|bytes| parse(&String::from_utf8_lossy(&bytes)));
        let _ = tx.send(result);
    });
    rx
}

fn fetch_archive(entry: &Entry) -> Result<Package, String> {
    use sha2::Digest;
    if !entry.download.starts_with("https://") {
        return Err(tr!("адрес должен начинаться с https://").into());
    }
    let bytes = crate::system::update::get_bytes(&entry.download, 64 << 20)?;
    let digest: String = sha2::Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !digest.eq_ignore_ascii_case(entry.sha256.trim()) {
        return Err(tr!("контрольная сумма архива не совпадает с каталогом").into());
    }
    let package = Package::read(crate::files::unzip_bytes(&bytes)?)?;
    if package.manifest.id != entry.id || package.manifest.version != entry.version {
        return Err(tf!(
            "Плагин или версия в архиве не соответствует каталогу: {}",
            "The plugin or version in the archive does not match the catalog: {}",
            entry.id
        ));
    }
    Ok(package)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_parses_and_compares_versions() {
        let list = parse(r#"{"version":1,"plugins":[{"id":"git","name":"Git","version":"1.2.0","download":"https://x/g.zip","sha256":"ab","permissions":["git"],"description":"Git panel","description_ru":"Панель Git","reviewed":true,"extra":1}]}"#).unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].reviewed && !list[0].revoked);
        assert!(list[0].newer_than("1.1.9"));
        assert!(list[0].newer_than("1.2"));
        assert!(!list[0].newer_than("1.2.0"));
        assert!(!list[0].newer_than("1.10.0"));
        assert!(parse("{}").is_err());
    }

    #[test]
    #[ignore]
    fn live_catalog_downloads_verified_archives() {
        let list = load().recv().unwrap().unwrap();
        for entry in list.iter().filter(|e| !e.revoked) {
            let manifest = entry.download().recv().unwrap().unwrap().manifest;
            assert_eq!(
                (manifest.id.as_str(), manifest.version.as_str()),
                (entry.id.as_str(), entry.version.as_str())
            );
        }
        let git = list
            .iter()
            .find(|e| e.id == "git")
            .expect("git in the catalog");
        let manifest = git.download().recv().unwrap().unwrap().manifest;
        assert_eq!(
            (manifest.id.as_str(), manifest.version.as_str()),
            ("git", git.version.as_str())
        );
        let mut broken = git.clone();
        broken.sha256 = "00".repeat(32);
        assert!(
            broken
                .download()
                .recv()
                .unwrap()
                .unwrap_err()
                .contains("сумма")
        );
    }
}
