use super::*;

fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let reply = git(root, &args, None)?;
    if reply["code"] != 0 {
        return Err(reply["stderr"].as_str().unwrap_or_default().trim().into());
    }
    Ok(reply["stdout"].as_str().unwrap_or_default().into())
}

fn list(root: &Path) -> Result<Vec<Value>, String> {
    let raw = run(root, &["worktree", "list", "--porcelain", "-z"])?;
    let active = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for (i, record) in raw.split("\0\0").filter(|r| !r.is_empty()).enumerate() {
        let mut fields = record.split('\0');
        let path = fields
            .next()
            .and_then(|s| s.strip_prefix("worktree "))
            .ok_or(tr!("Неверный путь рабочей папки"))?;
        let mut branch = "";
        let mut hash = "";
        let mut locked = false;
        for field in fields {
            if let Some(name) = field.strip_prefix("branch refs/heads/") {
                branch = name
            }
            if let Some(sha) = field.strip_prefix("HEAD ") {
                hash = sha
            }
            locked |= field == "locked" || field.starts_with("locked ") || field == "bare";
        }
        let current = std::fs::canonicalize(path).is_ok_and(|p| p == active);
        let available = Path::new(path).is_dir() && !path.contains('\u{fffd}');
        rows.push(json!({"path":path,"branch":branch,"head":hash,"current":current,"available":available,"locked":locked,
        "remove":i>0 && available && !current && !locked}));
    }
    Ok(rows)
}

pub(crate) fn request(
    root: &Path,
    p: &Value,
    confirm: impl FnOnce(String, String) -> Result<(), String>,
) -> Result<Value, String> {
    let invalid = tr!("Обновите список рабочих папок.");
    let rows = list(root)?;
    match p["op"].as_str() {
        Some("list") => return Ok(Value::Array(rows)),
        Some("add") => {
            let branch = p["branch"].as_str().ok_or(invalid)?;
            if branch.is_empty()
                || branch.starts_with('-')
                || branch.starts_with("refs/")
                || branch.contains('\0')
                || rows.iter().any(|r| r["branch"] == branch)
            {
                return Err(tr!("Укажите свободную ветку.").into());
            }
            run(root, &["check-ref-format", &format!("refs/heads/{branch}")])?;
            let create = p["new"].as_bool().ok_or(invalid)?;
            let reference = format!("refs/heads/{branch}");
            if !create {
                run(root, &["show-ref", "--verify", "--quiet", &reference])?;
            }
            let main = Path::new(
                rows.first()
                    .and_then(|r| r["path"].as_str())
                    .ok_or(invalid)?,
            );
            let stem = main.file_name().and_then(|s| s.to_str()).ok_or(invalid)?;
            let leaf = branch.replace('/', "-");
            let dir = main.with_file_name(format!("{stem}-{leaf}"));
            let path = dir.to_str().ok_or(invalid)?;
            if dir.try_exists().unwrap_or(true) {
                return Err(tr!("Папка уже существует.").into());
            }
            let title = if create {
                tr!("Создать ветку и рабочую папку")
            } else {
                tr!("Создать рабочую папку для ветки")
            };
            let head = run(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    if create { "HEAD" } else { &reference },
                ],
            )?;
            confirm(title.into(), format!("{branch}\n{path}\n{}", head.trim()))?;
            if dir.try_exists().unwrap_or(true) || list(root)? != rows {
                return Err(invalid.into());
            }
            if create {
                run(
                    root,
                    &["worktree", "add", "-b", branch, "--", path, head.trim()],
                )?;
            } else {
                run(root, &["worktree", "add", "--", path, branch])?;
            }
        }
        Some("remove") => {
            let row = rows
                .iter()
                .find(|r| r["path"] == p["path"] && r["head"] == p["head"] && r["remove"] == true)
                .ok_or(invalid)?;
            let path = row["path"].as_str().ok_or(invalid)?;
            let clean = || -> Result<(), String> {
                let status = run(
                    Path::new(path),
                    &[
                        "status",
                        "--porcelain",
                        "--untracked-files=normal",
                        "--ignored",
                    ],
                )?;
                if !status.is_empty() {
                    return Err(tr!("В папке есть изменения, новые или игнорируемые файлы.").into());
                }
                Ok(())
            };
            clean()?;
            confirm(
                tr!("Удалить рабочую папку и сохранить ветку?").into(),
                format!("{}\n{path}", row["branch"].as_str().unwrap_or_default()),
            )?;
            if list(root)? != rows {
                return Err(invalid.into());
            }
            clean()?;
            run(root, &["worktree", "remove", "--", path])?;
        }
        _ => return Err(invalid.into()),
    }
    Ok(Value::Array(list(root)?))
}

#[test]
fn guarded_worktrees() {
    let tmp = std::env::temp_dir().join(format!("tror-worktree-{}", std::process::id()));
    let root = tmp.join("project repo");
    std::fs::create_dir_all(&root).unwrap();
    run(&root, &["init", "-q", "-b", "main"]).unwrap();
    run(
        &root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "init",
        ],
    )
    .unwrap();
    let add = json!({"op":"add","branch":"demo/topic","new":true});
    assert!(request(&root, &add, |_, _| Err("cancel".into())).is_err());
    assert_eq!(list(&root).unwrap().len(), 1);
    let rows = request(&root, &add, |_, _| Ok(())).unwrap();
    assert_eq!(rows[0]["remove"], false);
    assert_eq!(rows[1]["branch"], "demo/topic");
    let other = Path::new(rows[1]["path"].as_str().unwrap());
    let rm = json!({"op":"remove","path":rows[1]["path"],"head":rows[1]["head"]});
    assert!(request(other, &rm, |_, _| panic!()).is_err());
    let file = other.join("work");
    assert!(
        request(&root, &rm, |_, _| {
            std::fs::write(&file, "pending").unwrap();
            Ok(())
        })
        .is_err()
    );
    assert!(file.exists());
    std::fs::remove_file(&file).unwrap();
    request(&root, &rm, |_, _| Ok(())).unwrap();
    assert!(!other.exists());
    let rows = request(
        &root,
        &json!({"op":"add","branch":"demo/topic","new":false}),
        |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!(rows[1]["branch"], "demo/topic");
    request(&root, &rm, |_, _| Ok(())).unwrap();
    std::fs::remove_dir_all(tmp).unwrap();
}
