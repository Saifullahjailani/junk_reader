/// What is wrong at this place in the line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Problem {
    NotAString,
    UnclosedString,
    NoValue,
    NotNested,
    UnclosedNested,
    NotAnObject,
    NoColon,
    NoComma,
}

/// Moves through one line, byte by byte.
pub struct Lexer<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, pos: 0 }
    }

    /// Looks at the next byte without moving. `None` at the end.
    pub fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    /// Moves past spaces, tabs and line breaks.
    pub fn skip_spaces(&mut self) {
        while let Some(b) = self.peek() {
            if !b.is_ascii_whitespace() {
                break;
            }
            self.pos += 1;
        }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn go_to(&mut self, pos: usize) {
        self.pos = pos;
    }

    pub fn advance(&mut self, bytes: usize) {
        self.pos += bytes;
    }

    /// The text that was not read yet.
    pub fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    /// The text from `start` to here.
    pub fn text_from(&self, start: usize) -> &'a str {
        &self.text[start..self.pos]
    }

    /// Skips the symbols between objects, so [{"id": 1}, {"id": 2}] works too.
    pub fn skip_list_symbols(&mut self) {
        while self.eat(b'[') || self.eat(b',') || self.eat(b']') {}
    }

    /// Skips spaces, and then `symbol` if it is next. Tells if it was there.
    pub fn eat(&mut self, symbol: u8) -> bool {
        self.skip_spaces();
        let found = self.peek() == Some(symbol);
        if found {
            self.pos += 1;
        }
        found
    }

    /// Reads "ali" and returns the text between the quotes.
    /// When something is wrong, the lexer does not move.
    pub fn string(&mut self) -> Result<&'a str, Problem> {
        self.quoted(b'"')
    }

    /// The same for any quote, because broken files also use 'ali'.
    pub fn quoted(&mut self, quote: u8) -> Result<&'a str, Problem> {
        if self.peek() != Some(quote) {
            return Err(Problem::NotAString);
        }

        let bytes = self.text.as_bytes();
        let start = self.pos + 1; // just after the opening quote
        let mut end = start;

        while end < bytes.len() {
            match bytes[end] {
                b if b == quote => {
                    self.pos = end + 1; // just after the closing quote
                    return Ok(&self.text[start..end]);
                }
                b'\\' => end += 2, // jump over \" and \\
                _ => end += 1,
            }
        }

        Err(Problem::UnclosedString)
    }

    /// Reads a value without quotes, like 1.50, true or null.
    /// When there is no value, the lexer does not move.
    pub fn bare(&mut self) -> Result<&'a str, Problem> {
        let rest = &self.text[self.pos..];
        let end = rest.find([',', '}', ']', '"']).unwrap_or(rest.len());
        let value = rest[..end].trim_end();

        if value.is_empty() {
            return Err(Problem::NoValue);
        }

        self.pos += value.len();
        Ok(value)
    }

    /// Reads a list or an object, like [1, 2], and returns it as text.
    /// When something is wrong, the lexer does not move.
    pub fn nested(&mut self) -> Result<&'a str, Problem> {
        if !matches!(self.peek(), Some(b'[' | b'{')) {
            return Err(Problem::NotNested);
        }

        let start = self.pos;
        let mut depth = 0;

        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    if self.string().is_err() {
                        break;
                    }
                    continue; // `string` already moved past the closing quote
                }
                b'[' | b'{' => depth += 1,
                b']' | b'}' => depth -= 1,
                _ => {}
            }

            self.pos += 1;
            if depth == 0 {
                return Ok(&self.text[start..self.pos]);
            }
        }

        self.pos = start;
        Err(Problem::UnclosedNested)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_string() {
        let mut lexer = Lexer::new(r#"  "ali": 1"#);
        lexer.skip_spaces();
        assert_eq!(lexer.string(), Ok("ali"));
        assert_eq!(lexer.peek(), Some(b':'));
    }

    #[test]
    fn escaped_quotes_do_not_end_the_string() {
        assert_eq!(Lexer::new(r#""a \"b\" c""#).string(), Ok(r#"a \"b\" c"#));
        assert_eq!(Lexer::new(r#""C:\\""#).string(), Ok(r"C:\\"));
    }

    #[test]
    fn reads_other_alphabets() {
        assert_eq!(Lexer::new(r#""محمد 😀""#).string(), Ok("محمد 😀"));
        assert_eq!(Lexer::new(r#""""#).string(), Ok(""));
    }

    #[test]
    fn reports_bad_strings() {
        assert_eq!(Lexer::new("ali").string(), Err(Problem::NotAString));
        assert_eq!(Lexer::new("").string(), Err(Problem::NotAString));
        for text in [r#"""#, r#""ali"#, r#""ali\"#, r#""ali\""#] {
            let mut lexer = Lexer::new(text);
            assert_eq!(lexer.string(), Err(Problem::UnclosedString));
            assert_eq!(lexer.peek(), Some(b'"')); // it did not move
        }
    }

    #[test]
    fn reads_values_without_quotes() {
        for text in ["1", "-1.50", "2e10", "true", "null", "12345678901234567890"] {
            assert_eq!(Lexer::new(text).bare(), Ok(text));
        }
    }

    #[test]
    fn bare_values_end_at_a_symbol() {
        for text in ["12, 3", "12}", "12]", "12  }", r#"12 "name""#] {
            assert_eq!(Lexer::new(text).bare(), Ok("12"), "{text}");
        }

        let mut lexer = Lexer::new("12 }");
        lexer.bare().unwrap();
        lexer.skip_spaces();
        assert_eq!(lexer.peek(), Some(b'}'));
    }

    #[test]
    fn messy_bare_values_are_kept() {
        assert_eq!(Lexer::new("NaN}").bare(), Ok("NaN"));
        assert_eq!(Lexer::new("ali omar}").bare(), Ok("ali omar"));
        assert_eq!(Lexer::new("10:15,").bare(), Ok("10:15"));
        assert_eq!(Lexer::new("محمد}").bare(), Ok("محمد"));
    }

    #[test]
    fn missing_values_are_a_problem() {
        for text in ["", ",", "}", "  }"] {
            let mut lexer = Lexer::new(text);
            assert_eq!(lexer.bare(), Err(Problem::NoValue), "{text}");
            assert_eq!(lexer.peek(), text.bytes().next()); // it did not move
        }
    }

    #[test]
    fn reads_nested_values() {
        for text in ["[]", "[1, [2, 3], 4]", r#"{"city": {"name": "Kabul"}}"#] {
            let line = format!("{text}, 5");
            let mut lexer = Lexer::new(&line);
            assert_eq!(lexer.nested(), Ok(text));
            assert_eq!(lexer.peek(), Some(b','));
        }
    }

    #[test]
    fn brackets_in_strings_do_not_count() {
        let text = r#"["a]", "}\"]"]"#;
        assert_eq!(Lexer::new(text).nested(), Ok(text));
    }

    #[test]
    fn deep_nesting_is_fine() {
        let text = "[".repeat(100_000) + &"]".repeat(100_000);
        assert_eq!(Lexer::new(&text).nested(), Ok(text.as_str()));
    }

    #[test]
    fn reports_bad_nested_values() {
        assert_eq!(Lexer::new("1").nested(), Err(Problem::NotNested));
        for text in ["[1, 2", r#"{"a": [1}"#, r#"["ali]"#] {
            let mut lexer = Lexer::new(text);
            assert_eq!(lexer.nested(), Err(Problem::UnclosedNested), "{text}");
            assert_eq!(lexer.peek(), text.bytes().next()); // it did not move
        }
    }

    #[test]
    fn eats_one_symbol() {
        let mut lexer = Lexer::new("  : 1");
        assert!(!lexer.eat(b','));
        assert!(lexer.eat(b':'));
        assert!(!lexer.eat(b':'));
        assert_eq!(lexer.peek(), Some(b'1'));
    }
}
