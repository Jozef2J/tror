use super::*;

pub(super) fn selected(part: &str, indices: &Value, reverse: bool) -> Result<String, String> {
    let bad = tr!("Выберите добавленные или удалённые строки заново.");
    let mut lines = part.split_inclusive('\n');
    let header = lines.next().ok_or(bad)?;
    let mut picked = indices
        .as_array()
        .ok_or(bad)?
        .iter()
        .map(|n| n.as_u64().ok_or(bad))
        .collect::<Result<std::collections::HashSet<_>, _>>()?;
    if picked.is_empty() {
        return Err(bad.into());
    }
    let mut body = String::new();
    let mut kept = false;
    let mut counts = [0usize; 2];
    let mut eof = [false; 2];
    let mut last = b' ';
    for (i, line) in lines.enumerate() {
        let sign = line.as_bytes()[0];
        if sign == b'\\' {
            if kept {
                body.push_str(line);
                if last != b'+' {
                    eof[0] = true
                }
                if last != b'-' {
                    eof[1] = true
                }
            }
            continue;
        }
        let output = match sign {
            b' ' => sign,
            b'-' | b'+' if picked.remove(&(i as u64)) => sign,
            b'-' if !reverse => b' ',
            b'+' if reverse => b' ',
            b'-' | b'+' => {
                kept = false;
                continue;
            }
            _ => return Err(bad.into()),
        };
        for (side, excluded) in [b'+', b'-'].into_iter().enumerate() {
            if output != excluded {
                if eof[side] {
                    return Err(tr!("Выберите также связанную строку в конце файла.").into());
                }
                counts[side] += 1;
            }
        }
        body.push(output as char);
        body.push_str(&line[1..]);
        kept = true;
        last = output;
    }
    if !picked.is_empty() {
        return Err(bad.into());
    }
    let mut fields = header.split_ascii_whitespace().skip(1);
    let mut start = |prefix| {
        fields
            .next()
            .and_then(|v| v.strip_prefix(prefix))
            .and_then(|v| v.split(',').next())
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or(bad)
    };
    let old = start('-')?;
    let new = start('+')?;
    Ok(format!(
        "@@ -{old},{} +{new},{} @@\n{body}",
        counts[0], counts[1]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choose_lines_without_changing_working_file() {
        let root = std::env::temp_dir().join(format!("line-stage-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let run = |args: &[&str]| {
            let result = Command::new("git")
                .current_dir(&root)
                .args(args)
                .output()
                .unwrap();
            assert!(result.status.success(), "{:?}", result.stderr);
            String::from_utf8(result.stdout).unwrap()
        };
        run(&["init", "-q"]);
        run(&["config", "core.autocrlf", "false"]);
        let path = "test file.txt";
        let file = root.join(path);
        std::fs::write(&file, "a\nb\nc\n").unwrap();
        run(&["add", path]);
        run(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "test",
        ]);
        let edited = "a\nbeta\nnew\nc\n";
        std::fs::write(&file, edited).unwrap();
        let get = |staged| patch(&root, path, &json!({"staged":staged}), |_, _| panic!()).unwrap();
        let mut p = get(false);
        p["part"] = json!(0);
        for invalid in [json!([]), json!([0]), json!([999])] {
            p["lines"] = invalid;
            assert!(patch(&root, path, &p, |_, _| panic!()).is_err());
        }
        p["lines"] = json!([1, 2]);
        assert!(patch(&root, path, &p, |_, _| Err("cancel".into())).is_err());
        patch(&root, path, &p, |_, d| {
            assert!(!d.contains("+new"));
            Ok(())
        })
        .unwrap();
        assert_eq!(run(&["show", ":test file.txt"]), "a\nbeta\nc\n");
        assert!(patch(&root, path, &p, |_, _| panic!()).is_err());
        run(&["add", path]);
        let mut p = get(true);
        p["part"] = json!(0);
        p["lines"] = json!([3]);
        patch(&root, path, &p, |_, _| Ok(())).unwrap();
        assert_eq!(run(&["show", ":test file.txt"]), "a\nbeta\nc\n");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn partial_end_of_file() {
        let part = "@@ -1 +1,2 @@\n-old\n\\ No newline at end of file\n+new\n+added\n";
        assert!(selected(part, &json!([3]), false).is_err());
        assert!(
            selected(part, &json!([0, 2]), false)
                .unwrap()
                .ends_with("+new\n")
        );
    }
}
