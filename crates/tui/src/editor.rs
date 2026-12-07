// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! A small text editor for the body of a mail: typing, the arrows, home/end, page keys,
//! new lines and paste. Long lines break on words on the screen only, the text keeps
//! them as one line.

use ratatui::crossterm::event::KeyCode;

/// a body bigger than this is refused while typing or pasting
pub const MAX_CHARS: usize = 1_000_000;

#[derive(Default, Clone, Debug)]
pub struct Editor {
    /// the lines, as chars so the cursor is a plain index
    lines: Vec<Vec<char>>,
    /// the line and the char in it of the cursor
    pub row: usize,
    pub col: usize,
    /// the first row on the screen (a row of the broken lines)
    pub top: usize,
    /// the col the cursor wants when it goes up or down over shorter lines
    want: Option<usize>,
    chars: usize,
}

impl Editor {
    pub fn new(text: &str) -> Self {
        let mut e = Self::default();
        e.set_text(text);
        e
    }

    pub fn set_text(&mut self, text: &str) {
        let clean = crate::text::clean(text);
        self.lines = clean.split('\n').map(|l| l.chars().collect()).collect();
        if self.lines.is_empty() {
            self.lines.push(Vec::new());
        }
        self.chars = clean.chars().count();
        self.row = 0;
        self.col = 0;
        self.top = 0;
        self.want = None;
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(Vec::is_empty)
    }

    pub fn lines(&self) -> &[Vec<char>] {
        &self.lines
    }

    /// A char typed or pasted. New line splits the line.
    pub fn insert(&mut self, c: char) {
        if self.chars >= MAX_CHARS {
            return;
        }
        match c {
            '\n' | '\r' => {
                let rest = self.lines[self.row].split_off(self.col);
                self.lines.insert(self.row + 1, rest);
                self.row += 1;
                self.col = 0;
            }
            '\t' => {
                for _ in 0..4 {
                    self.insert(' ');
                }
                return;
            }
            c if c.is_control() => return,
            c => {
                self.lines[self.row].insert(self.col, c);
                self.col += 1;
            }
        }
        self.chars += 1;
        self.want = None;
    }

    pub fn insert_str(&mut self, s: &str) {
        // \r\n from a paste is one new line
        for c in s.replace("\r\n", "\n").chars() {
            self.insert(c);
        }
    }

    /// The editing and moving keys. False for a key it does not use.
    pub fn key(&mut self, code: KeyCode, page: usize) -> bool {
        let keep_want = matches!(code, KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown);
        match code {
            KeyCode::Char(c) => self.insert(c),
            KeyCode::Enter => self.insert('\n'),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete(),
            KeyCode::Left => self.left(),
            KeyCode::Right => self.right(),
            KeyCode::Home => self.col = 0,
            KeyCode::End => self.col = self.lines[self.row].len(),
            KeyCode::Up => self.vertical(-1),
            KeyCode::Down => self.vertical(1),
            KeyCode::PageUp => self.vertical(-(page.max(1) as isize)),
            KeyCode::PageDown => self.vertical(page.max(1) as isize),
            _ => return false,
        }
        if !keep_want {
            self.want = None;
        }
        true
    }

    fn backspace(&mut self) {
        if self.col > 0 {
            self.col -= 1;
            self.lines[self.row].remove(self.col);
        } else if self.row > 0 {
            // join with the line above
            let line = self.lines.remove(self.row);
            self.row -= 1;
            self.col = self.lines[self.row].len();
            self.lines[self.row].extend(line);
        } else {
            return;
        }
        self.chars = self.chars.saturating_sub(1);
    }

    fn delete(&mut self) {
        if self.col < self.lines[self.row].len() {
            self.lines[self.row].remove(self.col);
        } else if self.row + 1 < self.lines.len() {
            let next = self.lines.remove(self.row + 1);
            self.lines[self.row].extend(next);
        } else {
            return;
        }
        self.chars = self.chars.saturating_sub(1);
    }

    fn left(&mut self) {
        if self.col > 0 {
            self.col -= 1;
        } else if self.row > 0 {
            self.row -= 1;
            self.col = self.lines[self.row].len();
        }
    }

    fn right(&mut self) {
        if self.col < self.lines[self.row].len() {
            self.col += 1;
        } else if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.col = 0;
        }
    }

    /// up or down by whole lines of the text
    fn vertical(&mut self, by: isize) {
        let want = *self.want.get_or_insert(self.col);
        let last = self.lines.len() - 1;
        self.row = self.row.saturating_add_signed(by).min(last);
        self.col = want.min(self.lines[self.row].len());
    }
}

/// Where a line breaks on the screen: the char index each screen row starts with. A word
/// longer than the width is cut.
pub fn breaks(line: &[char], width: usize) -> Vec<usize> {
    let width = width.max(1);
    let mut starts = vec![0];
    let mut start = 0;
    while line.len() - start > width {
        let end = start + width;
        // the last space in reach: the next row starts after it
        let next = (start + 1..=end).rev().find(|&i| line[i - 1] == ' ').unwrap_or(end);
        starts.push(next);
        start = next;
    }
    starts
}

/// The screen rows of all lines: (line, from char, to char).
pub fn rows(lines: &[Vec<char>], width: usize) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let b = breaks(line, width);
        for (k, &from) in b.iter().enumerate() {
            let to = b.get(k + 1).copied().unwrap_or(line.len());
            out.push((i, from, to));
        }
    }
    out
}

/// The screen row and column of the cursor.
pub fn cursor_at(e: &Editor, width: usize) -> (usize, usize) {
    let all = rows(&e.lines, width);
    let mut found = (0, 0);
    for (r, &(line, from, to)) in all.iter().enumerate() {
        if line != e.row {
            continue;
        }
        // the end of a broken row is the start of the next one, except on the last row
        let last_of_line = all.get(r + 1).is_none_or(|n| n.0 != line);
        if e.col >= from && (e.col < to || (last_of_line && e.col == to)) {
            found = (r, e.col - from);
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_new_lines_and_backspace() {
        let mut e = Editor::new("");
        e.insert_str("ab\r\ncd");
        assert_eq!(e.text(), "ab\ncd");
        assert_eq!((e.row, e.col), (1, 2));
        e.key(KeyCode::Home, 1);
        e.key(KeyCode::Backspace, 1);
        assert_eq!(e.text(), "abcd");
        assert_eq!((e.row, e.col), (0, 2));
        e.key(KeyCode::Delete, 1);
        assert_eq!(e.text(), "abd");
        // no control chars from a paste
        e.insert_str("\u{1b}[2J");
        assert_eq!(e.text(), "ab[2Jd");
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let mut e = Editor::new("long line\nab\nanother line");
        e.key(KeyCode::End, 1);
        e.key(KeyCode::Down, 1);
        assert_eq!((e.row, e.col), (1, 2));
        e.key(KeyCode::Down, 1);
        assert_eq!((e.row, e.col), (2, 9));
        e.key(KeyCode::Up, 1);
        e.key(KeyCode::Up, 1);
        e.key(KeyCode::Up, 1);
        assert_eq!((e.row, e.col), (0, 9));
    }

    #[test]
    fn lines_break_on_words_and_the_cursor_follows() {
        let line: Vec<char> = "hello big world".chars().collect();
        assert_eq!(breaks(&line, 10), vec![0, 10]);
        assert_eq!(breaks(&"abcdefghijkl".chars().collect::<Vec<_>>(), 5), vec![0, 5, 10]);
        let mut e = Editor::new("hello big world");
        e.key(KeyCode::End, 1);
        assert_eq!(cursor_at(&e, 10), (1, 5));
        e.key(KeyCode::Home, 1);
        assert_eq!(cursor_at(&e, 10), (0, 0));
    }
}
