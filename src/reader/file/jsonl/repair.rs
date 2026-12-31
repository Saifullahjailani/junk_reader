use std::borrow::Cow;

use super::escape::unescape;
use super::lexer::Lexer;
use super::line::{Object, bare_value};
use crate::reader::file::columns::Pair;

const CUT: &str = "kept what was left of a cut line";
const OUTSIDE: &str = "skipped text outside the object";
const UNREADABLE: &str = "skipped unreadable text";
const EXTRA_COMMA: &str = "removed an extra comma";
const NO_COMMA: &str = "added a missing comma";
const NO_COLON: &str = "added a missing colon";
const NO_VALUE: &str = "filled a missing value";
const OPEN_QUOTE: &str = "closed an open quote";
const INNER_QUOTES: &str = "kept quotes inside a text";
const SINGLE_QUOTES: &str = "read single quotes";
const BARE_KEY: &str = "read a key without quotes";

/// What could be saved from a broken line, and what was done to it.
pub struct Repaired<'a> {
    pub objects: Vec<Object<'a>>,
    pub fixes: Vec<&'static str>,
}

/// Reads a broken line and keeps as much as possible.
pub fn repair(line: &str) -> Repaired<'_> {
    let mut repairer = Repairer {
        lexer: Lexer::new(line),
        fixes: Vec::new(),
    };
    let mut objects = Vec::new();

    loop {
        repairer.lexer.skip_list_symbols();
        if repairer.lexer.peek().is_none() {
            break;
        }

        let start = repairer.lexer.pos();
        if !repairer.lexer.eat(b'{') {
            repairer.note(OUTSIDE);
            let rest = repairer.lexer.rest();
            repairer.lexer.advance(rest.find('{').unwrap_or(rest.len()));
        } else if let Some(pairs) = repairer.object() {
            let raw = repairer.lexer.text_from(start);
            objects.push(Object {
                pairs,
                raw,
                at: start,
            });
        }
    }

    Repaired {
        objects,
        fixes: repairer.fixes,
    }
}

struct Repairer<'a> {
    lexer: Lexer<'a>,
    fixes: Vec<&'static str>,
}

impl<'a> Repairer<'a> {
    fn note(&mut self, fix: &'static str) {
        if !self.fixes.contains(&fix) {
            self.fixes.push(fix);
        }
    }

    /// Reads the pairs after a `{`. Gives `None` for text like "{hello}".
    fn object(&mut self) -> Option<Vec<Pair<'a>>> {
        let mut pairs = Vec::new();
        let mut closed = false;
        let mut all_good = true;

        while !closed {
            self.lexer.skip_spaces();
            match self.lexer.peek() {
                None => {
                    self.note(CUT);
                    break;
                }
                Some(b'}') => {
                    self.lexer.advance(1);
                    closed = true;
                }
                Some(b',') => {
                    self.lexer.advance(1);
                    self.note(EXTRA_COMMA);
                }
                _ => {
                    let pair = self.pair();
                    let found = pair.is_some();
                    all_good &= found;
                    pairs.extend(pair);
                    self.after_pair(found);
                }
            }
        }

        // {} is a real object without values
        (!pairs.is_empty() || (closed && all_good)).then_some(pairs)
    }

    fn after_pair(&mut self, found: bool) {
        if self.lexer.eat(b',') {
            self.lexer.skip_spaces();
            if self.lexer.peek() == Some(b'}') {
                self.note(EXTRA_COMMA);
            }
        } else if found && !matches!(self.lexer.peek(), None | Some(b'}')) {
            self.note(NO_COMMA);
        }
    }

    fn pair(&mut self) -> Option<Pair<'a>> {
        let start = self.lexer.pos();
        let quote = self.lexer.peek().filter(|b| matches!(b, b'"' | b'\''));

        if let Some(quote) = quote {
            match self.lexer.quoted(quote) {
                Ok(key) => {
                    if quote == b'\'' {
                        self.note(SINGLE_QUOTES);
                    }
                    if self.lexer.eat(b':') {
                        return Some((unescape(key), self.value()));
                    }
                    if !key.contains(':') {
                        return self.pair_without_colon(key);
                    }
                }
                Err(_) if !self.lexer.rest().contains(':') => {
                    self.lexer.advance(self.lexer.rest().len());
                    self.note(CUT);
                    return None;
                }
                Err(_) => {}
            }
            // The quote of the key was never closed: {"id: 1}
            self.note(OPEN_QUOTE);
            self.lexer.go_to(start + 1);
        }

        let rest = self.lexer.rest();
        let end = rest.find([':', ',', '}']).unwrap_or(rest.len());
        let key = rest[..end].trim_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'');
        if key.is_empty() || !rest[end..].starts_with(':') {
            self.note(UNREADABLE);
            self.lexer.advance(end.max(1).min(rest.len()));
            return None;
        }

        if quote.is_none() {
            self.note(BARE_KEY);
        }
        self.lexer.advance(end + 1);
        Some((unescape(key), self.value()))
    }

    fn pair_without_colon(&mut self, key: &'a str) -> Option<Pair<'a>> {
        match self.lexer.peek() {
            None => {
                self.note(CUT);
                None
            }
            Some(b',' | b'}') => {
                self.note(NO_VALUE);
                Some((unescape(key), Cow::Borrowed("")))
            }
            _ => {
                self.note(NO_COLON);
                Some((unescape(key), self.value()))
            }
        }
    }

    fn value(&mut self) -> Cow<'a, str> {
        self.lexer.skip_spaces();
        match self.lexer.peek() {
            Some(quote @ (b'"' | b'\'')) => self.quoted_value(quote),
            Some(b'[' | b'{') => match self.lexer.nested() {
                Ok(text) => Cow::Borrowed(text),
                Err(_) => {
                    self.note(CUT);
                    Cow::Borrowed(self.take_rest())
                }
            },
            _ => match bare_value(&mut self.lexer) {
                Ok(text) => text,
                Err(_) => {
                    self.note(NO_VALUE);
                    Cow::Borrowed("")
                }
            },
        }
    }

    fn quoted_value(&mut self, quote: u8) -> Cow<'a, str> {
        let start = self.lexer.pos() + 1;
        if quote == b'\'' {
            self.note(SINGLE_QUOTES);
        }

        let Ok(text) = self.lexer.quoted(quote) else {
            let inside = &self.take_rest()[1..];
            return match inside.strip_suffix('}') {
                Some(inside) => {
                    self.note(OPEN_QUOTE); // {"name": "ali}
                    self.lexer.go_to(start + inside.len());
                    unescape(inside)
                }
                None => {
                    self.note(CUT); // {"name": "al
                    unescape(inside)
                }
            };
        };

        let after = self.lexer.rest().trim_start();
        if after.is_empty() || after.starts_with([',', '}', ']', '"', '\'']) {
            return unescape(text);
        }

        // In {"name": "ali, "city": "x"} the second quote opens the next key.
        if starts_with_key_end(after, quote) {
            self.note(OPEN_QUOTE);
            let value = text.trim_end().trim_end_matches(',');
            self.lexer.go_to(start + value.len());
            return unescape(value.trim_end());
        }

        // In "say "hi" to ali" the text ends at the last quote.
        self.lexer.go_to(start);
        let inside = self.lexer.rest();
        match last_quote(inside, quote) {
            Some(end) => {
                self.note(INNER_QUOTES);
                self.lexer.advance(end + 1);
                unescape(&inside[..end])
            }
            None => {
                self.lexer.advance(text.len() + 1);
                unescape(text)
            }
        }
    }

    fn take_rest(&mut self) -> &'a str {
        let rest = self.lexer.rest();
        self.lexer.advance(rest.len());
        rest.trim_end()
    }
}

/// True for text like `city": "Kabul"`.
fn starts_with_key_end(text: &str, quote: u8) -> bool {
    let end = text.find([char::from(quote), ',', '}', ':']);
    end.is_some_and(|end| {
        text.as_bytes()[end] == quote && text[end + 1..].trim_start().starts_with(':')
    })
}

/// Finds the first quote that has a `,` or `}` after it, or nothing.
fn last_quote(text: &str, quote: u8) -> Option<usize> {
    let mut quotes = text.match_indices(char::from(quote));
    let found = quotes.find(|(index, _)| {
        let after = text[index + 1..].trim_start();
        let escaped = text[..*index].ends_with('\\');
        !escaped && (after.is_empty() || after.starts_with([',', '}']))
    });
    found.map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(line: &str, pairs: &[(&str, &str)], fixes: &[&str]) {
        let repaired = repair(line);
        assert_eq!(repaired.objects.len(), 1, "{line}");
        let found: Vec<(&str, &str)> = repaired.objects[0]
            .pairs
            .iter()
            .map(|(key, value)| (key.as_ref(), value.as_ref()))
            .collect();
        assert_eq!(found, pairs, "{line}");
        assert_eq!(repaired.fixes, fixes, "{line}");
    }

    #[test]
    fn fixes_commas_and_colons() {
        let pairs = [("id", "1"), ("name", "ali")];
        check(r#"{"id": 1, "name": "ali",}"#, &pairs, &[EXTRA_COMMA]);
        check(r#"{"id": 1,, "name": "ali"}"#, &pairs, &[EXTRA_COMMA]);
        check(r#"{"id": 1 "name": "ali"}"#, &pairs, &[NO_COMMA]);
        check(r#"{"id" 1, "name": "ali"}"#, &pairs, &[NO_COLON]);
    }

    #[test]
    fn fixes_quotes() {
        let pairs = [("id", "1"), ("name", "ali")];
        check("{'id': 1, 'name': 'ali'}", &pairs, &[SINGLE_QUOTES]);
        check(r#"{id: 1, name: "ali"}"#, &pairs, &[BARE_KEY]);
        check(r#"{"id": 1, "name": "ali}"#, &pairs, &[OPEN_QUOTE]);
        check(r#"{"id: 1, "name": "ali"}"#, &pairs, &[OPEN_QUOTE]);
        check(
            r#"{"name": "ali, "city": "Kabul"}"#,
            &[("name", "ali"), ("city", "Kabul")],
            &[OPEN_QUOTE],
        );
        check(
            r#"{"note": "say "hi" to ali", "id": 1}"#,
            &[("note", r#"say "hi" to ali"#), ("id", "1")],
            &[INNER_QUOTES],
        );
        check(
            "{'a': 'it's ok'}",
            &[("a", "it's ok")],
            &[SINGLE_QUOTES, INNER_QUOTES],
        );
    }

    #[test]
    fn keeps_what_is_left_of_a_cut_line() {
        let id = ("id", "1");
        check(r#"{"id": 1"#, &[id], &[CUT]);
        check(r#"{"id": 1, "na"#, &[id], &[CUT]);
        check(r#"{"id": 1, "name": "al"#, &[id, ("name", "al")], &[CUT]);
        check(
            r#"{"id": 1, "tags": ["a", "#,
            &[id, ("tags", r#"["a","#)],
            &[CUT],
        );
    }

    #[test]
    fn missing_values_are_empty() {
        let pairs = [("id", ""), ("ok", "true")];
        check(r#"{"id": , "ok": true}"#, &pairs, &[NO_VALUE]);
        check(r#"{"id", "ok": true}"#, &pairs, &[NO_VALUE]);
    }

    #[test]
    fn skips_text_around_the_object() {
        check(r#"10:15 INFO {"id": 1}"#, &[("id", "1")], &[OUTSIDE]);
        check(r#"{"id": 1}} x"#, &[("id", "1")], &[OUTSIDE]);
    }

    #[test]
    fn normal_text_is_not_an_object() {
        for line in ["hello", "hello {name}", "{", "}", "{:", "[1, 2]", "{,}x{"] {
            assert!(
                repair(line).objects.iter().all(|o| o.pairs.is_empty()),
                "{line}"
            );
        }
        assert!(repair("hello {name}").objects.is_empty());
    }
}
