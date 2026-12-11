use crate::util::cw;

#[derive(Default)]
pub struct Input {
    pub lines: Vec<Vec<char>>,
    pub row: usize,
    pub col: usize,
}

impl Input {
    pub fn new() -> Self {
        Self { lines: vec![vec![]], row: 0, col: 0 }
    }

    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(|l| l.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }

    pub fn set(&mut self, s: &str) {
        self.clear();
        self.insert_str(s);
    }

    pub fn insert_char(&mut self, c: char) {
        if c == '\n' {
            return self.newline();
        }
        self.lines[self.row].insert(self.col, c);
        self.col += 1;
    }

    pub fn insert_str(&mut self, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        for c in s.chars() {
            if c == '\t' {
                for _ in 0..4 {
                    self.insert_char(' ');
                }
            } else if c == '\n' || !c.is_control() {
                self.insert_char(c);
            }
        }
    }

    pub fn newline(&mut self) {
        let rest = self.lines[self.row].split_off(self.col);
        self.lines.insert(self.row + 1, rest);
        self.row += 1;
        self.col = 0;
    }

    pub fn backspace(&mut self) {
        if self.col > 0 {
            self.col -= 1;
            self.lines[self.row].remove(self.col);
        } else if self.row > 0 {
            let cur = self.lines.remove(self.row);
            self.row -= 1;
            self.col = self.lines[self.row].len();
            self.lines[self.row].extend(cur);
        }
    }

    pub fn delete(&mut self) {
        if self.col < self.lines[self.row].len() {
            self.lines[self.row].remove(self.col);
        } else if self.row + 1 < self.lines.len() {
            let next = self.lines.remove(self.row + 1);
            self.lines[self.row].extend(next);
        }
    }

    pub fn left(&mut self) {
        if self.col > 0 {
            self.col -= 1;
        } else if self.row > 0 {
            self.row -= 1;
            self.col = self.lines[self.row].len();
        }
    }

    pub fn right(&mut self) {
        if self.col < self.lines[self.row].len() {
            self.col += 1;
        } else if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.col = 0;
        }
    }

    pub fn word_left(&mut self) {
        self.left();
        let l = &self.lines[self.row];
        while self.col > 0 && l[self.col - 1].is_whitespace() {
            self.col -= 1;
        }
        while self.col > 0 && !l[self.col - 1].is_whitespace() {
            self.col -= 1;
        }
    }

    pub fn word_right(&mut self) {
        let l = &self.lines[self.row];
        let n = l.len();
        if self.col >= n {
            return self.right();
        }
        while self.col < n && l[self.col].is_whitespace() {
            self.col += 1;
        }
        while self.col < n && !l[self.col].is_whitespace() {
            self.col += 1;
        }
    }

    /// Returns false if already on the first line.
    pub fn up(&mut self) -> bool {
        if self.row == 0 {
            return false;
        }
        self.row -= 1;
        self.col = self.col.min(self.lines[self.row].len());
        true
    }

    pub fn down(&mut self) -> bool {
        if self.row + 1 >= self.lines.len() {
            return false;
        }
        self.row += 1;
        self.col = self.col.min(self.lines[self.row].len());
        true
    }

    pub fn home(&mut self) {
        self.col = 0;
    }

    pub fn end(&mut self) {
        self.col = self.lines[self.row].len();
    }

    pub fn kill_to_start(&mut self) {
        self.lines[self.row].drain(..self.col);
        self.col = 0;
    }

    pub fn delete_word(&mut self) {
        let start = {
            let l = &self.lines[self.row];
            let mut i = self.col;
            while i > 0 && l[i - 1].is_whitespace() {
                i -= 1;
            }
            while i > 0 && !l[i - 1].is_whitespace() {
                i -= 1;
            }
            i
        };
        if start == self.col {
            return self.backspace();
        }
        self.lines[self.row].drain(start..self.col);
        self.col = start;
    }

    /// The whitespace-delimited word ending at the cursor: (start column, text).
    pub fn word_before_cursor(&self) -> (usize, String) {
        let l = &self.lines[self.row];
        let mut i = self.col;
        while i > 0 && !l[i - 1].is_whitespace() {
            i -= 1;
        }
        (i, l[i..self.col].iter().collect())
    }

    /// Replace the text between `start` and the cursor on the current line.
    pub fn replace_before_cursor(&mut self, start: usize, s: &str) {
        self.lines[self.row].drain(start..self.col);
        self.col = start;
        for c in s.chars() {
            self.lines[self.row].insert(self.col, c);
            self.col += 1;
        }
    }

    /// Soft-wrap into visual rows of at most `width` columns.
    /// Returns rows and the cursor's (row, col) in visual coordinates.
    pub fn layout(&self, width: usize) -> (Vec<String>, (usize, usize)) {
        let width = width.max(2);
        let mut rows = Vec::new();
        let mut cursor = (0, 0);
        for (li, line) in self.lines.iter().enumerate() {
            let mut cur = String::new();
            let mut w = 0;
            let mut placed = false;
            for (ci, &c) in line.iter().enumerate() {
                let x = cw(c);
                if w + x > width - 1 {
                    rows.push(std::mem::take(&mut cur));
                    w = 0;
                }
                if li == self.row && ci == self.col {
                    cursor = (rows.len(), w);
                    placed = true;
                }
                cur.push(c);
                w += x;
            }
            if li == self.row && !placed {
                cursor = (rows.len(), w);
            }
            rows.push(cur);
        }
        (rows, cursor)
    }
}
