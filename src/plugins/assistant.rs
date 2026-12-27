use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Scope {
    Question,
    Selection,
    File,
    Insert,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Question => tr!("Без кода"),
            Self::Selection => tr!("Выделение"),
            Self::File => tr!("Файл целиком"),
            Self::Insert => tr!("Вставка в редактор"),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Permit {
    pub profile: Option<String>,
    pub production: bool,
    pub scope: Option<Scope>,
    pub enabled: bool,
    pub document: Option<(u64, u64, (usize, usize))>,
    pub generation: u64,
}

pub struct Preview {
    pub permit: Permit,
    pub destination: String,
    pub model: String,
    pub body: String,
    pub masked: usize,
    pub messages: Vec<(String, String)>,
}

pub fn mask(text: &str) -> String {
    static KEYS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?ix)
    (?P<head>\b(?:[\w.-]*[_\-.])?(?:api[_-]?key|access[_-]?key|secret[_-]?key|password|passwd|pwd|token|secret|authorization|cookie|private[_-]?key|client[_-]?secret|auth[_-]?token|access[_-]?token|refresh[_-]?token)\b["']?[\x20\t]*(?:=>|=|:)[\x20\t]*)
    (?:\[REDACTED\]|"(?:\\.|[^"\\\r\n])*"|'(?:\\.|[^'\\\r\n])*'|(?:bearer[\x20\t]+|basic[\x20\t]+)?[^\s,;}\]&]+)
    "#).unwrap()
    });
    static VALUES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)|\{secret:[^}]*\}|\b(?:sk-[a-zA-Z0-9_-]{12,}|gh[pousr]_[a-zA-Z0-9_]{12,}|github_pat_[a-zA-Z0-9_]{12,}|AKIA[A-Z0-9]{16})\b|\bbearer[\x20\t]+[^\s,;]+|[a-z][a-z0-9+.-]*://[^\s/@]+:[^\s/@]+@").unwrap()
    });
    let clean = VALUES.replace_all(text, "[REDACTED]");
    KEYS.replace_all(&clean, "${head}[REDACTED]").into_owned()
}

fn invalid() -> String {
    tr!("Запрос ассистента заблокирован. Проверьте профиль и содержимое.").into()
}

#[derive(Default)]
pub struct Turns(VecDeque<[u8; 32]>);
fn fingerprint(permit: &Permit, url: &str, user: &str, answer: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in [
        permit.profile.as_deref().unwrap_or_default(),
        url,
        user,
        answer,
    ] {
        hasher.update(part.len().to_le_bytes());
        hasher.update(part.as_bytes())
    }
    hasher.update([
        permit.production as u8,
        permit.scope.map_or(0, |s| s as u8 + 1),
    ]);
    hasher.finalize().into()
}
impl Turns {
    pub fn remember(&mut self, permit: &Permit, url: &str, user: &str, response: &Value) {
        if response["status"] != 200 {
            return;
        }
        let Some(body) = response["body"]
            .as_str()
            .and_then(|b| serde_json::from_str::<Value>(b).ok())
        else {
            return;
        };
        let answer = if let Some(blocks) = body["content"].as_array() {
            blocks
                .iter()
                .filter_map(|b| b["text"].as_str())
                .collect::<String>()
        } else {
            body["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        if !answer.is_empty() {
            self.0.push_back(fingerprint(permit, url, user, &answer));
            if self.0.len() > 128 {
                self.0.pop_front();
            }
        }
    }

    pub fn preview(&self, permit: &Permit, url: &str, raw: &str) -> Result<Preview, String> {
        if !permit.enabled
            || !matches!(
                permit.scope,
                Some(Scope::Question | Scope::Selection | Scope::File)
            )
            || (permit.production && permit.scope == Some(Scope::File))
            || raw.len() > 4 * 1024 * 1024
        {
            return Err(invalid());
        }
        let mut data: Value = serde_json::from_str(raw).map_err(|_| invalid())?;
        let model = data["model"].as_str().ok_or_else(invalid)?.to_owned();
        if model.is_empty()
            || model.len() > 256
            || mask(&model) != model
            || model.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        let mut messages = Vec::new();
        if let Some(system) = data.get_mut("system") {
            let text = mask(system.as_str().ok_or_else(invalid)?);
            messages.push(("system".into(), text.clone()));
            *system = Value::String(text);
        }
        let list = data["messages"].as_array_mut().ok_or_else(invalid)?;
        if list.is_empty() || list.len() > 64 || list.last().is_none_or(|m| m["role"] != "user") {
            return Err(invalid());
        }
        let start = usize::from(list[0]["role"] == "system");
        let mut first = list.len() - 1;
        while first >= start + 2 {
            let question = &list[first - 2];
            let reply = &list[first - 1];
            if question["role"] != "user" || reply["role"] != "assistant" {
                break;
            }
            let hash = fingerprint(
                permit,
                url,
                question["content"].as_str().ok_or_else(invalid)?,
                reply["content"].as_str().ok_or_else(invalid)?,
            );
            if !self.0.contains(&hash) {
                break;
            }
            first -= 2;
        }
        list.drain(start..first);
        for m in list {
            let role = m["role"].as_str().ok_or_else(invalid)?.to_owned();
            let text = mask(m["content"].as_str().ok_or_else(invalid)?);
            m["content"] = Value::String(text.clone());
            if m.as_object().is_none_or(|o| o.len() != 2) {
                return Err(invalid());
            }
            messages.push((role, text))
        }
        if !data.as_object().is_some_and(|o| {
            o.iter().all(|(k, v)| match k.as_str() {
                "system" | "messages" | "model" => true,
                "max_tokens" | "max_completion_tokens" => v.is_u64(),
                "stream" => v == false,
                _ => false,
            })
        }) {
            return Err(invalid());
        }
        let body = data.to_string();
        let masked = body.matches("[REDACTED]").count();
        Ok(Preview {
            permit: permit.clone(),
            destination: url.into(),
            model,
            body,
            masked,
            messages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn assistant_masks_before_storage_and_preview() {
        for value in [
            r#"$token = 'xyz foo';"#,
            r#"{"API_KEY":"xyz foo"}"#,
            "PASSWORD=xyz",
            "Authorization: Bearer xyz",
            "token=xyz&lang=en",
            "postgres://user:xyz@localhost:5432",
            "-----BEGIN RSA PRIVATE KEY-----\nxyz\n-----END RSA PRIVATE KEY-----",
            "{secret:xyz}",
        ] {
            let filtered = mask(value);
            assert!(!filtered.contains("xyz"), "{filtered}");
            assert!(filtered.contains("[REDACTED]"));
            assert_eq!(filtered, mask(&filtered));
        }
        assert_eq!(mask("let count = 10;"), "let count = 10;");
    }
    #[test]
    fn assistant_only_reuses_verified_turns_from_same_profile_and_scope() {
        let mut turns = Turns::default();
        let mut permit = Permit {
            profile: Some("stage".into()),
            enabled: true,
            scope: Some(Scope::Selection),
            document: None,
            generation: 0,
            production: false,
        };
        let url = "https://example.test/v1/messages";
        let data=json!({"model":"example","system":"api_key = xyz","messages":[{"role":"user","content":"first"},{"role":"assistant","content":"reply"},{"role":"user","content":"second"}]}).to_string();
        let resp = json!({"status":200,"body":json!({"content":[{"text":"reply"}]}).to_string()});
        turns.remember(&permit, url, "first", &resp);
        let same = turns.preview(&permit, url, &data).unwrap();
        assert_eq!(same.messages.len(), 4);
        assert!(same.body.contains("first"));
        assert!(!same.body.contains("xyz"));
        for changed in [url.to_owned() + "/other", url.into()] {
            if changed == url {
                permit.profile = Some("shop".into())
            }
            let p = turns.preview(&permit, &changed, &data).unwrap();
            assert!(!p.body.contains("first") && !p.body.contains("reply"))
        }
        permit.profile = Some("stage".into());
        permit.scope = Some(Scope::Question);
        assert!(
            !turns
                .preview(&permit, url, &data)
                .unwrap()
                .body
                .contains("first")
        );
        permit.production = true;
        permit.scope = Some(Scope::File);
        assert!(turns.preview(&permit, url, &data).is_err());
        permit.enabled = false;
        permit.scope = Some(Scope::Selection);
        assert!(turns.preview(&permit, url, &data).is_err());
    }
}
