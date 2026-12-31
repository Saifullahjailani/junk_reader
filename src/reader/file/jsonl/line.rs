use std::borrow::Cow;

use super::escape::unescape;
use super::lexer::{Lexer, Problem};
use crate::reader::file::columns::Pair;

/// One object, and its text in the file.
#[derive(Debug, PartialEq)]
pub struct Object<'a> {
    pub pairs: Vec<Pair<'a>>,
    pub raw: &'a str,
    /// Where the object starts in the line.
    pub at: usize,
}

/// Why reading stopped.
#[derive(Debug, PartialEq)]
pub enum Stop {
    /// Everything was read.
    End,
    /// The list was closed just before this place.
    ListEnd(usize),
    /// The object that starts here is broken. `cut` means that the text ended
    /// too early, so the rest can be on the next line.
    Broken {
        at: usize,
        cut: bool,
        problem: Problem,
    },
}

/// Reads a line like {"id": 1, "name": "ali"}. A line can also hold several
/// objects, or a part of a list like [{"id": 1}, {"id": 2}].
pub fn parse_line(line: &str) -> Result<Vec<Object<'_>>, Problem> {
    match parse_start(line, false) {
        (_, Stop::Broken { problem, .. }) => Err(problem),
        (objects, _) => Ok(objects),
    }
}

/// Reads all good objects until something is wrong. With `in_list`, it also
/// stops where the list ends.
pub fn parse_start(text: &str, in_list: bool) -> (Vec<Object<'_>>, Stop) {
    let mut lexer = Lexer::new(text);
    let mut objects = Vec::new();

    let mut opened = 0; // lists without rows, like []

    loop {
        while lexer.eat(b',') {}
        if lexer.eat(b'[') {
            opened += 1;
            continue;
        }
        if lexer.eat(b']') {
            if in_list && opened == 0 && ends_list(lexer.rest()) {
                return (objects, Stop::ListEnd(lexer.pos()));
            }
            opened = opened.max(1) - 1;
            continue;
        }
        if lexer.peek().is_none() || (in_list && only_closes(lexer.rest())) {
            return (objects, Stop::End);
        }

        let at = lexer.pos();
        match object(&mut lexer) {
            Ok(pairs) => {
                let raw = lexer.text_from(at);
                objects.push(Object { pairs, raw, at });
            }
            Err(problem) => {
                let unclosed = matches!(problem, Problem::UnclosedString | Problem::UnclosedNested);
                let cut = unclosed || lexer.rest().trim_start().is_empty();
                return (objects, Stop::Broken { at, cut, problem });
            }
        }
    }
}

/// After the list, the wrapper ends or has another key. Anything else means
/// that the ] was a part of a broken object.
fn ends_list(after: &str) -> bool {
    let after = after.trim_start();
    let next = after.strip_prefix(',').unwrap_or(after).trim_start();
    next.is_empty() || after.starts_with('}') || next.starts_with(['"', '\''])
}

/// True for the end of a wrapper, like }}
pub fn only_closes(text: &str) -> bool {
    text.bytes().all(|b| b == b'}' || b.is_ascii_whitespace())
}

/// Reads one object into keys and values.
fn object<'a>(lexer: &mut Lexer<'a>) -> Result<Vec<Pair<'a>>, Problem> {
    let mut pairs = Vec::new();

    if !lexer.eat(b'{') {
        return Err(Problem::NotAnObject);
    }

    let mut more = !lexer.eat(b'}'); // {} has no pairs
    while more {
        lexer.skip_spaces();
        let key = unescape(lexer.string()?);
        if !lexer.eat(b':') {
            return Err(Problem::NoColon);
        }
        pairs.push((key, value(lexer)?));

        more = lexer.eat(b',');
        if !more && !lexer.eat(b'}') {
            return Err(Problem::NoComma);
        }
    }
    Ok(pairs)
}

/// Reads the next value as text. A null becomes empty.
fn value<'a>(lexer: &mut Lexer<'a>) -> Result<Cow<'a, str>, Problem> {
    lexer.skip_spaces();
    match lexer.peek() {
        Some(b'"') => Ok(unescape(lexer.string()?)),
        Some(b'[' | b'{') => Ok(Cow::Borrowed(lexer.nested()?)),
        _ => bare_value(lexer),
    }
}

/// Reads a value without quotes. Python writes None instead of null.
pub fn bare_value<'a>(lexer: &mut Lexer<'a>) -> Result<Cow<'a, str>, Problem> {
    match lexer.bare()? {
        "null" | "None" => Ok(Cow::Borrowed("")),
        text => Ok(Cow::Borrowed(text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Cow<'_, str>, Problem> {
        value(&mut Lexer::new(text))
    }

    #[test]
    fn reads_every_kind_of_value() {
        assert_eq!(read(r#" "a\nb", 1"#).unwrap(), "a\nb");
        assert_eq!(read("1.50}").unwrap(), "1.50");
        assert_eq!(read("[1, 2], 3").unwrap(), "[1, 2]");
        assert_eq!(read(r#"{"a": 1}}"#).unwrap(), r#"{"a": 1}"#);
    }

    #[test]
    fn null_is_empty_but_the_word_null_is_text() {
        assert_eq!(read("null").unwrap(), "");
        assert_eq!(read(r#""null""#).unwrap(), "null");
    }

    #[test]
    fn problems_are_passed_on() {
        assert_eq!(read(r#""ali"#), Err(Problem::UnclosedString));
        assert_eq!(read("[1"), Err(Problem::UnclosedNested));
        assert_eq!(read(" }"), Err(Problem::NoValue));
    }

    fn pairs(line: &str) -> Vec<(String, String)> {
        let mut objects = parse_line(line).unwrap();
        assert_eq!(objects.len(), 1);
        let pairs = objects.remove(0).pairs.into_iter();
        pairs.map(|(k, v)| (k.into(), v.into())).collect()
    }

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    #[test]
    fn reads_a_whole_line() {
        let line = r#"{"id": 1, "name": "ali", "tags": ["a", "b"]}"#;
        let expected = [
            pair("id", "1"),
            pair("name", "ali"),
            pair("tags", r#"["a", "b"]"#),
        ];
        assert_eq!(pairs(line), expected);
    }

    #[test]
    fn spaces_do_not_matter() {
        let expected = [pair("id", "1"), pair("ok", "true")];
        assert_eq!(pairs(r#"{"id":1,"ok":true}"#), expected);
        assert_eq!(pairs(r#"  { "id" : 1 , "ok" : true }  "#), expected);
        assert_eq!(pairs("{ }"), []);
    }

    #[test]
    fn broken_lines_give_a_problem() {
        for (line, problem) in [
            ("[1, 2]", Problem::NotAnObject),
            ("hello", Problem::NotAnObject),
            (r#"{"id" 1}"#, Problem::NoColon),
            (r#"{"id": 1 "ok": 2}"#, Problem::NoComma),
            (r#"{"id": 1"#, Problem::NoComma),
            (r#"{"id": 1,}"#, Problem::NotAString),
            (r#"{"id": 1} x"#, Problem::NotAnObject),
        ] {
            assert_eq!(parse_line(line), Err(problem), "{line}");
        }
    }

    #[test]
    fn reads_lists_and_several_objects() {
        for line in [
            r#"[{"id": 1}, {"id": 2}]"#,
            r#"{"id": 1}{"id": 2},"#,
            r#", {"id": 1} {"id": 2}"#,
        ] {
            let objects = parse_line(line).unwrap();
            let raw: Vec<&str> = objects.iter().map(|object| object.raw).collect();
            assert_eq!(raw, [r#"{"id": 1}"#, r#"{"id": 2}"#], "{line}");
        }
        assert!(parse_line("[").unwrap().is_empty());
    }

    /// Our reader must agree with serde_json on every valid line.
    #[test]
    fn random_lines_match_serde_json() {
        use serde_json::{Map, Value, json};

        let mut seed = 7u64;
        let mut random = |limit: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % limit) as usize
        };
        let words = [
            "ali", r#"a "b""#, r"C:\x\", "é😀", "", "x,y}", "[a]", "null", "\n\t", "\u{1}",
        ];

        for _ in 0..5_000 {
            let mut object = Map::new();
            for number in 0..random(6) {
                let word = words[random(10)];
                let value = match random(6) {
                    0 => Value::Null,
                    1 => json!(random(100_000)),
                    2 => json!(random(2) == 1),
                    3 => json!([word, {"a": word}]),
                    _ => json!(word),
                };
                object.insert(format!("{}{number}", words[random(10)]), value);
            }

            let line = Value::Object(object.clone()).to_string();
            let found = pairs(&line);
            assert_eq!(found.len(), object.len(), "{line}");
            for ((key, text), (other_key, value)) in found.iter().zip(&object) {
                assert_eq!(key, other_key);
                let expected = match value {
                    Value::Null => String::new(),
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                assert_eq!(*text, expected, "{line}");
            }
        }
    }
}
