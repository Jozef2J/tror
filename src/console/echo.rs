use std::time::{Duration, Instant};

const SHOW_AFTER: Duration = Duration::from_millis(40);
const GIVE_UP: Duration = Duration::from_millis(1500);

pub struct Echo {
    text: Vec<char>,
    at: (u16, u16),
    since: Instant,
    trusted: bool,
}

impl Echo {
    pub fn new() -> Self {
        Self {
            text: Vec::new(),
            at: (0, 0),
            since: Instant::now(),
            trusted: false,
        }
    }

    pub fn typed(&mut self, bytes: &[u8], cursor: (u16, u16), cols: u16) {
        match bytes {
            b"\r" => {
                self.text.clear();
                self.trusted = false;
            }
            [0x7f] | [0x08] => {
                self.text.pop();
            }
            _ => match std::str::from_utf8(bytes) {
                Ok(text) if !text.chars().any(char::is_control) => {
                    if self.text.is_empty() {
                        self.at = cursor;
                        self.since = Instant::now();
                    }
                    let chars: Vec<char> = text.chars().collect();
                    if self.at.1 as usize + self.text.len() + chars.len() < cols as usize {
                        self.text.extend(chars);
                    } else {
                        self.text.clear();
                    }
                }
                _ => self.text.clear(),
            },
        }
    }

    pub fn confirm(&mut self, screen: &vt100::Screen) {
        if self.text.is_empty() {
            return;
        }
        let (row, col) = screen.cursor_position();
        if row != self.at.0 || col < self.at.1 || screen.alternate_screen() {
            self.text.clear();
            return;
        }
        let matched = self
            .text
            .iter()
            .enumerate()
            .take_while(|(i, ch)| {
                let at = self.at.1 + *i as u16;
                at < col
                    && screen
                        .cell(row, at)
                        .is_some_and(|cell| cell.contents().chars().eq(std::iter::once(**ch)))
            })
            .count();
        if matched > 0 {
            self.text.drain(..matched);
            self.at.1 += matched as u16;
            self.since = Instant::now();
            self.trusted = true;
        } else if col != self.at.1 {
            self.text.clear();
        }
    }

    pub fn pending(&mut self, screen: &vt100::Screen) -> Option<(u16, u16, String)> {
        if self.text.is_empty() {
            return None;
        }
        if self.since.elapsed() > GIVE_UP {
            self.text.clear();
            self.trusted = false;
            return None;
        }
        let visible = self.trusted
            && self.since.elapsed() > SHOW_AFTER
            && screen.cursor_position() == self.at
            && !screen.alternate_screen();
        visible.then(|| (self.at.0, self.at.1, self.text.iter().collect()))
    }

    pub fn waiting(&self) -> bool {
        !self.text.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predictions_show_only_after_the_server_confirms_one() {
        let mut parser = vt100::Parser::new(
            std::num::NonZeroU16::new(4).unwrap(),
            std::num::NonZeroU16::new(40).unwrap(),
            0,
        );
        parser.process(b"$ ");
        let mut echo = Echo::new();
        echo.typed(b"l", parser.screen().cursor_position(), 40);
        echo.since -= SHOW_AFTER * 2;
        assert!(echo.pending(parser.screen()).is_none());
        parser.process(b"l");
        echo.confirm(parser.screen());
        echo.typed(b"s", parser.screen().cursor_position(), 40);
        echo.typed(b" -", parser.screen().cursor_position(), 40);
        echo.since -= SHOW_AFTER * 2;
        assert_eq!(echo.pending(parser.screen()), Some((0, 3, "s -".into())));
        parser.process(b"s ");
        echo.confirm(parser.screen());
        echo.since -= SHOW_AFTER * 2;
        assert_eq!(echo.pending(parser.screen()), Some((0, 5, "-".into())));
        echo.typed(b"\r", parser.screen().cursor_position(), 40);
        assert!(!echo.waiting());
    }

    #[test]
    fn silent_input_like_passwords_is_never_shown() {
        let mut parser = vt100::Parser::new(
            std::num::NonZeroU16::new(4).unwrap(),
            std::num::NonZeroU16::new(40).unwrap(),
            0,
        );
        parser.process(b"Password: ");
        let mut echo = Echo::new();
        for ch in [b"s", b"e", b"c"] {
            echo.typed(ch, parser.screen().cursor_position(), 40);
        }
        echo.since -= SHOW_AFTER * 2;
        assert!(echo.pending(parser.screen()).is_none());
        echo.since -= GIVE_UP;
        assert!(echo.pending(parser.screen()).is_none());
        assert!(!echo.waiting());
    }
}
