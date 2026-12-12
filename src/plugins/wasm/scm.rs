use super::*;
pub(super) fn request(host: &mut Host, method: &str, params: &Value) -> Result<Value, String> {
    let s = |k: &str| params[k].as_str().unwrap_or_default().to_owned();
    match method {
        "git" => {
            let args: Vec<String> = params
                .get("args")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|v| v.as_str().unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            let root = match host.snap.as_ref().and_then(|s| s.root.clone()) {
                Some(root) => root,
                None if args.len() == 1 && args[0] == "version" => std::env::temp_dir(),
                None => return Err(tr!("нет открытой папки проекта").into()),
            };
            let login = host.login(params.get("login"))?;
            if login.is_some()
                && !matches!(
                    args.first().map(String::as_str),
                    Some("push" | "pull" | "fetch")
                )
            {
                return Err(tr!("токен передаётся только командам push, pull и fetch").into());
            }
            if host.manifest.id == "git"
                && (matches!(args.first().map(String::as_str), Some("add" | "fetch"))
                    || args.first().is_some_and(|a| a == "restore")
                        && args.iter().any(|a| a == "--staged"))
            {
                host.confirm(
                    "git",
                    format!("git {}", args.join(" ")),
                    root.display().to_string(),
                    s("reason"),
                )?;
            }
            crate::plugins::gate::git_checked(&root, &args, login.as_ref(), |title| {
                host.confirm("git", title, root.display().to_string(), s("reason"))
            })
        }
        "scm_worktree" => {
            let root = host.snap.as_ref().and_then(|snap|snap.root.clone()).ok_or(tr!("нет открытой папки проекта"))?;
            crate::plugins::gate::worktree::request(&root, params, |title,detail|{
                host.confirm("git-worktree",title,detail,tr!("Операция создаёт или удаляет папку на диске.").into())
            })
        }
        "scm_rebase" => {
            let root = host
                .snap
                .as_ref()
                .and_then(|snap| snap.root.clone())
                .ok_or(tr!("нет открытой папки проекта"))?;
            crate::plugins::gate::rebase::run(&root, params, |title, detail| {
                host.confirm(
                    "git-history",
                    title,
                    detail,
                    tr!("Операция изменит историю или состояние рабочей папки.").into(),
                )
            })
        }
        "scm_merge" => merge(host, params),
        "scm_pair" => {
            let root = host
                .snap
                .as_ref()
                .and_then(|snap| snap.root.clone())
                .ok_or(tr!("нет открытой папки проекта"))?;
            let path = s("path");
            if path.is_empty()
                || !Path::new(&path)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return Err(tr!("неверный путь").into());
            }
            let full = inside(&root, &path)?;
            let show = |rev: &str| -> Result<String, String> {
                let args = [
                    "show".into(),
                    "--no-ext-diff".into(),
                    "--no-textconv".into(),
                    format!("{rev}:./{path}"),
                ];
                let reply = crate::plugins::gate::git_checked(&root, &args, None, |_| {
                    Err(tr!("неверный путь").into())
                })?;
                let data = reply["stdout"].as_str().unwrap_or_default();
                if reply["code"] != 0
                    || data.len() >= (1 << 20)
                    || data.contains(['\0', '\u{fffd}'])
                {
                    return Err(
                        tr!("Сравнение рядом доступно для текстовых файлов до 1 МиБ").into(),
                    );
                }
                Ok(data.to_string())
            };
            let index = show("")?;
            let pair = if params["staged"] == true {
                Effect::ScmPair(full, show("HEAD")?, Some(index))
            } else {
                Effect::ScmPair(full, index, None)
            };
            host.effects.push(pair);
            Ok(Value::Null)
        }
        "scm_patch" => {
            let root = host
                .snap
                .as_ref()
                .and_then(|snap| snap.root.clone())
                .ok_or(tr!("нет открытой папки проекта"))?;
            let path = s("path");
            inside(&root, &path)?;
            crate::plugins::gate::patch(&root, &path, params, |title, detail| {
                host.confirm(
                    "git",
                    title,
                    detail,
                    tr!("Изменится только индекс Git").to_owned(),
                )
            })
        }
        _ => Err(tr!("неверный путь").into()),
    }
}

fn merge(host: &mut Host, p: &Value) -> Result<Value, String> {
    let root = host
        .snap
        .as_ref()
        .and_then(|snap| snap.root.clone())
        .ok_or(tr!("нет открытой папки проекта"))?;
    let path = p["path"].as_str().ok_or(tr!("неверный путь"))?;
    if path.is_empty()
        || !Path::new(path)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(tr!("неверный путь").into());
    }
    let full = inside(&root, path)?;
    let err = tr!(
        "Нужен текстовый конфликт UTF-8 до 128 КиБ. Для остальных файлов используйте обычный редактор."
    );
    let snapshot = || -> Result<Value, String> {
        let get = |args: &[String]| -> Result<String, String> {
            let reply = crate::plugins::gate::git_checked(&root, args, None, |_| Err(err.into()))?;
            let data = reply["stdout"].as_str().unwrap_or_default();
            if reply["code"] != 0 || data.len() > 131072 || data.contains(['\0', '\u{fffd}']) {
                return Err(err.into());
            }
            Ok(data.replace("\r\n", "\n"))
        };
        let rev = |n: u8| {
            get(&[
                "show".into(),
                "--no-ext-diff".into(),
                "--no-textconv".into(),
                format!(":{n}:./{path}"),
            ])
        };
        let stages = get(&[
            "ls-files".into(),
            "-u".into(),
            "--".into(),
            format!(":(literal){path}"),
        ])?;
        if stages.is_empty() {
            return Err(err.into());
        }
        let attr = full.symlink_metadata().map_err(|_| err)?;
        if !attr.is_file() || attr.len() > 131072 {
            return Err(err.into());
        }
        let working = std::fs::read_to_string(&full)
            .map_err(|_| err)?
            .replace("\r\n", "\n");
        if working.contains('\0') {
            return Err(err.into());
        }
        Ok(
            json!({"path":path,"original":working,"stages":stages,"base":rev(1).unwrap_or_default(),"ours":rev(2)?,"theirs":rev(3)?}),
        )
    };
    let state = snapshot()?;
    let Some(result) = p["result"].as_str() else {
        return Ok(state);
    };
    let stale = tr!("Файл изменился. Откройте сравнение заново.");
    if p["state"] != state {
        return Err(stale.into());
    }
    if result.len() > 262144 || result.contains('\0') || markers(result) {
        return Err(tr!("Проверьте размер результата и уберите маркеры конфликта.").into());
    }
    host.confirm(
        "git",
        format!("{} · {path}", tr!("Перенести результат в редактор")),
        root.display().to_string(),
        tr!("Файл на диске не изменится до сохранения.").into(),
    )?;
    if snapshot()? != state {
        return Err(stale.into());
    }
    host.effects.push(Effect::MergeText(
        full,
        state["original"].as_str().unwrap_or_default().to_owned(),
        result.into(),
    ));
    Ok(Value::Null)
}

fn markers(s: &str) -> bool {
    s.lines().any(|l| {
        l.starts_with("<<<<<<< ")
            || l.starts_with(">>>>>>> ")
            || l.starts_with("||||||| ")
            || l == "======="
    })
}
