use super::gate::{self, Verdict};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Allow,
    Ask,
    Block,
    Session,
}

impl Rule {
    pub fn label(self) -> &'static str {
        match self {
            Self::Allow => tr!("Разрешено"),
            Self::Ask => tr!("По запросу"),
            Self::Block => tr!("Запрещено"),
            Self::Session => tr!("На сеанс"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Set(Rule),
    Reset,
    Once,
    Cancel,
}
impl Decision {
    pub fn label(self) -> &'static str {
        match self {
            Self::Set(r) => r.label(),
            Self::Reset => tr!("Правило сброшено"),
            Self::Once => tr!("Один раз"),
            Self::Cancel => tr!("Отменено"),
        }
    }
}
#[derive(Clone)]
pub struct Entry {
    pub time: i64,
    pub plugin: String,
    pub domain: String,
    pub decision: Decision,
}

type Rules = BTreeMap<String, Rule>;
#[derive(Default)]
struct State {
    temporary: BTreeSet<(PathBuf, String)>,
    log: VecDeque<Entry>,
}
#[derive(Clone, Default)]
pub struct Access {
    state: Arc<Mutex<State>>,
    revision: Arc<AtomicU64>,
}

fn invalid() -> String {
    tr!("Не удалось прочитать правила доступа. Запрос заблокирован.").into()
}

fn normalized(s: &str) -> String {
    s.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn read(dir: &Path) -> Result<Rules, String> {
    let path = dir.join("grants.json");
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Rules::new()),
        Ok(m) if m.is_file() && m.len() <= 1024 * 1024 => m,
        _ => return Err(invalid()),
    };
    let raw = std::fs::read(path).map_err(|_| invalid())?;
    if raw.len() as u64 != meta.len() {
        return Err(invalid());
    }
    let values: BTreeMap<String, Value> = serde_json::from_slice(&raw).map_err(|_| invalid())?;
    let mut rules = Rules::new();
    for (key, value) in values {
        let rule = match value {
            Value::Bool(true) => Rule::Allow,
            Value::Bool(false) => Rule::Block,
            Value::String(s) if s == "ask" => Rule::Ask,
            _ => return Err(invalid()),
        };
        let domain = normalized(&key);
        if domain.is_empty() || rules.insert(domain, rule).is_some() {
            return Err(invalid());
        }
    }
    Ok(rules)
}

fn save(dir: &Path, rules: &Rules) -> Result<(), String> {
    let mut values = BTreeMap::new();
    for (key, value) in rules {
        let v = match value {
            Rule::Allow => Value::Bool(true),
            Rule::Block => Value::Bool(false),
            Rule::Ask => Value::from("ask"),
            Rule::Session => return Err(invalid()),
        };
        values.insert(key, v);
    }
    let bytes = serde_json::to_vec_pretty(&values).map_err(|e| e.to_string())?;
    if bytes.len() > 1024 * 1024 {
        return Err(invalid());
    }
    crate::text::document::write_safely(&dir.join("grants.json"), &bytes).map_err(|e| e.to_string())
}

fn effective(rules: &Rules, declared: &[String], domain: &str) -> Rule {
    if let Some(r) = rules.get(domain) {
        return *r;
    }
    if let Some((_, r)) = rules
        .iter()
        .filter(|(k, _)| k.starts_with("*.") && gate::matches(k, domain))
        .max_by_key(|(k, _)| k.len())
    {
        return *r;
    }
    if declared.iter().any(|d| gate::matches(d, domain)) {
        Rule::Allow
    } else {
        Rule::Ask
    }
}

pub struct Row {
    pub domain: String,
    pub declared: bool,
    pub rule: Rule,
    pub custom: bool,
}
impl State {
    fn change(
        &mut self,
        dir: &Path,
        name: &str,
        domain: &str,
        decision: Decision,
    ) -> Result<(), String> {
        if matches!(decision, Decision::Set(_) | Decision::Reset) {
            let mut rules = read(dir)?;
            if decision != Decision::Set(Rule::Session) {
                if let Decision::Set(r) = decision {
                    rules.insert(domain.into(), r);
                } else {
                    rules.remove(domain);
                }
                save(dir, &rules)?;
            }
            self.temporary
                .retain(|(p, d)| p != dir || !gate::matches(domain, d));
            if decision == Decision::Set(Rule::Session) {
                self.temporary.insert((dir.into(), domain.into()));
            }
        }
        self.log.push_front(Entry {
            time: chrono::Utc::now().timestamp(),
            plugin: name.into(),
            domain: domain.into(),
            decision,
        });
        self.log.truncate(100);
        Ok(())
    }
    fn rule(&self, dir: &Path, rules: &Rules, declared: &[String], domain: &str) -> Rule {
        let r = effective(rules, declared, domain);
        if r == Rule::Ask && self.temporary.contains(&(dir.into(), domain.into())) {
            Rule::Session
        } else {
            r
        }
    }
}

impl Access {
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }
    pub(super) fn refresh(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }
    pub(super) fn removed(&self, path: &Path) {
        if let Ok(mut state) = self.state.lock() {
            state.temporary.retain(|(p, _)| p != path);
        }
        self.refresh()
    }
    pub fn list(&self, dir: &Path, declared: &[String]) -> Result<Vec<Row>, String> {
        let state = self.state.lock().map_err(|_| invalid())?;
        let rules = read(dir)?;
        let names: BTreeSet<_> = declared.iter().map(|s| normalized(s)).collect();
        let mut all = names.clone();
        all.extend(rules.keys().cloned());
        all.extend(
            state
                .temporary
                .iter()
                .filter(|(p, _)| p == dir)
                .map(|(_, d)| d.clone()),
        );
        Ok(all
            .into_iter()
            .map(|domain| {
                let rule = state.rule(dir, &rules, declared, &domain);
                Row {
                    declared: names.contains(&domain),
                    custom: rules.contains_key(&domain) || rule == Rule::Session,
                    domain,
                    rule,
                }
            })
            .collect())
    }
    pub fn journal(&self) -> Vec<Entry> {
        self.state
            .lock()
            .map(|s| s.log.iter().cloned().collect())
            .unwrap_or_default()
    }
    pub fn clear(&self) {
        if let Ok(mut s) = self.state.lock() {
            s.log.clear();
        }
        self.refresh()
    }
    pub fn edit(
        &self,
        dir: &Path,
        name: &str,
        domain: &str,
        decision: Decision,
    ) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| invalid())?;
        state.change(dir, name, domain, decision)?;
        self.refresh();
        Ok(())
    }
    pub(super) fn authorize(
        &self,
        dir: &Path,
        name: &str,
        declared: &[String],
        domain: &str,
        ask: impl FnOnce() -> Result<Verdict, String>,
    ) -> Result<(), String> {
        let blocked = || {
            tf!(
                "Доступ к {domain} запрещён. Проверьте раздел «Доступ плагинов».",
                "Access to {domain} is denied. Check Plugin access."
            )
        };
        {
            let state = self.state.lock().map_err(|_| invalid())?;
            match state.rule(dir, &read(dir)?, declared, domain) {
                Rule::Allow | Rule::Session => return Ok(()),
                Rule::Block => return Err(blocked()),
                Rule::Ask => {}
            }
        }
        let decision = match ask()? {
            Verdict::Allow => Decision::Once,
            Verdict::Always => Decision::Set(Rule::Allow),
            Verdict::Block => Decision::Set(Rule::Block),
            Verdict::Session => Decision::Set(Rule::Session),
            Verdict::Deny => Decision::Cancel,
        };
        let mut state = self.state.lock().map_err(|_| invalid())?;
        if state.rule(dir, &read(dir)?, declared, domain) != Rule::Ask {
            return Err(tr!("Правила доступа изменились. Повторите запрос.").into());
        }
        state.change(dir, name, domain, decision)?;
        self.refresh();
        match decision {
            Decision::Cancel => Err(tr!("отклонено пользователем").into()),
            Decision::Set(Rule::Block) => Err(blocked()),
            _ => Ok(()),
        }
    }
}
