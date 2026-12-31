use std::collections::HashSet;

use super::escape::unescape;
use super::lexer::Lexer;

/// Names that are data, like {"user_1": [...]}, would make a table for each one.
const MAX_TABLES: usize = 1_000;

/// Moves through an object that holds lists of rows, like
/// {"total": 2, "users": [...], "orders": [...]}.
#[derive(Default)]
pub struct Wrapper {
    /// The keys that lead to this place.
    path: Vec<String>,
    /// The outer object was opened.
    is_open: bool,
    /// There were values that are not in any list since the last one.
    pub has_values: bool,
    names: HashSet<String>,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    /// A list of objects with this name starts just before this place.
    List(String),
    /// More text is needed to go on.
    More,
    /// The outer object was closed.
    Closed,
    /// This is not JSON.
    Broken,
}

impl Wrapper {
    /// Reads until the next list. Gives the place that was reached.
    pub fn step(&mut self, text: &str, at_end: bool) -> (usize, Step) {
        let mut lexer = Lexer::new(text);
        loop {
            while lexer.eat(b',') {}
            let done = lexer.pos();
            let missing = |lexer: &Lexer| match at_end || !lexer.rest().trim().is_empty() {
                true => (done, Step::Broken),
                false => (done, Step::More),
            };
            let Some(next) = lexer.peek() else {
                return (done, Step::More);
            };

            if !self.is_open {
                if !lexer.eat(b'{') {
                    return (done, Step::Broken);
                }
                self.is_open = true;
                continue;
            }
            if lexer.eat(b'}') {
                if self.path.pop().is_none() {
                    self.is_open = false;
                    return (lexer.pos(), Step::Closed);
                }
                continue;
            }

            if !matches!(next, b'"' | b'\'') {
                return (done, Step::Broken);
            }
            let Ok(key) = lexer.quoted(next) else {
                return (done, if at_end { Step::Broken } else { Step::More });
            };
            if !lexer.eat(b':') {
                return missing(&lexer);
            }
            lexer.skip_spaces();

            let start = lexer.pos();
            let read = match lexer.peek() {
                None => return missing(&lexer),
                Some(b'{') => {
                    lexer.eat(b'{');
                    self.path.push(unescape(key).into_owned());
                    continue;
                }
                Some(b'[') => {
                    let mut inside = Lexer::new(lexer.rest());
                    inside.eat(b'[');
                    inside.skip_spaces();
                    match inside.peek() {
                        None if !at_end => return (done, Step::More),
                        Some(b'{') => {
                            let name = self.name(key);
                            if self.names.contains(&name) || self.names.len() < MAX_TABLES {
                                self.names.insert(name.clone());
                                return (start + 1, Step::List(name));
                            }
                        }
                        _ => {}
                    }
                    lexer.nested()
                }
                Some(quote @ (b'"' | b'\'')) => lexer.quoted(quote),
                Some(_) => lexer.bare(),
            };
            let cut = lexer.rest().trim().is_empty(); // 12 can be the start of 125
            match read {
                Ok(_) if cut && !at_end => return (done, Step::More),
                Ok(value) => {
                    self.has_values |= !matches!(value, "null" | "None" | "[]");
                }
                Err(_) if !at_end && matches!(lexer.peek(), Some(b'[' | b'"' | b'\'')) => {
                    return (done, Step::More);
                }
                Err(_) => return (done, Step::Broken),
            }
        }
    }

    /// The name of a list, with the keys that lead to it, like data.users
    fn name(&self, key: &str) -> String {
        let mut name = self.path.join(".");
        if !name.is_empty() {
            name.push('.');
        }
        name + &unescape(key)
    }

    /// True when `text` goes on after a list, and not inside a broken row. A row
    /// would be closed, and then the next one starts.
    pub fn goes_on(&self, mut text: &str) -> bool {
        let mut copy = Self {
            path: self.path.clone(),
            is_open: true,
            ..Self::default()
        };
        loop {
            let (length, step) = copy.step(text, true);
            text = &text[length..];
            match step {
                Step::List(_) => {
                    let mut lexer = Lexer::new(text);
                    if !skip_list(&mut lexer) {
                        return true;
                    }
                    text = &text[lexer.pos()..];
                }
                Step::More => return true,
                Step::Closed => return text.trim().is_empty(),
                Step::Broken => return false,
            }
        }
    }

    /// Goes past something that is not JSON. The next key is after a quote.
    pub fn recover(&mut self, text: &str) -> usize {
        self.has_values = true;
        let mut letters = text.char_indices().skip(1);
        let next = letters.find(|(_, letter)| matches!(letter, '"' | '\'' | '{' | '}' | ','));
        next.map_or(text.len(), |(index, _)| index)
    }
}

/// True when the rows are in lists inside another object. `sample` is the
/// start of the file. False when the objects at the top are the rows.
pub fn is_wrapped(sample: &str) -> bool {
    let mut wrapper = Wrapper::default();
    let mut rest = sample;
    let mut found = false;
    if !rest.trim_start().starts_with('{') {
        return false;
    }

    loop {
        let (length, step) = wrapper.step(rest, true);
        rest = &rest[length..];
        match step {
            Step::List(_) => {
                found = true;
                // The [ was read already, so a new one takes its place.
                let mut lexer = Lexer::new(rest);
                if !skip_list(&mut lexer) {
                    return true; // the sample ends inside the list
                }
                rest = &rest[lexer.pos()..];
            }
            // Another object follows, so this one is only the first row.
            Step::Closed => return found && !rest.trim_start().starts_with('{'),
            Step::More | Step::Broken => return found,
        }
    }
}

/// Goes to the end of a list that is open. False when it does not end.
fn skip_list(lexer: &mut Lexer) -> bool {
    loop {
        lexer.skip_spaces();
        match lexer.peek() {
            None => return false,
            Some(b']') => return lexer.eat(b']'),
            Some(b'[' | b'{') if lexer.nested().is_err() => return false,
            Some(b'"') if lexer.string().is_err() => return false,
            Some(b'[' | b'{' | b'"') => {}
            Some(_) => {
                let next = lexer.rest().char_indices().nth(1);
                lexer.advance(next.map_or(lexer.rest().len(), |(index, _)| index));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of all lists, when the text comes in pieces.
    fn names(text: &str, piece: usize) -> Vec<String> {
        let mut wrapper = Wrapper::default();
        let mut names = Vec::new();
        let (mut pos, mut end) = (0, 0);
        loop {
            let (length, step) = wrapper.step(&text[pos..end], end == text.len());
            pos += length;
            match step {
                Step::List(name) => {
                    names.push(name);
                    let mut lexer = Lexer::new(&text[pos..]);
                    assert!(skip_list(&mut lexer));
                    pos += lexer.pos();
                    end = end.max(pos);
                }
                Step::More if end == text.len() => return names,
                Step::More => end = (end + piece).min(text.len()),
                Step::Broken => pos += wrapper.recover(&text[pos..end]),
                Step::Closed => {}
            }
        }
    }

    #[test]
    fn finds_every_list_with_rows() {
        for (text, want) in [
            (r#"{"total": 12, "users": [{"id": 1}, {"id": 2}]}"#, "users"),
            (
                r#"{"a": [{"x": "]"}], "n": null, "b": {"c": [ {"y": 1} ], "d": [1]}, "e": [{}]}"#,
                "a b.c e",
            ),
            (r#"{"a": [], "b": "[{", "c": {"d": {}}, "e": [[{}]]}"#, ""),
            // Something is wrong between the lists.
            (
                r#"{"a": [{"x": 1}], oops, "b": 1 2, "c": [{"x": 1}]}"#,
                "a c",
            ),
        ] {
            for piece in [1, 2, 3, 7, 1000] {
                assert_eq!(names(text, piece).join(" "), want, "{piece} {text}");
            }
        }
    }

    #[test]
    fn rows_at_the_top_have_no_wrapper() {
        for text in [
            r#"[{"id": 1, "tags": [{"a": 1}]}]"#,
            r#"{"id": 1, "tags": [{"a": 1}]} {"id": 2}"#,
            r#"{"id": 1, "tags": ["a"]}"#,
            "hello",
            "{",
            "",
        ] {
            assert!(!is_wrapped(text), "{text}");
        }
        assert!(is_wrapped(r#"{"data": {"users": [{"id": 1"#)); // the sample ends early
        assert!(is_wrapped(r#"{"users": [{"id": 1}], "page": 1}"#));
    }
}
