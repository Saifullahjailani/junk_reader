use std::borrow::Cow;

use super::lexer::{Dialect, Kind, Lexer, Mode, Style, Token};
use super::row::Value;

/// Turns one value into its text. NULL becomes an empty text.
pub fn value_text<'a>(text: &'a str, value: &Value, dialect: Dialect) -> Cow<'a, str> {
    let raw = &text[value.start..value.end];
    match value.only {
        Some(token) => simple(text, &token).unwrap_or(Cow::Borrowed(raw)),
        None if raw.is_empty() => Cow::Borrowed(""),
        // Expressions that are not known stay as they are, like now().
        None => match Expression::new(raw, dialect).read() {
            Some(found) => Cow::Owned(found),
            None => Cow::Borrowed(raw),
        },
    }
}

fn simple<'a>(text: &'a str, token: &Token) -> Option<Cow<'a, str>> {
    match token.kind {
        Kind::Text(style) => Some(unquote(text, token, style)),
        Kind::Number => Some(Cow::Borrowed(&text[token.start..token.end])),
        Kind::Word if token.is_word(text, &["NULL", "DEFAULT"]) => Some(Cow::Borrowed("")),
        Kind::Word => Some(Cow::Borrowed(&text[token.start..token.end])),
        _ => None,
    }
}

/// Removes the quotes around a name.
pub fn name_text(text: &str, token: &Token) -> String {
    let inner = &text[token.inner.0..token.inner.1];
    match text[token.start..].chars().next() {
        _ if token.kind != Kind::Name => inner.to_string(),
        Some('[') => inner.replace("]]", "]"),
        Some('`') => inner.replace("``", "`"),
        _ => inner.replace("\"\"", "\""),
    }
}

fn unquote<'a>(text: &'a str, token: &Token, style: Style) -> Cow<'a, str> {
    let inner = &text[token.inner.0..token.inner.1];
    let quote = text[..token.inner.0].chars().next_back().unwrap_or('\'');
    match style {
        Style::Raw => Cow::Borrowed(inner),
        Style::Hex => Cow::Owned(format!("0x{}", inner.replace(char::is_whitespace, ""))),
        Style::Unicode => Cow::Owned(unicode(&single_quotes(inner, quote))),
        Style::Plain => single_quotes(inner, quote),
        Style::Backslash | Style::Escaped if !inner.contains('\\') => single_quotes(inner, quote),
        Style::Backslash => Cow::Owned(unescape(inner, Some(quote), Escapes::MySql)),
        Style::Escaped => Cow::Owned(unescape(inner, Some(quote), Escapes::Postgres)),
    }
}

fn single_quotes(text: &str, quote: char) -> Cow<'_, str> {
    if !text.contains(quote) {
        return Cow::Borrowed(text);
    }
    let twice: String = [quote, quote].iter().collect();
    Cow::Owned(text.replace(&twice, &quote.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Escapes {
    MySql,
    Postgres,
}

/// Reads escapes such as \n. `quote` is the quote that can be written twice.
pub fn unescape(text: &str, quote: Option<char>, escapes: Escapes) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut at = 0;

    while at < bytes.len() {
        let byte = bytes[at];
        at += 1;
        if quote.is_some_and(|quote| quote as u32 == u32::from(byte))
            && bytes.get(at) == Some(&byte)
        {
            at += 1;
        }
        let Some(next) = bytes.get(at).copied().filter(|_| byte == b'\\') else {
            out.push(byte);
            continue;
        };
        at += 1;

        // Finds the digits after the escape, such as \x4A.
        let digits = |from: usize, most: usize, base: u32| {
            let is_digit = |b: &&u8| (**b as char).is_digit(base);
            let count = bytes[from..].iter().take(most).take_while(is_digit).count();
            let value = u32::from_str_radix(&text[from..from + count], base).ok();
            value.map(|value| (count, value))
        };
        let postgres = escapes == Escapes::Postgres;
        match next {
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'b' => out.push(8),
            b'f' if postgres => out.push(12),
            b'v' if postgres => out.push(11),
            b'0'..=b'7' if postgres => {
                let (count, value) = digits(at - 1, 3, 8).unwrap_or((1, 0));
                at += count - 1;
                out.push(value as u8);
            }
            b'x' if postgres && digits(at, 2, 16).is_some() => {
                let (count, value) = digits(at, 2, 16).unwrap_or_default();
                at += count;
                out.push(value as u8);
            }
            b'u' | b'U' if postgres && quote.is_some() => {
                let size = if next == b'u' { 4 } else { 8 };
                match digits(at, size, 16).filter(|(count, _)| *count == size) {
                    Some((_, value)) => {
                        at += size;
                        let mut letter = value;
                        // An emoji can be written as two halves.
                        if (0xD800..0xDC00).contains(&value)
                            && bytes[at..].starts_with(b"\\u")
                            && let Some((4, low)) = digits(at + 2, 4, 16)
                        {
                            at += 6;
                            letter = 0x10000 + ((value - 0xD800) << 10) + (low & 0x3FF);
                        }
                        let letter = char::from_u32(letter).unwrap_or('\u{fffd}');
                        out.extend_from_slice(letter.to_string().as_bytes());
                    }
                    None => out.push(next),
                }
            }
            b'0' => out.push(0),
            b'Z' if !postgres => out.push(26),
            b'%' | b'_' if !postgres => out.extend_from_slice(&[b'\\', next]),
            other => out.push(other), // the rest of a longer letter follows
        }
    }
    // \xC3\xA9 is one letter, written as two bytes.
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Reads \0441 and \+01F600 from U&'', \00e9 from Oracle, and \u00e9 from SQLite.
fn unicode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut halves: Vec<u16> = Vec::new();
    let mut rest = text;

    while let Some(first) = rest.chars().next() {
        let after = &rest[first.len_utf8()..];
        if first == '\\' {
            let (skip, size) = match after.chars().next() {
                Some('+') => (1, 6),
                Some('u') => (1, 4),
                Some('U') => (1, 8),
                _ => (0, 4),
            };
            let digits = after.get(skip..skip + size);
            let is_hex = |digits: &&str| digits.bytes().all(|b| b.is_ascii_hexdigit());
            if let Some(digits) = digits.filter(is_hex)
                && let Ok(value) = u32::from_str_radix(digits, 16)
            {
                rest = &after[skip + size..];
                match u16::try_from(value) {
                    Ok(half) => halves.push(half),
                    Err(_) => {
                        out.push_str(&String::from_utf16_lossy(&std::mem::take(&mut halves)));
                        out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                    }
                }
                continue;
            }
        }
        out.push_str(&String::from_utf16_lossy(&std::mem::take(&mut halves)));
        out.push(first);
        rest = after
            .strip_prefix('\\')
            .filter(|_| first == '\\')
            .unwrap_or(after);
    }
    out.push_str(&String::from_utf16_lossy(&halves));
    out
}

/// Functions that only say which type their first value has.
const TYPES: [&str; 14] = [
    "TO_DATE",
    "TO_TIMESTAMP",
    "TO_TIMESTAMP_TZ",
    "TO_NUMBER",
    "TO_CLOB",
    "TO_NCLOB",
    "TO_CHAR",
    "STR_TO_DATE",
    "DATE",
    "TIME",
    "DATETIME",
    "TIMESTAMP",
    "JSON",
    "PARSE_JSON",
];

/// Reads values that are more than one token, such as CAST('5' AS int).
struct Expression<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    at: usize,
}

impl<'a> Expression<'a> {
    fn new(text: &'a str, dialect: Dialect) -> Self {
        let mut lexer = Lexer {
            text,
            pos: 0,
            at_end: true,
            fresh: false,
            dialect,
            mode: Mode::Values,
        };
        Self {
            text,
            tokens: std::iter::from_fn(|| lexer.next().ok()).collect(),
            at: 0,
        }
    }

    fn read(mut self) -> Option<String> {
        let text = self.sum()?;
        (self.at == self.tokens.len()).then_some(text)
    }

    fn peek(&self) -> Option<Token> {
        self.tokens.get(self.at).copied()
    }

    /// Goes past a symbol, if it is the next token.
    fn take(&mut self, symbol: char) -> bool {
        let found = self.peek().is_some_and(|token| token.is(symbol));
        self.at += usize::from(found);
        found
    }

    fn take_word(&mut self, words: &[&str]) -> bool {
        let text = self.text;
        let found = self.peek().is_some_and(|token| token.is_word(text, words));
        self.at += usize::from(found);
        found
    }

    /// 'a' || 'b', 'a' + 'b' and 'a' 'b' are one text.
    fn sum(&mut self) -> Option<String> {
        let first = self.peek()?;
        let mut text = self.part()?;
        loop {
            let last = self.tokens[self.at - 1];
            let next = self.peek();
            let is_text = matches!(first.kind, Kind::Text(_)) || matches!(last.kind, Kind::Text(_));
            match next.map(|token| token.kind) {
                Some(Kind::Join) => self.at += 1,
                Some(Kind::Symbol('+')) if is_text => self.at += 1,
                Some(Kind::Text(_)) if is_text => {}
                _ => return Some(text),
            }
            text.push_str(&self.part()?);
        }
    }

    fn part(&mut self) -> Option<String> {
        let token = self.peek()?;
        self.at += 1;
        let text = match token.kind {
            Kind::Symbol(sign @ ('-' | '+')) => {
                let number = self.peek().filter(|token| token.kind == Kind::Number)?;
                self.at += 1;
                let number = &self.text[number.start..number.end];
                if sign == '-' {
                    format!("-{number}")
                } else {
                    number.to_string()
                }
            }
            Kind::Symbol('(') => {
                let text = self.sum()?;
                self.take(')').then_some(text)?
            }
            Kind::Word => self.word(&token)?,
            _ => simple(self.text, &token)?.into_owned(),
        };
        self.skip_types();
        Some(text)
    }

    /// Skips ::character varying(20)[] and COLLATE "C".
    fn skip_types(&mut self) {
        loop {
            if self.peek().is_some_and(|token| token.kind == Kind::Cast) {
                self.at += 1;
                self.skip_type();
            } else if self.take_word(&["COLLATE"]) {
                self.at += 1;
            } else {
                return;
            }
        }
    }

    fn skip_type(&mut self) {
        while let Some(token) = self.peek() {
            match token.kind {
                Kind::Word | Kind::Name | Kind::Symbol('.' | '[' | ']') => self.at += 1,
                // "MyType" looks like a text here
                Kind::Text(_) if self.text[token.start..].starts_with('"') => self.at += 1,
                Kind::Symbol('(') => {
                    while self.peek().is_some_and(|token| !token.is(')')) {
                        self.at += 1;
                    }
                    self.at += 1;
                }
                _ => return,
            }
        }
    }

    fn word(&mut self, token: &Token) -> Option<String> {
        let word = &self.text[token.start..token.end];
        let next = self.peek();

        // DATE '2020-01-01' and _utf8mb4'ali'
        if let Some(next) = next
            && let Kind::Text(style) = next.kind
        {
            let types = ["DATE", "TIME", "TIMESTAMP", "DATETIME", "INTERVAL", "JSON"];
            if !word.starts_with('_') && !token.is_word(self.text, &types) {
                return None;
            }
            self.at += 1;
            let text = unquote(self.text, &next, style).into_owned();
            return Some(text);
        }
        if !self.take('(') {
            return simple(self.text, token).map(Cow::into_owned);
        }

        let name = word.to_ascii_uppercase();
        let text = match name.as_str() {
            "CAST" | "TRY_CAST" => {
                let text = self.sum()?;
                self.take_word(&["AS"]).then_some(())?;
                let start = self.peek()?;
                self.skip_type();
                date_from_hex(&text, &self.text[start.start..start.end]).unwrap_or(text)
            }
            "CONVERT" => {
                let first = self.peek()?;
                let is_type = first.kind == Kind::Word
                    && !self.tokens.get(self.at + 1)?.is_word(self.text, &["USING"]);
                if is_type {
                    self.skip_type();
                    self.take(',').then_some(())?;
                    let text = self.sum()?;
                    if self.take(',') {
                        self.sum()?; // the style
                    }
                    let name = &self.text[first.start..first.end];
                    date_from_hex(&text, name).unwrap_or(text)
                } else {
                    let text = self.sum()?;
                    (self.take(',') || self.take_word(&["USING"])).then_some(())?;
                    self.skip_type();
                    text
                }
            }
            _ => {
                let values = self.values()?;
                return match (name.as_str(), values.as_slice()) {
                    (name, [first, ..]) if TYPES.contains(&name) => Some(first.clone()),
                    ("REPLACE", [text, from, to]) if !from.is_empty() => {
                        Some(text.replace(from.as_str(), to))
                    }
                    ("UNISTR", [text]) => Some(unicode(text)),
                    ("CONCAT", values) => Some(values.concat()),
                    ("CHR" | "CHAR" | "NCHAR", values) => values
                        .iter()
                        .map(|n| n.parse().ok().and_then(char::from_u32))
                        .collect(),
                    ("HEXTORAW" | "UNHEX" | "FROM_HEX", [text]) => Some(format!("0x{text}")),
                    ("EMPTY_CLOB" | "EMPTY_BLOB", []) => Some(String::new()),
                    _ => None,
                };
            }
        };
        self.take(')').then_some(text)
    }

    /// The values of a function, and the bracket after them.
    fn values(&mut self) -> Option<Vec<String>> {
        let mut values = Vec::new();
        if self.take(')') {
            return Some(values);
        }
        loop {
            values.push(self.sum()?);
            if self.take(')') {
                return Some(values);
            }
            self.take(',').then_some(())?;
        }
    }
}

/// SQL Server can write dates as CAST(0x0000A2E100C5C100 AS DateTime).
fn date_from_hex(text: &str, type_name: &str) -> Option<String> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    let part = |from: usize, to: usize| {
        let part = hex.get(from..to)?;
        i64::from_str_radix(part, 16).ok()
    };
    const DAYS_1900: i64 = -25_567; // counted from 1970

    if type_name.eq_ignore_ascii_case("DateTime") && hex.len() == 16 {
        let days = i64::from(part(0, 8)? as u32 as i32);
        // Times are counted in 1/300 of a second.
        let millis = (part(8, 16)? * 10 + 1) / 3;
        let seconds = millis / 1000;
        let mut date = day_text(days + DAYS_1900, seconds);
        if millis % 1000 != 0 {
            date.push_str(&format!(".{:03}", millis % 1000));
        }
        return Some(date);
    }
    if type_name.eq_ignore_ascii_case("SmallDateTime") && hex.len() == 8 {
        return Some(day_text(part(0, 4)? + DAYS_1900, part(4, 8)? * 60));
    }
    if type_name.eq_ignore_ascii_case("Date") && hex.len() == 6 {
        let days = part(0, 2)? + (part(2, 4)? << 8) + (part(4, 6)? << 16);
        let date = day_text(days - 719_162, 0); // counted from the year 1
        return Some(date[..10].to_string());
    }
    None
}

/// The date of a day that is counted from 1970, with the usual calendar rules.
fn day_text(days: i64, seconds: i64) -> String {
    let days = days + 719_468; // from March of the year 0
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

#[cfg(test)]
mod tests {
    use super::super::lexer::tests::{MYSQL, OTHER};
    use super::super::row::{Start, read_row};
    use super::*;

    fn text(value: &str, dialect: Dialect) -> String {
        let row = format!("({value})");
        let lexer = Lexer {
            text: &row,
            pos: 0,
            at_end: true,
            fresh: true,
            dialect,
            mode: Mode::Values,
        };
        let found = read_row(lexer, Start::Bracket).unwrap();
        assert_eq!((found.values.len(), found.fixes.len()), (1, 0), "{value}");
        value_text(&row, &found.values[0], dialect).into_owned()
    }

    #[test]
    fn values_of_every_database() {
        for (value, want) in [
            ("NULL", ""),
            ("- 5", "-5"),
            ("'it''s'", "it's"),
            ("N'سلام'", "سلام"),
            ("'5'::character varying(20)", "5"),
            ("'a'::\"MyType\"[]", "a"),
            (r"E'a\nb\'\x41\303\251\u0041'", "a\nb'AéA"),
            (r"U&'\0441\+01F600'", "с😀"),
            (r"'C:\new'", r"C:\new"),
            ("X'4a 4B'", "0x4a4B"),
            (
                "CAST(N'2020-01-01T10:00:00' AS DateTime)",
                "2020-01-01T10:00:00",
            ),
            ("CAST(1.50 AS Decimal(10, 2))", "1.50"),
            (
                "CAST(0x0000A2E100C5C100 AS DateTime)",
                "2014-03-01 12:00:00",
            ),
            ("CAST(0x0B380B AS Date)", "2014-01-11"),
            ("CONVERT(datetime, '2020-01-01', 120)", "2020-01-01"),
            ("to_date('01-02-20','DD-MM-RR')", "01-02-20"),
            ("TIMESTAMP '2020-01-01 10:00:00'", "2020-01-01 10:00:00"),
            ("'a' || chr(10) || 'b'", "a\nb"),
            (
                r"replace(replace('a\nb\r','\r',char(13)),'\n',char(10))",
                "a\nb\r",
            ),
            (r"unistr('a\u000ab\\')", "a\nb\\"),
            ("now()", "now()"),
            ("ARRAY['a','b']", "ARRAY['a','b']"),
            ("nextval('x'::regclass)", "nextval('x'::regclass)"),
            ("5 + 3", "5 + 3"),
            ("2020-01-01", "2020-01-01"),
            ("true", "true"),
        ] {
            assert_eq!(text(value, OTHER), want, "{value}");
        }
    }

    #[test]
    fn mysql_values() {
        for (value, want) in [
            (r"'it\'s\n\\ \% é'", "it's\n\\ \\% é"),
            ("\"say \"\"hi\"\"\"", "say \"hi\""),
            ("_utf8mb4'ali'", "ali"),
            ("0xFF", "0xFF"),
            ("b'101'", "101"),
            ("'a' 'b'", "ab"),
        ] {
            assert_eq!(text(value, MYSQL), want, "{value}");
        }
    }
}
