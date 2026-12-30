use std::borrow::Cow;

use super::escape::unescape;
use super::lexer::{Lexer, Problem};

/// Reads the next value as text. A null becomes empty.
fn value<'a>(lexer: &mut Lexer<'a>) -> Result<Cow<'a, str>, Problem> {
    lexer.skip_spaces();
    match lexer.peek() {
        Some(b'"') => Ok(unescape(lexer.string()?)),
        Some(b'[' | b'{') => Ok(Cow::Borrowed(lexer.nested()?)),
        _ => match lexer.bare()? {
            "null" => Ok(Cow::Borrowed("")),
            text => Ok(Cow::Borrowed(text)),
        },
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
}
