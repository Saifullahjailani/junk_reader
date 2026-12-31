use crate::primitives::Dialect;

/// Splits the text of one record into values.
pub struct Spliter {
    delimiter: String,
    quote: Option<char>,
    values: Vec<String>, // finished values
    current: String,     // the value being read
    in_quotes: bool,
    backslash_quotes: bool,      // this value has \" in it
    pub after_quotes: bool,      // the closing quote of this value was read
    many_lines: bool,            // this value continued on another line
    pub text_after_quotes: bool, // like "ali" x
    pub broken_quotes: bool,     // the same, in a value of many lines
}

impl Spliter {
    pub fn new(dialect: &Dialect) -> Self {
        Self {
            delimiter: dialect.delimiter.clone(),
            quote: dialect.quote,
            values: Vec::new(),
            current: String::new(),
            in_quotes: false,
            backslash_quotes: false,
            after_quotes: false,
            many_lines: false,
            text_after_quotes: false,
            broken_quotes: false,
        }
    }

    pub fn in_quotes(&self) -> bool {
        self.in_quotes
    }

    pub fn feed(&mut self, text: &str) {
        let mut rest = text;

        while let Some(c) = rest.chars().next() {
            let is_quote = Some(c) == self.quote;
            let mut used = c.len_utf8();

            if self.in_quotes {
                if c == '\\' && self.is_backslash_quote(&rest[used..]) {
                    self.current.extend(self.quote); // \" means one "
                    self.backslash_quotes = true;
                    used += self.quote.map_or(0, char::len_utf8);
                } else if !is_quote {
                    self.many_lines |= c == '\n';
                    self.current.push(c);
                } else if rest[used..].starts_with(c) {
                    self.current.push(c); // "" inside quotes means one "
                    used *= 2;
                } else {
                    self.in_quotes = false;
                    self.after_quotes = true;
                }
            } else if !self.delimiter.is_empty() && rest.starts_with(&self.delimiter) {
                self.values.push(std::mem::take(&mut self.current));
                self.backslash_quotes = false;
                self.after_quotes = false;
                self.many_lines = false;
                used = self.delimiter.len();
            } else if is_quote && !self.after_quotes && self.current.trim().is_empty() {
                self.current.clear(); // spaces before the quote
                self.in_quotes = true;
            } else {
                if self.after_quotes && !c.is_whitespace() {
                    self.text_after_quotes |= !self.many_lines;
                    self.broken_quotes |= self.many_lines;
                }
                self.current.push(c);
            }

            rest = &rest[used..];
        }
    }

    /// Decides if the quote after a backslash is text. In "C:\files\" the last
    /// quote closes the value, but in "a \"b\" c" both inner quotes are text.
    fn is_backslash_quote(&self, after_backslash: &str) -> bool {
        let Some(after) = self.quote.and_then(|q| after_backslash.strip_prefix(q)) else {
            return false;
        };

        if let Some(after_two) = self.quote.and_then(|q| after.strip_prefix(q)) {
            return self.value_ends(after_two); // "say \"hi\""
        }
        self.backslash_quotes || !self.value_ends(after)
    }

    fn value_ends(&self, rest: &str) -> bool {
        let trimmed = rest.trim_start_matches(' ');
        trimmed.is_empty()
            || rest.starts_with(&self.delimiter)
            || trimmed.starts_with(&self.delimiter)
    }

    /// Adds the last value and returns them all.
    pub fn finish(mut self) -> Vec<String> {
        self.values.push(self.current);
        self.values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(delimiter: &str, text: &str) -> Vec<String> {
        let dialect = Dialect {
            delimiter: delimiter.to_string(),
            ..Default::default()
        };
        let mut spliter = Spliter::new(&dialect);
        spliter.feed(text);
        spliter.finish()
    }

    #[test]
    fn splits_plain_values() {
        assert_eq!(split(",", "1,ali,"), ["1", "ali", ""]);
    }

    #[test]
    fn splits_on_long_delimiters() {
        assert_eq!(split("||", "1||a|b"), ["1", "a|b"]);
    }

    #[test]
    fn handles_quotes() {
        assert_eq!(split(",", r#"1,"Smith, John""#), ["1", "Smith, John"]);
        assert_eq!(split(",", r#""say ""hi""",2"#), [r#"say "hi""#, "2"]);
        assert_eq!(split(",", r#"5" screen,2"#), [r#"5" screen"#, "2"]);
    }

    #[test]
    fn spaces_before_quotes_are_ignored() {
        assert_eq!(split(",", r#"1, "a, b",x"#), ["1", "a, b", "x"]);
        assert_eq!(split(",", r#"1,5" pipe"#), ["1", r#"5" pipe"#]);
    }

    #[test]
    fn backslash_quotes_are_text() {
        assert_eq!(split(",", r#""a \"b\", c",x"#), [r#"a "b", c"#, "x"]);
        assert_eq!(split(",", r#""say \"hi\"",x"#), [r#"say "hi""#, "x"]);
        assert_eq!(split(",", r#""\"hi\"""#), [r#""hi""#]);
    }

    #[test]
    fn paths_can_end_with_a_backslash() {
        assert_eq!(split(",", r#""C:\files\",x"#), [r"C:\files\", "x"]);
        assert_eq!(split(",", r#"1,"C:\files\""#), ["1", r"C:\files\"]);
        assert_eq!(split(",", r#""a\""b",x"#), [r#"a\"b"#, "x"]);
    }
}
