use eframe::egui::{self, TextBuffer, TextEdit, Ui, text::CharIndex};

struct Number {
    text: String,
    signed: bool,
    decimal: bool,
    octal: bool,
}

impl TextBuffer for Number {
    fn is_mutable(&self) -> bool {
        true
    }
    fn as_str(&self) -> &str {
        &self.text
    }
    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<Self>()
    }
    fn delete_char_range(&mut self, range: std::ops::Range<CharIndex>) {
        self.text.delete_char_range(range);
    }
    fn insert_text(&mut self, text: &str, at: CharIndex) -> usize {
        let mut pos = at.0.min(self.text.len());
        let start = pos;
        for c in text.chars() {
            if pos == 0 && self.text.starts_with('-') {
                break;
            }
            let ch = match c {
                '-' if self.signed && pos == 0 => '-',
                '.' | ',' if self.decimal && !self.text.contains('.') => '.',
                '0'..='7' => c,
                '8' | '9' if !self.octal => c,
                _ => continue,
            };
            self.text.insert(pos, ch);
            pos += 1;
        }
        pos - start
    }
}

pub fn digits(
    ui: &mut Ui,
    text: &mut String,
    width: f32,
    hint: &str,
    octal: bool,
) -> egui::Response {
    let mut buffer = Number {
        text: std::mem::take(text),
        signed: false,
        decimal: false,
        octal,
    };
    let response = ui.add(
        TextEdit::singleline(&mut buffer)
            .desired_width(width)
            .hint_text(hint),
    );
    *text = buffer.text;
    response
}

pub fn number<T: ToString + std::str::FromStr + PartialOrd + Copy>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    width: f32,
    decimal: bool,
) -> egui::Response {
    let id = ui.next_auto_id().with("number");
    let mut buffer = Number {
        text: ui
            .data(|d| d.get_temp::<String>(id))
            .unwrap_or_else(|| value.to_string()),
        signed: range.start().to_string().starts_with('-'),
        decimal,
        octal: false,
    };
    let mut response = ui.add(
        TextEdit::singleline(&mut buffer)
            .id(id)
            .desired_width(width),
    );
    if (response.changed() || response.lost_focus())
        && let Ok(n) = buffer.text.parse::<T>()
    {
        if range.contains(&n) {
            *value = n;
        } else if response.lost_focus() {
            *value = if n < *range.start() {
                *range.start()
            } else {
                *range.end()
            };
            response.mark_changed();
        }
    }
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buffer.text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    response
}

#[test]
fn filters_paste_and_intermediate_numeric_input() {
    let mut n = Number {
        text: String::new(),
        signed: false,
        decimal: false,
        octal: false,
    };
    assert_eq!(n.insert_text("аб-1x2.3", CharIndex(0)), 3);
    assert_eq!(n.text, "123");
    n.signed = true;
    n.decimal = true;
    n.insert_text("--", CharIndex(0));
    n.insert_text(",.,5", CharIndex(4));
    assert_eq!(n.text, "-123.5");
    n.text.clear();
    n.octal = true;
    n.insert_text("79854", CharIndex(0));
    assert_eq!(n.text, "754");
}
