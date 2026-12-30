use std::borrow::Cow;

/// Removes characters that nobody can see, and the spaces around the text.
pub fn clean_text(text: &str) -> Cow<'_, str> {
    // Most text is plain, and needs no copy.
    if !text
        .chars()
        .any(|c| is_hidden(c) || is_joiner(c) || is_odd_space(c))
    {
        return Cow::Borrowed(text.trim());
    }

    let visible: String = text
        .chars()
        .filter(|c| !is_hidden(*c))
        .map(|c| if is_odd_space(c) { ' ' } else { c })
        .collect();
    let trimmed = visible.trim_matches(|c: char| c.is_whitespace() || is_joiner(c));
    Cow::Owned(trimmed.to_string())
}

fn is_hidden(c: char) -> bool {
    match c {
        '\n' | '\r' | '\t' => false,
        '\u{00AD}' => true,                           // soft hyphen
        '\u{200B}' | '\u{2060}' | '\u{FEFF}' => true, // zero-width spaces
        '\u{200E}' | '\u{200F}' | '\u{061C}' => true, // text direction marks
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => true,
        c => c.is_control(),
    }
}

/// Persian words and joined emoji need these, so they only go at the edges.
fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}')
}

/// Spaces that look normal but are not equal to a normal space.
fn is_odd_space(c: char) -> bool {
    matches!(c, '\u{00A0}' | '\u{2007}' | '\u{202F}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_only_trimmed() {
        assert!(matches!(clean_text(" ali "), Cow::Borrowed("ali")));
        assert_eq!(clean_text("two\nlines\tand José"), "two\nlines\tand José");
    }

    #[test]
    fn hidden_characters_are_removed() {
        assert_eq!(clean_text("ali\u{200B}"), "ali");
        assert_eq!(clean_text("\u{FEFF}id"), "id");
        assert_eq!(clean_text("a\u{0}b\u{AD}c\u{200F}"), "abc");
        assert_eq!(clean_text(" \u{200B} ali \u{200B} "), "ali");
        assert_eq!(clean_text("\u{200B}"), "");
    }

    #[test]
    fn odd_spaces_become_normal() {
        assert_eq!(clean_text("ali\u{A0}omar\u{A0}"), "ali omar");
    }

    #[test]
    fn joiners_inside_text_are_kept() {
        assert_eq!(clean_text("می\u{200C}رود"), "می\u{200C}رود");
        assert_eq!(clean_text("👨\u{200D}👩"), "👨\u{200D}👩");
        assert_eq!(clean_text("ali\u{200C} "), "ali");
    }
}
