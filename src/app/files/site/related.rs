use super::*;
use std::collections::BTreeSet;

fn resolve(base: &str, relative: &str) -> Option<String> {
    let relative = relative.split(['?', '#']).next()?;
    if relative.is_empty()
        || relative.contains([':', '\\', '$', '{', '}'])
        || relative.starts_with('/')
    {
        return None;
    }
    let mut parts = base
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    for p in relative.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(p),
        }
    }
    let path = format!("/{}", parts.join("/"));
    crate::remote::panel::snapshot::safe_path(&path).then_some(path)
}

fn candidates(path: &str, source: &str) -> BTreeSet<String> {
    let dir = remote::parent(path);
    let mut paths = BTreeSet::new();
    if let Some((base, rest)) = path.rsplit_once("/view/theme/")
        && let Some((theme, template)) = rest.split_once("/template/")
    {
        let stem = template.rsplit_once('.').map_or(template, |v| v.0);
        paths.insert(format!("{base}/controller/{stem}.php"));
        for locale in ["ru-ru", "en-gb", "russian", "english"] {
            paths.insert(format!("{base}/language/{locale}/{stem}.php"));
        }
        paths.insert(format!(
            "{base}/view/theme/{theme}/stylesheet/stylesheet.css"
        ));
    }
    if let Some((base, route)) = path.rsplit_once("/controller/").or_else(|| {
        path.rsplit_once("/language/")
            .and_then(|(base, tail)| Some((base, tail.split_once('/')?.1)))
    }) {
        let stem = route.trim_end_matches(".php");
        for theme in ["theme/default/template", "template"] {
            paths.insert(format!("{base}/view/{theme}/{stem}.twig"));
        }
        paths.insert(format!("{base}/controller/{stem}.php"));
        for locale in ["ru-ru", "en-gb"] {
            paths.insert(format!("{base}/language/{locale}/{stem}.php"));
        }
    }
    if path.contains("/components/")
        || path.contains("/bitrix/")
        || path.contains("/local/templates/")
    {
        for name in [
            "template.php",
            "result_modifier.php",
            "component_epilog.php",
            "style.css",
            "script.js",
            ".parameters.php",
        ] {
            paths.insert(remote::join(&dir, name));
        }
    }
    let wp = path
        .split_once("/wp-content/themes/")
        .and_then(|(root, tail)| {
            let theme = tail.split('/').next()?;
            Some(format!("{root}/wp-content/themes/{theme}"))
        });
    if let Some(root) = &wp {
        for name in ["functions.php", "header.php", "footer.php", "style.css"] {
            paths.insert(remote::join(root, name));
        }
    }
    if let Ok(links) = regex::Regex::new(
        r#"(?i)\b(include(?:_once)?|require(?:_once)?|get_template_part|href|src)\s*(?:\(|=)?\s*(__DIR__\s*\.\s*)?["']([^"']{1,240})["']"#,
    ) {
        for cap in links.captures_iter(source).take(64) {
            let value = &cap[3];
            let path = if cap[1].eq_ignore_ascii_case("get_template_part") {
                wp.as_ref()
                    .and_then(|root| resolve(root, &format!("{value}.php")))
            } else {
                resolve(
                    &dir,
                    if cap.get(2).is_some() {
                        value.trim_start_matches('/')
                    } else {
                        value
                    },
                )
            };
            if let Some(path) = path {
                paths.insert(path);
            }
        }
    }
    paths.remove(path);
    paths
}

pub(super) fn find(
    path: String,
    source: String,
    host: Option<Endpoint>,
) -> Result<Vec<String>, String> {
    let path = path.replace('\\', "/");
    let (drive, local) = if host.is_none() && path.as_bytes().get(1) == Some(&b':') {
        path.split_at(2)
    } else {
        ("", path.as_str())
    };
    let all = candidates(local, &source);
    let paths = all
        .into_iter()
        .filter(|s| crate::remote::panel::snapshot::safe_path(s))
        .take(48);
    match host {
        Some(host) => host.open()?.related_files(paths.collect()),
        None => Ok(paths
            .map(|s| format!("{drive}{s}"))
            .filter(|p| Path::new(p).is_file())
            .collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_cms_and_static_references_without_evaluating_php() {
        let cart = candidates(
            "/www/catalog/view/theme/shop/template/common/header.twig",
            "",
        );
        assert!(cart.contains("/www/catalog/controller/common/header.php"));
        assert!(cart.contains("/www/catalog/language/ru-ru/common/header.php"));
        assert!(cart.contains("/www/catalog/view/theme/shop/stylesheet/stylesheet.css"));
        let bx = candidates(
            "/www/local/templates/s/components/bitrix/news.list/list/template.php",
            "",
        );
        assert!(bx.iter().any(|s| s.ends_with("/result_modifier.php")));
        let wp = candidates(
            "/www/wp-content/themes/s/header.php",
            "get_template_part('parts/contact');",
        );
        assert!(wp.contains("/www/wp-content/themes/s/parts/contact.php"));
        assert!(wp.contains("/www/wp-content/themes/s/functions.php"));
        let php = candidates(
            "/site/pages/index.php",
            r#"require_once __DIR__ . '/config.php'; include "../nav.php"; href="app.css?v=2" src="https://test.com/a" include "$x.php";"#,
        );
        assert!(php.contains("/site/pages/config.php"));
        assert!(php.contains("/site/nav.php"));
        assert!(php.contains("/site/pages/app.css"));
        assert_eq!(php.len(), 3);
    }
}
