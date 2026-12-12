use super::*;

fn read(root: &Path, args: &[&str]) -> Result<String, String> {
    let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let r = git(root, &args, None)?;
    if r["code"] != 0 {
        return Err(r["stderr"].as_str().unwrap_or_default().trim().into());
    }
    Ok(r["stdout"]
        .as_str()
        .unwrap_or_default()
        .trim_end()
        .to_owned())
}

fn plan(root: &Path, base: &str) -> Result<Value, String> {
    let bad = tr!("Выберите предка текущей ветки. Поддерживается до 100 коммитов без слияний.");
    if !matches!(base.len(), 40 | 64) || !base.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(bad.into());
    }
    let branch = read(root, &["branch", "--show-current"])?;
    if branch.is_empty()
        || !read(root, &["status", "--porcelain", "--untracked-files=normal"])?.is_empty()
    {
        return Err(tr!("Для rebase нужна чистая рабочая папка и активная ветка.").into());
    }
    let head = read(root, &["rev-parse", "HEAD"])?;
    let range = format!("{base}..{head}");
    let lines = read(
        root,
        &[
            "log",
            "--reverse",
            "--max-count=101",
            "--format=%H %P %s",
            &range,
            "--",
        ],
    )?;
    let mut rows = Vec::new();
    let mut prev = base;
    for line in lines.lines() {
        let mut parts = line.splitn(3, ' ');
        let hash = parts.next().ok_or(bad)?;
        if parts.next() != Some(prev)
            || hash.len() != base.len()
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(bad.into());
        }
        prev = hash;
        let title = parts
            .next()
            .unwrap_or_default()
            .chars()
            .take(160)
            .collect::<String>();
        rows.push(json!({"hash":hash,"title":title,"action":"pick"}));
    }
    if rows.is_empty() || rows.len() > 100 || prev != head {
        return Err(bad.into());
    }
    Ok(json!({"head":head,"branch":branch,"base":base,"rows":rows}))
}

fn sequence(source: &Value, params: &Value) -> Result<String, String> {
    let bad = tr!("План rebase устарел или содержит недопустимую команду.");
    let mut remaining = source["rows"]
        .as_array()
        .ok_or(bad)?
        .iter()
        .map(|r| r["hash"].as_str().unwrap_or_default())
        .collect::<std::collections::HashSet<_>>();
    let mut todo = String::new();
    let mut retained = false;
    for row in params["rows"].as_array().ok_or(bad)? {
        let hash = row["hash"].as_str().ok_or(bad)?;
        if !remaining.remove(hash) {
            return Err(bad.into());
        }
        let op = row["action"].as_str().ok_or(bad)?;
        match op {
            "pick" | "edit" => retained = true,
            "drop" => {}
            "fixup" | "squash" if retained => {}
            _ => return Err(bad.into()),
        }
        todo.push_str(&format!("{op} {hash}\n"));
    }
    if !retained
        || !remaining.is_empty()
        || params["head"] != source["head"]
        || params["branch"] != source["branch"]
    {
        return Err(bad.into());
    }
    Ok(todo)
}

pub(crate) fn run(
    root: &Path,
    params: &Value,
    confirm: impl FnOnce(String, String) -> Result<(), String>,
) -> Result<Value, String> {
    let op = params["op"].as_str().unwrap_or_default();
    let base = params["base"].as_str().unwrap_or_default();
    let mut args = vec!["rebase".into()];
    let mut todo = None;
    match op {
        "plan" => return plan(root, base),
        "state" => {
            let dir = root.join(read(root, &["rev-parse", "--git-dir"])?);
            return Ok(json!(if dir.join("rebase-merge").is_dir()
                || dir.join("rebase-apply").is_dir()
            {
                "rebase"
            } else if dir.join("MERGE_HEAD").exists() {
                "merge"
            } else {
                ""
            }));
        }
        "start" => {
            let source = plan(root, base)?;
            let steps = sequence(&source, params)?;
            let branch = source["branch"].as_str().unwrap_or_default();
            confirm(
                format!("git rebase -i · {branch}"),
                format!("{}\n{steps}", root.display()),
            )?;
            if plan(root, base)? != source {
                return Err(tr!("Ветка изменилась. Обновите план.").into());
            }
            args.extend([
                "--interactive".into(),
                "--no-autosquash".into(),
                "--no-autostash".into(),
                "--no-update-refs".into(),
                base.into(),
            ]);
            todo = Some(steps);
        }
        "continue" | "skip" | "abort" | "merge_abort" | "merge_continue" => {
            if let Some(mode) = op.strip_prefix("merge_") {
                args = vec!["merge".into(), format!("--{mode}")];
            } else {
                args.push(format!("--{op}"));
            }
            confirm(
                format!("git {}", args.join(" ")),
                root.display().to_string(),
            )?;
        }
        _ => return Err(tr!("Неизвестное действие Git").into()),
    }
    let v = git_process(
        root,
        &args,
        None,
        None,
        Some(todo.as_deref().unwrap_or_default()),
    )?;
    if v["code"] != 0 {
        return Err(v["stderr"].as_str().unwrap_or_default().trim().into());
    }
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_unique_steps() {
        let mut source = json!({"head":"b","branch":"main","rows":[{"hash":"a","action":"pick"},{"hash":"b","action":"pick"}]});
        let original = source.clone();
        assert!(sequence(&original, &source).is_ok());
        for invalid in ["exec", "fixup", "squash", "pick\nexec x"] {
            source["rows"][0]["action"] = json!(invalid);
            assert!(sequence(&original, &source).is_err());
        }
        source["rows"][0] = original["rows"][1].clone();
        assert!(sequence(&original, &source).is_err());
    }
}
