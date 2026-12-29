use super::*;
use std::collections::BTreeMap;

pub(crate) type Selection = BTreeMap<String, BTreeMap<usize, String>>;

pub(crate) struct Batch {
    plan: Plan,
    pub rows: Vec<(String, usize, String, String)>,
    conflicts: Vec<String>,
    pub count: usize,
}

type Change = (usize, String, String);

fn transform(
    data: &[u8],
    lines: &BTreeMap<usize, String>,
    pattern: &regex::Regex,
    replacement: &str,
    budget: usize,
) -> Result<(Vec<u8>, Vec<Change>, usize)> {
    let source = std::str::from_utf8(data).map_err(|_| invalid())?;
    if source.contains('\0') || lines.is_empty() || pattern.is_match("") {
        return Err(invalid());
    }
    let mut out = String::new();
    let mut diff = Vec::new();
    let mut count = 0;
    for (n, original) in source.split_inclusive('\n').enumerate() {
        let line = original.trim_end_matches(['\n', '\r']);
        if let Some(snapshot) = lines.get(&(n + 1)) {
            if line.trim().chars().take(200).ne(snapshot.chars()) || !pattern.is_match(line) {
                return Err(invalid());
            }
            let start = out.len();
            let mut last = 0;
            for hit in pattern.find_iter(line) {
                if out.len() + hit.start() - last + replacement.len() > budget {
                    return Err(invalid());
                }
                out.push_str(&line[last..hit.start()]);
                out.push_str(replacement);
                last = hit.end();
                count += 1;
            }
            out.push_str(&line[last..]);
            diff.push((n + 1, line.to_owned(), out[start..].to_owned()));
            out.push_str(&original[line.len()..]);
        } else {
            out.push_str(original);
        }
        if out.len() > budget {
            return Err(invalid());
        }
    }
    if diff.len() != lines.len() || out == source {
        return Err(invalid());
    }
    Ok((out.into_bytes(), diff, count))
}

impl Batch {
    pub(crate) fn conflicts(&self) -> impl ExactSizeIterator<Item = &str> {
        self.conflicts.iter().map(String::as_str)
    }

    pub fn prepare(
        target: Endpoint,
        selection: Selection,
        needle: String,
        case: bool,
        replacement: String,
    ) -> Result<Self> {
        if selection.is_empty()
            || selection.len() > 64
            || needle.is_empty()
            || replacement.contains('\0')
        {
            return Err(tr!("Выберите от 1 до 64 файлов.").into());
        }
        let re = crate::text::search::pattern(&needle, false, case, false)?;
        let mut names = HashSet::new();
        if selection.keys().any(|p| !names.insert(p.to_lowercase())) {
            return Err(invalid());
        }
        let mut connection = target.open()?;
        let mut budget = TOTAL;
        let mut items = Vec::new();
        let mut conflicts = Vec::new();
        let mut rows = Vec::new();
        let mut count = 0;
        for (path, lines) in selection {
            let old = match connection.file(&path, budget.min(MAX)) {
                Ok(Some(bytes)) => bytes,
                _ => {
                    conflicts.push(path);
                    continue;
                }
            };
            let limit = (budget - old.len()).min(MAX);
            let Ok((new, changes, n)) = transform(&old, &lines, &re, &replacement, limit) else {
                conflicts.push(path);
                continue;
            };
            budget -= old.len() + new.len();
            count += n;
            rows.extend(
                changes
                    .into_iter()
                    .map(|(line, a, b)| (path.clone(), line, a, b)),
            );
            items.push(Item {
                path,
                old: Some(old),
                new,
                selected: true,
                ..Default::default()
            });
        }
        let title = format!("{} · {}", tr!("Замена на сайте"), target.description());
        let plan = Plan {
            target,
            source: None,
            title,
            id: String::new(),
            items,
            step: Step::Review,
            preview: None,
            history: History::default(),
        };
        Ok(Self {
            plan,
            rows,
            conflicts,
            count,
        })
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.plan.items.iter().map(|i| i.path.as_str())
    }

    pub fn apply(mut self) -> Result<Self> {
        if !self.conflicts.is_empty() || self.plan.step != Step::Review {
            return Err(invalid());
        }
        self.plan = self.plan.apply_checked(true)?;
        self.rows.clear();
        Ok(self)
    }

    pub fn review_undo(&self, publish: &mut Publish, ctx: &egui::Context) {
        if self.plan.step == Step::Done && !publish.busy() {
            let target = self.plan.target.clone();
            let id = self.plan.id.clone();
            publish.start(ctx, move || {
                let mut plan = History::open(target, Some(&id))?;
                plan.select(Step::Select);
                Ok(plan)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_selected_lines_preserve_bom_endings_and_literal_dollars() {
        let bytes = "\u{feff}Телефон\r\nТелефон телефон\r\nтелефон".as_bytes();
        let re = crate::text::search::pattern("телефон", false, false, false).unwrap();
        let mut selected = BTreeMap::from([(2, "Телефон телефон".to_owned())]);
        let (after, diff, count) = transform(bytes, &selected, &re, "$1", 512).unwrap();
        assert_eq!(after, "\u{feff}Телефон\r\n$1 $1\r\nтелефон".as_bytes());
        assert_eq!((diff.len(), count), (1, 2));
        assert!(transform(bytes, &selected, &re, "$1", 8).is_err());
        assert!(transform(&[0xff], &selected, &re, "$1", 512).is_err());
        selected.insert(2, "телефон".into());
        assert!(transform(bytes, &selected, &re, "$1", 512).is_err());
    }
    #[test]
    #[ignore]
    fn live_site_ftp_review_conflict_and_rollback() {
        let guard = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let target = Endpoint::fixture(2121, &guard);
        let mut c = target.open().unwrap();
        let path = "/site-check.php";
        let original = b"price\r\nprice price\r\n";
        let select =
            || BTreeMap::from([(path.to_owned(), BTreeMap::from([(2, "price price".into())]))]);
        c.replace(path, Some(original)).unwrap();
        let prepare = || {
            Batch::prepare(
                target.clone(),
                select(),
                "price".into(),
                true,
                "amount".into(),
            )
            .unwrap()
        };
        let batch = prepare();
        assert_eq!(batch.count, 2);
        c.replace(path, Some(b"edit\r\nprice price\r\n")).unwrap();
        assert!(batch.apply().is_err());
        assert_eq!(
            c.file(path, MAX).unwrap().unwrap(),
            b"edit\r\nprice price\r\n"
        );
        c.replace(path, Some(b"gone")).unwrap();
        let conflict = prepare();
        assert_eq!(conflict.conflicts, [path]);
        assert!(conflict.apply().is_err());
        c.replace(path, Some(original)).unwrap();
        let done = prepare().apply().unwrap();
        assert_eq!(
            c.file(path, MAX).unwrap().unwrap(),
            b"price\r\namount amount\r\n"
        );
        let mut plan = History::open(target, Some(&done.plan.id)).unwrap();
        plan.select(Step::Select);
        plan.select(Step::Undo);
        plan.apply().unwrap();
        assert_eq!(c.file(path, MAX).unwrap().unwrap(), original);
        c.replace(path, None).unwrap();
    }
}
