use super::*;

#[test]
fn colors_parse_from_hex_and_rgb() {
    assert_eq!(
        crate::theme::parse_color("#8ea6ff"),
        Some([0x8e, 0xa6, 0xff])
    );
    assert_eq!(
        crate::theme::parse_color("8EA6FF"),
        Some([0x8e, 0xa6, 0xff])
    );
    assert_eq!(crate::theme::parse_color("#fa0"), Some([0xff, 0xaa, 0x00]));
    assert_eq!(
        crate::theme::parse_color("rgb(12, 200,7)"),
        Some([12, 200, 7])
    );
    assert_eq!(crate::theme::parse_color("RGB(1 2 3)"), Some([1, 2, 3]));
    assert_eq!(crate::theme::parse_color("rgb(1,2)"), None);
    assert_eq!(crate::theme::parse_color("rgb(1,2,300)"), None);
    assert_eq!(crate::theme::parse_color("#12"), None);
    assert_eq!(crate::theme::parse_color("#ggg"), None);
    assert_eq!(crate::theme::parse_color("#ёёё"), None);
}

#[test]
fn overrides_change_palette_and_look_roundtrips() {
    let mut look = Look::default();
    let before = look.palette();
    look.colors_dark.insert("base".into(), [1, 2, 3]);
    look.colors_dark.insert("accent".into(), [9, 8, 7]);
    look.colors_light.insert("base".into(), [200, 200, 200]);
    let after = look.palette();
    assert_eq!(after.base, Color32::from_rgb(1, 2, 3));
    assert_eq!(after.accent, Color32::from_rgb(9, 8, 7));
    assert_eq!(after.text, before.text);
    look.dark = false;
    assert_eq!(look.palette().base, Color32::from_rgb(200, 200, 200));
    let text = serde_json::to_string(&look).unwrap();
    assert!(serde_json::from_str::<Look>(&text).unwrap() == look);
}

#[test]
fn old_flat_settings_are_migrated() {
    let old = r#"(dark:false,accent:3,font_size:17.0,line_spacing:1.8,wrap:true,remote_panel:true,terminal_panel:false,recent:["/tmp/r.css"],session:["/tmp/a.php","/tmp/b.js"],active:1)"#;
    let mut settings: Settings = ron::from_str(old).unwrap();
    settings.migrate();
    assert_eq!(settings.layout, Preset::Focus);
    assert!(!settings.look.dark && settings.wrap);
    assert_eq!(settings.look.accent, 3);
    assert_eq!(settings.look.font_size, 17.0);
    assert_eq!(settings.look.line_spacing, 1.8);
    assert_eq!(settings.recent, [PathBuf::from("/tmp/r.css")]);
    assert_eq!(settings.open.len(), 2);
    assert_eq!(settings.open[1], (2, PathBuf::from("/tmp/b.js")));

    settings.look.dark = true;
    settings.look.colors_dark.insert("base".into(), [1, 2, 3]);
    settings.look.ui_font = Some(PathBuf::from("/fonts/My.ttf"));
    let saved = ron::ser::to_string(&settings).unwrap();
    let mut again: Settings = ron::from_str(&saved).unwrap();
    again.migrate();
    assert!(again.look == settings.look);
    assert_eq!(again.open, settings.open);

    let mut fresh = Settings::default();
    fresh.migrate();
    assert!(fresh.look == Look::default());
}

#[test]
fn panel_layout_roundtrips() {
    for layout in [Preset::Canvas, Preset::Server, Preset::Focus] {
        let settings = Settings { layout, ..Default::default() };
        let saved = ron::ser::to_string(&settings).unwrap();
        let restored: Settings = ron::from_str(&saved).unwrap();
        assert_eq!(restored.layout, layout);
    }
}

#[test]
fn search_transparency_roundtrips_and_migrates() {
    let mut settings: Settings = ron::from_str("()").unwrap();
    settings.migrate();
    assert_eq!(settings.search_transparency, 72.5);
    for (percent, expected) in [(0.0, 0.0), (25.5, 25.5), (90.0, 90.0), (100.0, 90.0), (-1.0, 0.0)] {
        settings.search_transparency = percent;
        let saved = ron::ser::to_string(&settings).unwrap();
        let mut loaded: Settings = ron::from_str(&saved).unwrap();
        loaded.migrate();
        assert_eq!(loaded.search_transparency, expected);
    }
    settings.search_transparency = f32::NAN;
    settings.migrate();
    assert_eq!(settings.search_transparency, 72.5);
}
