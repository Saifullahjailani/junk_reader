/// What is wrong at this place in the line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Problem {
    NotAString,
    UnclosedString,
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

    pub fn string(&mut self) -> Result<&'a str, Problem> {
        if self.peek() != Some(b'"') {
            return Err(Problem::NotAString);
        }

        let bytes = self.text.as_bytes();
        let start = self.pos + 1; // just after the opening quote
        let mut end = start;

        while end < bytes.len() {
            match bytes[end] {
                b'"' => {
                    self.pos = end + 1; // just after the closing quote
                    return Ok(&self.text[start..end]);
                }
                b'\\' => end += 2, // jump over \" and \\
                _ => end += 1,
            }
        }

        Err(Problem::UnclosedString)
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
}
