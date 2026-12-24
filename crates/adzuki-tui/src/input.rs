//! A line of text being typed.

use ratatui::crossterm::event::KeyCode;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Default)]
pub struct Input {
    pub text: String,
    /// Where the cursor is, in bytes.
    at: usize,
}

impl Input {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            at: text.len(),
        }
    }

    pub fn set(&mut self, text: &str) {
        *self = Self::new(text);
    }

    /// Takes the key if it is one for typing.
    pub fn key(&mut self, k: KeyCode) -> bool {
        let before = |s: &Self| s.text[..s.at].chars().next_back().map_or(0, char::len_utf8);
        let after = |s: &Self| s.text[s.at..].chars().next().map_or(0, char::len_utf8);
        match k {
            KeyCode::Char(c) => {
                self.text.insert(self.at, c);
                self.at += c.len_utf8();
            }
            KeyCode::Backspace => {
                let n = before(self);
                self.at -= n;
                self.text.replace_range(self.at..self.at + n, "");
            }
            KeyCode::Delete if self.at < self.text.len() => {
                self.text.remove(self.at);
            }
            KeyCode::Left => self.at -= before(self),
            KeyCode::Right => self.at += after(self),
            KeyCode::Home => self.at = 0,
            KeyCode::End => self.at = self.text.len(),
            _ => return false,
        }
        true
    }

    /// Text put in at once: a line end in it is a space, never an Enter.
    pub fn paste(&mut self, s: &str) {
        let s = s
            .trim_end_matches(['\n', '\r'])
            .replace("\r\n", " ")
            .replace(['\n', '\r'], " ");
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        self.text.insert_str(self.at, &s);
        self.at += s.len();
    }

    /// What of it fits in `width` with the cursor in sight, and the cursor's column there.
    pub fn seen(&self, width: usize) -> (&str, usize) {
        let mut from = 0;
        while self.text[from..self.at].width() >= width.max(1) {
            from += self.text[from..].chars().next().map_or(1, char::len_utf8);
        }
        (&self.text[from..], self.text[from..self.at].width())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_pasted_and_seen() {
        let mut i = Input::new("买菜");
        i.key(KeyCode::Left);
        i.paste("水果\r\nx\n");
        assert_eq!(i.text, "买水果 x菜");
        i.key(KeyCode::Backspace);
        i.key(KeyCode::Delete);
        assert_eq!(i.text, "买水果 ");
        assert_eq!(i.seen(20), ("买水果 ", 7));
        assert_eq!(i.seen(5), ("果 ", 3));
        i.key(KeyCode::End);
        i.key(KeyCode::Delete);
        i.key(KeyCode::Home);
        i.key(KeyCode::Backspace);
        assert_eq!(i.text, "买水果 ");
    }
}
