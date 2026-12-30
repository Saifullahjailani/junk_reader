/// How a database writes its SQL.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dialect {
    /// 'it\'s' is one text, like in MySQL. Others write 'it''s'.
    pub backslash: bool,
    pub mysql: bool,
    /// Names without quotes are in small letters, like in Postgres.
    pub small_names: bool,
}

impl Dialect {
    /// Guesses the database from the start of the file.
    pub fn detect(sample: &str) -> Self {
        let text = sample.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| text.contains(word));

        let postgres = has(&[
            "postgresql database dump",
            "standard_conforming_strings",
            " from stdin",
            "pg_catalog",
        ]);
        let other = has(&[
            "pragma foreign_keys",
            "sqlite_sequence",
            "set ansi_nulls",
            "[dbo]",
            "set identity_insert",
            "set define off",
            "rem inserting",
        ]);
        let surely_mysql = has(&[
            "-- mysql dump",
            "-- mariadb dump",
            "phpmyadmin sql dump",
            "/*!40101 set",
        ]);
        let mysql = surely_mysql
            || !postgres && !other && has(&["engine=", "insert into `", "auto_increment"]);

        let backslash = if has(&["no_backslash_escapes"]) {
            false
        } else if mysql || has(&["standard_conforming_strings = off"]) {
            true
        } else {
            !postgres && !other && uses_backslash(sample)
        };
        Self {
            backslash,
            mysql,
            small_names: postgres && !mysql,
        }
    }
}

/// 'it\'s' needs the backslash, but 'C:\' does not.
fn uses_backslash(sample: &str) -> bool {
    let mut quotes = sample.match_indices("\\'");
    quotes.any(|(at, _)| {
        let next = sample[at + 2..].chars().next();
        next.is_some_and(|c| c.is_alphanumeric() || c == ' ')
    })
}

/// How the text between the quotes is written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Plain,
    /// With backslashes, like in MySQL.
    Backslash,
    /// E'...' in Postgres
    Escaped,
    /// X'4A'
    Hex,
    /// $$...$$ or q'[...]': nothing inside is special.
    Raw,
    /// U&'\0441'
    Unicode,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Word,
    Number,
    /// A name in "", `` or [].
    Name,
    Text(Style),
    Symbol(char),
    /// ::
    Cast,
    /// ||
    Join,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    /// The text without its quotes.
    pub inner: (usize, usize),
    /// True for the first token on its line.
    pub fresh: bool,
    /// The text has a quote that should have been written twice.
    pub odd: bool,
    pub closed: bool,
}

impl Token {
    pub fn is_word(&self, text: &str, words: &[&str]) -> bool {
        let word = &text[self.start..self.end];
        self.kind == Kind::Word && words.iter().any(|w| w.eq_ignore_ascii_case(word))
    }

    pub fn is(&self, symbol: char) -> bool {
        self.kind == Kind::Symbol(symbol)
    }
}

/// Why there is no next token.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stop {
    /// More of the file is needed.
    More,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// Between the brackets of a row. Quotes that were not escaped are found here.
    Values,
    Statement,
    /// A function or trigger, which can have other statements in its text.
    Routine,
}

/// Splits SQL into tokens. Spaces and comments are left out.
#[derive(Clone, Copy)]
pub struct Lexer<'a> {
    pub text: &'a str,
    pub pos: usize,
    /// True when the text will not get longer.
    pub at_end: bool,
    pub fresh: bool,
    pub dialect: Dialect,
    pub mode: Mode,
}

impl<'a> Lexer<'a> {
    pub fn peek(&self) -> Result<Token, Stop> {
        let mut copy = *self;
        copy.next()
    }

    fn stop(&self) -> Stop {
        if self.at_end { Stop::End } else { Stop::More }
    }

    pub fn next(&mut self) -> Result<Token, Stop> {
        self.skip_spaces()?;
        let rest = &self.text[self.pos..];
        let bytes = rest.as_bytes();
        let start = self.pos;
        let second = bytes.get(1).copied().unwrap_or(0);

        match bytes[0] {
            b'\'' => {
                let style = if self.dialect.backslash {
                    Style::Backslash
                } else {
                    Style::Plain
                };
                return self.quoted(1, style);
            }
            b'"' if self.mode == Mode::Values => {
                let style = if self.dialect.backslash {
                    Style::Backslash
                } else {
                    Style::Plain
                };
                return self.quoted(1, style);
            }
            b'n' | b'N' if second == b'\'' => {
                let style = if self.dialect.backslash {
                    Style::Backslash
                } else {
                    Style::Plain
                };
                return self.quoted(2, style);
            }
            b'e' | b'E' if second == b'\'' => return self.quoted(2, Style::Escaped),
            b'x' | b'X' if second == b'\'' => return self.quoted(2, Style::Hex),
            b'b' | b'B' if second == b'\'' => return self.quoted(2, Style::Plain),
            b'u' | b'U' if second == b'&' && bytes.get(2) == Some(&b'\'') => {
                return self.quoted(3, Style::Unicode);
            }
            b'q' | b'Q' if second == b'\'' && !self.dialect.mysql => {
                if let Some(token) = self.oracle_quoted()? {
                    return Ok(token);
                }
            }
            b'$' if !self.dialect.mysql => {
                if let Some(token) = self.dollar_quoted()? {
                    return Ok(token);
                }
            }
            b'"' | b'`' => {
                if let Some(token) = self.name(bytes[0])? {
                    return Ok(token);
                }
            }
            b'[' if self.mode != Mode::Values => {
                // ARRAY[1] is not a name, but [user] is.
                let before = self.text[..start].chars().next_back();
                let is_name = rest[1..].starts_with(|c: char| c.is_alphabetic() || c == '_')
                    && !before.is_some_and(is_word_char);
                if is_name && let Some(token) = self.name(b']')? {
                    return Ok(token);
                }
            }
            _ => {}
        }

        if rest.starts_with("::") {
            return Ok(self.token(Kind::Cast, 2));
        }
        if rest.starts_with("||") {
            return Ok(self.token(Kind::Join, 2));
        }

        let is_number = bytes[0].is_ascii_digit() || bytes[0] == b'.' && second.is_ascii_digit();
        let first = rest.chars().next().unwrap_or_default();
        if !is_number && !is_word_char(first) {
            return Ok(self.token(Kind::Symbol(first), first.len_utf8()));
        }

        let mut length = first.len_utf8();
        while length < rest.len() {
            let byte = bytes[length];
            // 1.5e-10
            let is_exponent = is_number
                && matches!(byte, b'+' | b'-')
                && matches!(bytes[length - 1], b'e' | b'E')
                && !rest.starts_with("0x")
                && !rest.starts_with("0X")
                && bytes[..length - 1].iter().all(|b| !b.is_ascii_alphabetic())
                && bytes.get(length + 1).is_some_and(u8::is_ascii_digit);
            if is_exponent || is_number && byte == b'.' {
                length += 1;
                continue;
            }
            match rest[length..].chars().next() {
                Some(c) if is_word_char(c) => length += c.len_utf8(),
                _ => break,
            }
        }
        if length + 1 >= rest.len() && !self.at_end {
            return Err(Stop::More); // the word can be longer
        }
        let kind = if is_number { Kind::Number } else { Kind::Word };
        Ok(self.token(kind, length))
    }

    fn token(&mut self, kind: Kind, length: usize) -> Token {
        let start = self.pos;
        self.pos += length;
        Token {
            kind,
            start,
            end: self.pos,
            inner: (start, self.pos),
            fresh: std::mem::replace(&mut self.fresh, false),
            odd: false,
            closed: true,
        }
    }

    /// Goes to the next token. There is at least one byte after this.
    fn skip_spaces(&mut self) -> Result<(), Stop> {
        loop {
            let rest = &self.text[self.pos..];
            let Some(first) = rest.chars().next() else {
                return Err(self.stop());
            };
            if first.is_whitespace() || first == '\u{feff}' {
                self.fresh |= first == '\n';
                self.pos += first.len_utf8();
                continue;
            }
            // The longest thing that is checked at once, such as U&'
            if rest.len() < 4 && !self.at_end {
                return Err(Stop::More);
            }

            let is_line = match rest.strip_prefix("--") {
                // 5--3 is a number in MySQL
                Some(text) => {
                    !self.dialect.mysql || self.fresh || text.starts_with(char::is_whitespace)
                }
                None => first == '#' && self.dialect.mysql,
            };
            if is_line {
                match rest.find('\n') {
                    Some(end) => self.pos += end,
                    None if self.at_end => self.pos = self.text.len(),
                    None => return Err(Stop::More),
                }
                continue;
            }
            if let Some(text) = rest.strip_prefix("/*") {
                match text.find("*/") {
                    Some(end) => self.pos += end + 4,
                    None if self.at_end => self.pos += 2, // never closed
                    None => return Err(Stop::More),
                }
                continue;
            }
            return Ok(());
        }
    }

    /// Reads a text in quotes. `open` is the length of everything before the text.
    fn quoted(&mut self, open: usize, style: Style) -> Result<Token, Stop> {
        let bytes = self.text.as_bytes();
        let from = self.pos + open;
        let quote = bytes[from - 1];
        let backslash = matches!(style, Style::Backslash | Style::Escaped);
        let mut at = from;
        let mut odd = false;

        let found = loop {
            let is_special = |b: &u8| *b == quote || (backslash && *b == b'\\');
            let Some(step) = bytes[at.min(bytes.len())..].iter().position(is_special) else {
                break None;
            };
            at += step;
            if bytes[at] == b'\\' {
                at += 2;
                continue;
            }
            match bytes.get(at + 1) {
                Some(next) if *next == quote => {
                    at += 2;
                    continue;
                }
                None if !self.at_end => return Err(Stop::More),
                _ => {}
            }
            if self.mode != Mode::Values || self.closes(at + 1)? {
                break Some(at);
            }
            odd = true; // 'it's me'
            at += 1;
        };
        if found.is_none() && !self.at_end {
            return Err(Stop::More);
        }

        // An open quote must not hide the statements after it.
        if self.mode == Mode::Statement
            && found.is_none_or(|end| has_statement(&self.text[from..end]))
        {
            return Ok(self.token(Kind::Symbol('\''), open));
        }

        let end = found.unwrap_or(self.text.len());
        let length = found.map_or(end, |end| end + 1) - self.pos;
        let mut token = self.token(Kind::Text(style), length);
        token.inner = (from.min(end), end);
        token.odd = odd;
        token.closed = found.is_some();
        Ok(token)
    }

    /// True when a value can end before `at`.
    fn closes(&self, at: usize) -> Result<bool, Stop> {
        let after = &self.text[at..];
        let rest = after.trim_start();
        if rest.len() < 8 && !self.at_end {
            return Err(Stop::More);
        }
        let Some(first) = rest.chars().next() else {
            return Ok(true);
        };
        if matches!(first, ',' | ')' | ';' | '[' | ']' | '+') {
            return Ok(true);
        }
        if ["::", "||", "--", "/*"].iter().any(|s| rest.starts_with(s)) {
            return Ok(true);
        }
        if rest.len() == after.len() {
            return Ok(false);
        }

        // 'a' 'b' is one text, and CAST('5' AS int)
        let word = rest.split(|c: char| !is_word_char(c)).next();
        let words = [
            "as", "collate", "at", "using", "insert", "go", "create", "on", "union",
        ];
        let is_known = word.is_some_and(|word| words.iter().any(|w| w.eq_ignore_ascii_case(word)));
        let new_line = after[..after.len() - rest.len()].contains('\n');
        Ok(first == '\'' || is_known || (first == '(' && new_line))
    }

    /// Reads q'[it's]' from Oracle.
    fn oracle_quoted(&mut self) -> Result<Option<Token>, Stop> {
        let rest = &self.text[self.pos + 2..];
        let Some(open) = rest.chars().next() else {
            return Ok(None);
        };
        let close = match open {
            '[' => ']',
            '{' => '}',
            '(' => ')',
            '<' => '>',
            c if c.is_alphanumeric() || c.is_whitespace() => return Ok(None),
            c => c,
        };
        let from = open.len_utf8();
        let Some(length) = rest[from..].find(&format!("{close}'")) else {
            return if self.at_end {
                Ok(None)
            } else {
                Err(Stop::More)
            };
        };
        Ok(Some(self.raw(2 + from, length, close.len_utf8() + 1)))
    }

    /// Reads $$it's$$ or $body$it's$body$ from Postgres.
    fn dollar_quoted(&mut self) -> Result<Option<Token>, Stop> {
        let rest = &self.text[self.pos..];
        let Some(end) = rest[1..].find(|c: char| !c.is_alphanumeric() && c != '_') else {
            return if self.at_end {
                Ok(None)
            } else {
                Err(Stop::More)
            };
        };
        let tag = &rest[..end + 2 - usize::from(!rest[end + 1..].starts_with('$'))];
        if !tag.ends_with('$') || tag.len() < 2 || tag.as_bytes()[1].is_ascii_digit() {
            return Ok(None);
        }
        let Some(length) = rest[tag.len()..].find(tag) else {
            return if self.at_end {
                Ok(None)
            } else {
                Err(Stop::More)
            };
        };
        Ok(Some(self.raw(tag.len(), length, tag.len())))
    }

    fn raw(&mut self, open: usize, length: usize, close: usize) -> Token {
        let from = self.pos + open;
        let mut token = self.token(Kind::Text(Style::Raw), open + length + close);
        token.inner = (from, from + length);
        token
    }

    /// Reads a name in quotes. A name never has a line break.
    fn name(&mut self, close: u8) -> Result<Option<Token>, Stop> {
        let from = self.pos + 1;
        let bytes = self.text.as_bytes();
        let mut at = from;
        loop {
            match bytes.get(at) {
                None if self.at_end => return Ok(None),
                None => return Err(Stop::More),
                Some(b'\n') => return Ok(None),
                Some(b) if *b == close => {
                    if bytes.get(at + 1) != Some(&close) {
                        break;
                    }
                    at += 2;
                }
                Some(_) => at += 1,
            }
        }
        let mut token = self.token(Kind::Name, at + 1 - self.pos);
        token.inner = (from, at);
        Ok(Some(token))
    }
}

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(c, '_' | '$' | '#' | '@')
        || (!c.is_ascii() && !c.is_whitespace())
}

/// Finds a line that starts a new statement.
fn has_statement(text: &str) -> bool {
    let starts = |line: &str| {
        ["INSERT INTO ", "CREATE TABLE ", "COPY "]
            .iter()
            .any(|word| starts_with(line, word))
    };
    text.split('\n').skip(1).any(starts)
}

/// Compares without looking at capital letters.
pub fn starts_with(text: &str, word: &str) -> bool {
    text.as_bytes()
        .get(..word.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(word.as_bytes()))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const MYSQL: Dialect = Dialect {
        backslash: true,
        mysql: true,
        small_names: false,
    };
    pub const OTHER: Dialect = Dialect {
        backslash: false,
        mysql: false,
        small_names: false,
    };

    fn tokens(text: &str, dialect: Dialect, mode: Mode) -> Vec<&str> {
        let mut lexer = Lexer {
            text,
            pos: 0,
            at_end: true,
            fresh: true,
            dialect,
            mode,
        };
        std::iter::from_fn(|| lexer.next().ok())
            .map(|token| &text[token.inner.0..token.inner.1])
            .collect()
    }

    #[test]
    fn splits_values() {
        let text = "1, -2.5e-3, 'it''s', NULL /* 'x' */, 'a'::text -- 'c'\n, $$it's$$, q'[it's]'";
        let want = [
            "1", ",", "-", "2.5e-3", ",", "it''s", ",", "NULL", ",", "a", "::", "text", ",",
            "it's", ",", "it's",
        ];
        assert_eq!(tokens(text, OTHER, Mode::Values), want);
    }

    #[test]
    fn backslashes_depend_on_the_database() {
        let mysql = tokens(r"'it\'s', 'C:\\'", MYSQL, Mode::Values);
        assert_eq!(mysql, [r"it\'s", ",", r"C:\\"]);
        let other = tokens(r"'C:\', E'it\'s'", OTHER, Mode::Values);
        assert_eq!(other, [r"C:\", ",", r"it\'s"]);
    }

    #[test]
    fn reads_names() {
        let text = r#"`my table` "a""b" [user id] ARRAY[1]"#;
        let want = ["my table", r#"a""b"#, "user id", "ARRAY", "[", "1", "]"];
        assert_eq!(tokens(text, OTHER, Mode::Statement), want);
    }

    #[test]
    fn finds_the_real_end_of_a_text() {
        assert_eq!(
            tokens("'it's me', 5", OTHER, Mode::Values),
            ["it's me", ",", "5"]
        );
    }

    #[test]
    fn detects_the_database() {
        assert!(Dialect::detect("-- MySQL dump 10.13\n").backslash);
        assert!(!Dialect::detect("-- PostgreSQL database dump\n").backslash);
        assert!(Dialect::detect(r"INSERT INTO t VALUES ('it\'s')").backslash);
        assert!(!Dialect::detect(r"INSERT INTO t VALUES ('C:\', 'x')").backslash);
    }
}
