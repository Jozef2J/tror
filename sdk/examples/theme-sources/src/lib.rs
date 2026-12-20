use trorpad_plugin::{Plugin, host};

#[derive(Default)]
struct Theme;

trorpad_plugin::export!(Theme);

fn header(source: &str) -> Option<usize> {
    source
        .lines()
        .position(|line| line.contains("get_header("))
        .map(|index| index + 1)
}

impl Plugin for Theme {
    fn command(&mut self, id: &str) -> Result<(), String> {
        match id {
            "cancel_sources" => return host::notify("Search cancelled"),
            "header" => {}
            _ => return Err("Unknown command".into()),
        }
        let sources = host::Sources::current()?;
        let list = sources.list("")?;
        for item in list.entries {
            if !item.directory
                && item.name.to_ascii_lowercase().ends_with(".php")
                && let Some(line) = header(&sources.read(&item.name)?)
            {
                return sources.open(&item.name, line);
            }
        }
        if list.truncated {
            return Err("Incomplete results. Open a smaller theme folder.".into());
        }
        host::notify("No get_header( in PHP files at the project root")
    }
}

#[test]
fn line_numbers_start_at_one() {
    assert_eq!(header("<?php\r\nget_header();"), Some(2));
    assert_eq!(header("<?php get_footer();"), None);
}
