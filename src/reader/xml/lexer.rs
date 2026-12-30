use std::borrow::Cow;

#[derive(Debug, PartialEq)]
pub enum Token<'a> {
    /// <user id="1"> or <user/>, which is closed right away.
    Open {
        name: &'a str,
        attributes: &'a str,
        closed: bool,
    },
    /// </user>
    Close(&'a str),
    Text(&'a str),
    /// Text that is used as it is: <![CDATA[a < b]]>
    Raw(&'a str),
    /// Comments and other things without values.
    Nothing,
    /// A < that does not start a tag.
    Stray,
    /// The start of a comment or CDATA that has no end.
    Unclosed,
    /// The text ended in the middle of a tag.
    Cut,
}

/// Moves through XML, one tag or text at a time.
pub struct Lexer<'a> {
    text: &'a str,
    pos: usize,
    /// False when more text can follow later.
    at_end: bool,
}

impl<'a> Lexer<'a> {
    pub fn new(text: &'a str, pos: usize, at_end: bool) -> Self {
        Self { text, pos, at_end }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    /// Reads the next token. `None` when nothing is left, or when more text
    /// is needed to know where the token ends.
    pub fn next(&mut self) -> Option<Token<'a>> {
        let rest = &self.text[self.pos..];
        if rest.is_empty() {
            return None;
        }

        let Some(tag) = rest.strip_prefix('<') else {
            let end = match rest.find('<') {
                Some(end) => end,
                None if self.at_end => rest.len(),
                None => return None,
            };
            return Some(self.take(end, Token::Text(&rest[..end])));
        };

        // Enough to tell <!-- and <![CDATA[ apart.
        if tag.len() < 8 && !self.at_end && !tag.contains('>') {
            return None;
        }
        for (start, end) in [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")] {
            if let Some(inside) = rest.strip_prefix(start) {
                return match inside.find(end) {
                    // It starts again before it ends, so the first end is missing.
                    Some(length) if start != "<?" && inside[..length].contains(start) => {
                        Some(self.take(start.len(), Token::Unclosed))
                    }
                    Some(length) => {
                        let token = match start {
                            "<![CDATA[" => Token::Raw(&inside[..length]),
                            _ => Token::Nothing,
                        };
                        Some(self.take(start.len() + length + end.len(), token))
                    }
                    // Never closed, so it must not hide the rows after it.
                    None if self.at_end => Some(self.take(start.len(), Token::Unclosed)),
                    None => None,
                };
            }
        }
        if tag.starts_with('!') {
            let is_doctype = tag
                .get(..8)
                .is_some_and(|start| start.eq_ignore_ascii_case("!doctype"));
            if !is_doctype {
                return Some(self.take(2, Token::Unclosed)); // a cut <![CDATA[
            }
            return match doctype_end(rest) {
                Some(end) => Some(self.take(end, Token::Nothing)),
                None if self.at_end => Some(self.take(2, Token::Unclosed)),
                None => None,
            };
        }

        let (name_text, closing) = match tag.strip_prefix('/') {
            Some(name) => (name, true),
            None => (tag, false),
        };
        if !starts_with_name(name_text) {
            return Some(self.take(1, Token::Stray)); // a < b
        }

        let Some(end) = tag_end(rest) else {
            return if self.at_end {
                Some(self.take(rest.len(), Token::Cut))
            } else {
                None
            };
        };
        let inside = &rest[1..end];
        // In "<name <city>" the first tag was never finished.
        let next = if rest[end..].starts_with('>') {
            end + 1
        } else {
            end
        };

        if closing {
            return Some(self.take(next, Token::Close(inside[1..].trim())));
        }
        let (inside, closed) = match inside.strip_suffix('/') {
            Some(inside) => (inside, true),
            None => (inside, false),
        };
        let name_end = inside
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(inside.len());
        let token = Token::Open {
            name: &inside[..name_end],
            attributes: inside[name_end..].trim(),
            closed,
        };
        Some(self.take(next, token))
    }

    fn take(&mut self, bytes: usize, token: Token<'a>) -> Token<'a> {
        self.pos += bytes;
        token
    }
}

/// True for text like: user id="1">
fn starts_with_name(text: &str) -> bool {
    let is_first = |c: char| c.is_alphabetic() || c == '_' || c == ':';
    let is_letter = |c: char| c.is_alphanumeric() || !c.is_ascii() || "_:.-".contains(c);

    let end = text.find(|c| !is_letter(c)).unwrap_or(text.len());
    let after = text[end..].chars().next();
    text.chars().next().is_none_or(is_first)
        && after.is_none_or(|c| c.is_whitespace() || matches!(c, '/' | '>' | '<'))
}

/// Finds the > of a tag. It can also be inside a value: <a title="x > y">
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = 0;
    let mut first_end = None;
    let mut before = 0; // the last byte that is not a space

    for (index, byte) in text.bytes().enumerate().skip(1) {
        match byte {
            b'>' if quote == 0 => return Some(index),
            b'>' => first_end = first_end.or(Some(index)),
            // A value never has a <, so a quote is missing here.
            b'<' => return first_end.or(Some(index)),
            b'"' | b'\'' if quote == byte => quote = 0,
            b'"' | b'\'' if quote == 0 && before == b'=' => quote = byte,
            _ => {}
        }
        if !byte.is_ascii_whitespace() {
            before = byte;
        }
    }
    None
}

/// <!DOCTYPE users [ ... ]> can have other tags inside.
fn doctype_end(text: &str) -> Option<usize> {
    let end = text.find('>')?;
    match text[..end].find('[') {
        Some(_) => {
            let close = text.find(']')?;
            text[close..].find('>').map(|end| close + end + 1)
        }
        None => Some(end + 1),
    }
}

/// Turns &amp; into & and so on. Unknown names stay as they are.
pub fn decode(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }

    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        result.push_str(&rest[..start]);
        rest = &rest[start..];

        let name = rest[1..].split_once(';').map(|(name, _)| name);
        match name.and_then(|name| Some((name, symbol(name)?))) {
            Some((name, symbol)) => {
                result.push(symbol);
                rest = &rest[name.len() + 2..];
            }
            None => {
                result.push('&');
                rest = &rest[1..];
            }
        }
    }
    result.push_str(rest);
    Cow::Owned(result)
}

fn symbol(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '), // not XML, but common in broken files
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => number.parse(),
            };
            char::from_u32(code.ok()?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<Token<'_>> {
        let mut lexer = Lexer::new(text, 0, true);
        std::iter::from_fn(|| lexer.next()).collect()
    }

    fn open<'a>(name: &'a str, attributes: &'a str, closed: bool) -> Token<'a> {
        Token::Open {
            name,
            attributes,
            closed,
        }
    }

    #[test]
    fn reads_tags_and_text() {
        assert_eq!(
            tokens(r#"<?xml version="1.0"?><user id="1 > 0">ali<br /></user ><!-- <x> -->"#),
            [
                Token::Nothing,
                open("user", r#"id="1 > 0""#, false),
                Token::Text("ali"),
                open("br", "", true),
                Token::Close("user"),
                Token::Nothing,
            ]
        );
        assert_eq!(tokens("<![CDATA[a <b>]]>"), [Token::Raw("a <b>")]);
        assert_eq!(
            tokens("<!DOCTYPE a [<!ENTITY b \"c\">]><a>"),
            [Token::Nothing, open("a", "", false)]
        );
    }

    #[test]
    fn broken_tags_do_not_hide_the_next_ones() {
        assert_eq!(
            tokens(r#"<a x="1><b>"#),
            [open("a", r#"x="1"#, false), open("b", "", false)]
        );
        assert_eq!(
            tokens("<a <b>"),
            [open("a", "", false), open("b", "", false)]
        );
        assert_eq!(
            tokens("1 < 2"),
            [Token::Text("1 "), Token::Stray, Token::Text(" 2")]
        );
        assert_eq!(tokens("a<b=c>")[1], Token::Stray);
        assert_eq!(tokens("<![CD<a>")[2], open("a", "", false));
        assert_eq!(
            tokens("<![CDATA[a<b><![CDATA[c]]>"),
            [
                Token::Unclosed,
                Token::Text("a"),
                open("b", "", false),
                Token::Raw("c"),
            ]
        );
        assert_eq!(tokens("<!-- <a>")[2], open("a", "", false));
        assert_eq!(tokens("x<na"), [Token::Text("x"), Token::Cut]);
    }

    #[test]
    fn waits_for_more_text() {
        for text in ["", "ali", "<", "<user id=\"1\"", "<!-- a", "<![CDATA[ a ]]"] {
            assert_eq!(Lexer::new(text, 0, false).next(), None, "{text}");
        }
    }

    #[test]
    fn decodes_symbols() {
        assert_eq!(decode("a &lt; b &amp;&#33;&#x1F600;"), "a < b &!😀");
        assert_eq!(decode("A & B; &foo; &"), "A & B; &foo; &");
    }
}
