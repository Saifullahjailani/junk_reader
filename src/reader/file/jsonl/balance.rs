/// Follows the brackets of an object that uses several lines.
#[derive(Default)]
pub struct Balance {
    depth: usize,
    /// The quote that ends the text we are in, or 0.
    quote: u8,
    /// Python writes {'id': 1}
    single_quotes: bool,
    escaped: bool,
    last: u8, // the last byte that is not a space
    text_ended: bool,
    confused: bool,
}

impl Balance {
    fn new(text: &str) -> Self {
        let first = text.trim_start_matches(['[', '{', ' ']);
        Self {
            single_quotes: first.starts_with('\''),
            ..Self::default()
        }
    }

    /// Reads all of the first line. An object can still be open at its end.
    pub fn start(line: &str) -> Self {
        let mut balance = Self::new(line);
        for byte in line.bytes() {
            balance.step(byte);
        }
        balance
    }

    /// Finds the end of the object at the start of `text`. `None` when it is
    /// not there, or when the quotes are broken.
    pub fn first_end(text: &str) -> Option<usize> {
        let mut balance = Self::new(text);
        for (index, byte) in text.bytes().enumerate() {
            balance.step(byte);
            if balance.confused {
                return None;
            }
            if balance.depth == 0 {
                return Some(index + 1);
            }
        }
        None
    }

    /// The same, but { must end with } and [ with ]
    pub fn matching_end(text: &str) -> Option<usize> {
        let mut balance = Self::new(text);
        let mut open = Vec::new();
        for (index, byte) in text.bytes().enumerate() {
            let in_text = balance.quote != 0;
            balance.step(byte);
            if balance.confused {
                return None;
            }
            match byte {
                _ if in_text => {}
                b'{' => open.push(b'}'),
                b'[' => open.push(b']'),
                b'}' | b']' if open.pop() != Some(byte) => return None,
                _ => {}
            }
            if open.is_empty() && !byte.is_ascii_whitespace() {
                // Text without a bracket at its start is not an object.
                return matches!(byte, b'}' | b']').then_some(index + 1);
            }
        }
        None
    }

    /// True after text like "ali"x, where a quote is missing or too much.
    pub fn is_confused(&self) -> bool {
        self.confused
    }

    pub fn is_open(&self) -> bool {
        self.depth > 0
    }

    /// Reads the next line, and gives the place where the object ends.
    pub fn feed(&mut self, line: &str) -> Option<usize> {
        for (index, byte) in line.bytes().enumerate() {
            self.step(byte);
            if self.depth == 0 {
                return Some(index + 1);
            }
        }
        None
    }

    /// True when `line` starts a new object, so the open one was cut.
    /// `indent` is how many spaces stand before the open one.
    pub fn is_cut_by(&self, line: &str, indent: usize) -> bool {
        let spaces = line.len() - line.trim_start().len();
        let new_object = line.trim_start().starts_with('{');
        let key_expected = self.depth == 1 && self.last != b':';
        new_object && (self.quote != 0 || key_expected || spaces <= indent)
    }

    fn step(&mut self, byte: u8) {
        if self.quote != 0 {
            if self.escaped {
                self.escaped = false;
            } else if byte == b'\\' {
                self.escaped = true;
            } else if byte == self.quote {
                self.quote = 0;
                self.text_ended = true;
            }
        } else {
            if self.text_ended && !byte.is_ascii_whitespace() {
                self.text_ended = false;
                self.confused |= !matches!(byte, b',' | b':' | b'}' | b']');
            }
            match byte {
                b'{' => self.depth += 1,
                b'[' if self.depth > 0 => self.depth += 1, // not the list around all objects
                b'"' if self.depth > 0 => self.quote = byte,
                b'\'' if self.depth > 0 && self.single_quotes => self.quote = byte,
                b'}' | b']' => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
        }
        if !byte.is_ascii_whitespace() {
            self.last = byte;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brackets_must_match() {
        for (text, expected) in [
            (r#"{"a": [1]}, x"#, Some(10)),
            (" {}", Some(3)),
            (r#"{"a": [1}]"#, None),
            (r#"{"a": 1"#, None),
            ("é {}", None),
            ("", None),
        ] {
            assert_eq!(Balance::matching_end(text), expected, "{text}");
        }
    }

    #[test]
    fn finds_the_end_on_a_later_line() {
        let mut balance = Balance::start("[{");
        assert!(balance.is_open());
        assert_eq!(balance.feed(r#"  "a": ["}", {"b": 1}],"#), None);
        assert_eq!(balance.feed("}, {"), Some(1));
        assert!(!Balance::start(r#"{"a": "{"}"#).is_open());
    }

    #[test]
    fn a_new_object_means_the_last_one_was_cut() {
        let new = r#"{"id": 2}"#;
        for first in [r#"{"id": 1,"#, r#"{"name": "al"#, r#"{"tags": ["a","#] {
            assert!(Balance::start(first).is_cut_by(new, 0), "{first}");
        }
        // Here the object belongs to the list.
        let first = r#"{"items": ["#;
        assert!(!Balance::start(first).is_cut_by("  {\"id\": 2}", 0));
    }

    #[test]
    fn finds_the_end_of_the_first_object() {
        assert_eq!(Balance::first_end(r#"{"a": "}",}, {"a": 2}"#), Some(11));
        assert_eq!(Balance::first_end(r#"{"a": "x}, {"a": 2}"#), None);
        assert_eq!(Balance::first_end(r#"{"a": 1"#), None);
    }
}
