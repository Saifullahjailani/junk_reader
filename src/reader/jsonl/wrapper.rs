use super::lexer::Lexer;

/// A list of objects inside another object, like {"total": 2, "users": [...]}.
#[derive(Debug, PartialEq)]
pub struct Wrapped {
    /// Where the list starts in the text.
    pub start: usize,
    /// The keys that lead to the list, like data.users
    pub name: String,
    /// True when there are other values before the list.
    pub has_other_values: bool,
}

/// Finds the list with the rows, from the start of a file. When there are
/// several lists, the longest one is used. `None` when the objects at the
/// top are the rows themselves.
pub fn find_list(sample: &str) -> Option<Wrapped> {
    let mut lexer = Lexer::new(sample);
    if !lexer.eat(b'{') {
        return None;
    }

    let mut path: Vec<&str> = Vec::new();
    let mut keys = 0;
    let mut best: Option<(usize, Wrapped)> = None;

    loop {
        while lexer.eat(b',') {}
        if lexer.eat(b'}') {
            if path.pop().is_some() {
                continue;
            }
            // Another object follows, so this one is only the first row.
            lexer.skip_spaces();
            if lexer.peek() == Some(b'{') {
                return None;
            }
            break;
        }

        let Some(key) = read_key(&mut lexer) else {
            break; // the sample ends here, or the text is broken
        };
        keys += 1;
        lexer.skip_spaces();
        if lexer.eat(b'{') {
            path.push(key);
            continue;
        }

        let start = lexer.pos();
        let is_rows = holds_objects(lexer.rest());
        let complete = skip_value(&mut lexer);
        let length = if complete { lexer.pos() } else { sample.len() } - start;

        if is_rows && best.as_ref().is_none_or(|(longest, _)| length > *longest) {
            path.push(key);
            let wrapped = Wrapped {
                start,
                name: path.join("."),
                has_other_values: keys > path.len(),
            };
            path.pop();
            best = Some((length, wrapped));
        }
        if !complete {
            break;
        }
    }

    best.map(|(_, wrapped)| wrapped)
}

fn read_key<'a>(lexer: &mut Lexer<'a>) -> Option<&'a str> {
    lexer.skip_spaces();
    let quote = lexer.peek()?;
    if !matches!(quote, b'"' | b'\'') {
        return None;
    }
    let key = lexer.quoted(quote).ok()?;
    lexer.eat(b':').then_some(key)
}

/// True for a list that starts like [{
fn holds_objects(text: &str) -> bool {
    let list = text.strip_prefix('[');
    list.is_some_and(|inside| inside.trim_start().starts_with('{'))
}

/// Moves past a value. False when the text ends before the value does.
fn skip_value(lexer: &mut Lexer) -> bool {
    match lexer.peek() {
        Some(quote @ (b'"' | b'\'')) => lexer.quoted(quote).is_ok(),
        Some(b'[') => lexer.nested().is_ok(),
        _ => lexer.bare().is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> Option<String> {
        find_list(text).map(|list| list.name)
    }

    #[test]
    fn finds_the_list_with_the_rows() {
        let text = r#"{"total": 2, "users": [{"id": 1}, {"id": 2}]}"#;
        let list = find_list(text).unwrap();
        assert_eq!(list.name, "users");
        assert!(text[list.start..].starts_with(r#"[{"id": 1}"#));
        assert!(list.has_other_values);

        let deep = r#"{"data": {"users": [{"id": 1"#; // the sample ends early
        assert_eq!(name(deep).unwrap(), "data.users");
        assert!(!find_list(deep).unwrap().has_other_values);
    }

    #[test]
    fn uses_the_longest_list() {
        let text = r#"{"links": [{"a": 1}], "tags": ["x"], "users": [{"id": 1}, {"id": 2}]}"#;
        assert_eq!(name(text).unwrap(), "users");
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
            assert_eq!(name(text), None, "{text}");
        }
    }
}
