use std::borrow::Cow;
use std::str::Chars;

/// Turns escapes like \n and \" into real characters.
/// Text without a backslash is returned as it is, without copying.
pub fn unescape(raw: &str) -> Cow<'_, str> {
    if !raw.contains('\\') {
        return Cow::Borrowed(raw);
    }

    let mut text = String::with_capacity(raw.len());
    let mut chars = raw.chars();

    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => text.push('\n'),
                Some('r') => text.push('\r'),
                Some('t') => text.push('\t'),
                Some('b') => text.push('\u{8}'),
                Some('f') => text.push('\u{c}'),
                Some(c @ ('"' | '\\' | '/' | '\'')) => text.push(c),
                Some('u') => match unicode(&mut chars) {
                    Some(c) => text.push(c),
                    None => text.push_str("\\u"),
                },
                Some(other) => {
                    // Not a real escape, as in C:\dir, so keep both characters.
                    text.push('\\');
                    text.push(other);
                }
                None => text.push('\\'),
            }
        } else {
            text.push(c);
        }
    }

    Cow::Owned(text)
}

/// Reads the code after \u, like 00e9. Emojis use two codes: d83d\ude00.
/// When something is wrong, `chars` does not move.
fn unicode(chars: &mut Chars) -> Option<char> {
    let rest = chars.as_str();
    let first = hex4(rest)?;
    let mut code = first;
    let mut used = 4;

    // The first half of an emoji
    if (0xD800..=0xDBFF).contains(&first) {
        let second = hex4(rest[4..].strip_prefix("\\u")?)?;
        if !(0xDC00..=0xDFFF).contains(&second) {
            return None;
        }
        code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
        used = 10;
    }

    let c = char::from_u32(code)?;
    *chars = rest[used..].chars(); // move past the digits
    Some(c)
}

/// Turns the first 4 hexadecimal digits into a number.
fn hex4(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    if bytes.len() < 4 {
        return None;
    }

    let mut code = 0u32;
    for &b in &bytes[..4] {
        let digit = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return None,
        };
        code = (code << 4) | (digit as u32);
    }

    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_not_copied() {
        assert!(matches!(unescape("ali محمد"), Cow::Borrowed("ali محمد")));
    }

    #[test]
    fn replaces_escapes() {
        assert_eq!(unescape(r#"say \"hi\""#), r#"say "hi""#);
        assert_eq!(unescape(r"one\ntwo\tthree"), "one\ntwo\tthree");
        assert_eq!(unescape(r"a\/b"), "a/b");
    }

    #[test]
    fn a_double_backslash_is_one_backslash() {
        assert_eq!(unescape(r"C:\\new"), r"C:\new");
    }

    #[test]
    fn unknown_escapes_stay() {
        assert_eq!(unescape(r"C:\dir"), r"C:\dir");
        assert_eq!(unescape(r"end\"), r"end\");
    }

    #[test]
    fn reads_unicode_escapes() {
        assert_eq!(unescape(r"Jos\u00e9"), "José");
        assert_eq!(unescape(r"\u0645\u062D\u0645\u062f!"), "محمد!");
    }

    #[test]
    fn bad_unicode_escapes_stay() {
        assert_eq!(unescape(r"\u00"), r"\u00");
        assert_eq!(unescape(r"C:\users\n"), "C:\\users\n");
        assert_eq!(unescape(r"\u00zz"), r"\u00zz");
    }

    #[test]
    fn reads_emojis() {
        assert_eq!(unescape(r"hi \ud83d\ude00!"), "hi 😀!");
        assert_eq!(unescape(r"\uD83D\uDE00\u00e9"), "😀é");
    }

    #[test]
    fn half_emojis_stay() {
        for text in [r"\ud83d", r"\ud83d!", r"\ud83d\u00", r"\ude00", r"\ud83dé"] {
            assert_eq!(unescape(text), text);
        }
        assert_eq!(unescape(r"\ud83d\u00e9"), r"\ud83dé");
    }
}
