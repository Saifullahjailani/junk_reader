use std::borrow::Cow;
use std::collections::HashMap;

use super::lexer::{Lexer, Token, decode};
use crate::reader::file::columns::Pair;

/// Tags inside more tags than this are read as text.
const MAX_DEPTH: usize = 100;

const OPEN_TAG: &str = "closed an open tag";
const EXTRA_CLOSE: &str = "skipped an extra closing tag";
const STRAY: &str = "kept a < in a text";
const UNCLOSED: &str = "skipped the start of an open comment or CDATA";
const CUT: &str = "kept what was left of a cut row";
const NO_QUOTES: &str = "read an attribute without quotes";
const TOO_DEEP: &str = "read very deep tags as text";

/// One tag with everything inside it.
#[derive(Default)]
struct Element<'a> {
    name: &'a str,
    attributes: Vec<Pair<'a>>,
    text: Cow<'a, str>,
    children: Vec<Element<'a>>,
}

/// Reads one row like <user id="1"><name>ali</name></user>, and tells what
/// had to be repaired.
pub fn read_row(text: &str) -> (Vec<Pair<'_>>, Vec<&'static str>) {
    let mut fixes = Vec::new();
    let row = read_element(text, &mut fixes);
    (row.into_pairs(), fixes)
}

fn note(fixes: &mut Vec<&'static str>, fix: &'static str) {
    if !fixes.contains(&fix) {
        fixes.push(fix);
    }
}

fn read_element<'a>(text: &'a str, fixes: &mut Vec<&'static str>) -> Element<'a> {
    let mut lexer = Lexer::new(text, 0, true);
    // The first one is not a tag: it only holds the row.
    let mut open = vec![Element::default()];

    while let Some(token) = lexer.next() {
        match token {
            Token::Open { closed, .. } if open.len() > MAX_DEPTH => {
                if !closed {
                    note(fixes, TOO_DEEP);
                }
            }
            Token::Open {
                name,
                attributes,
                closed,
            } => {
                open.push(Element {
                    name,
                    attributes: read_attributes(attributes, fixes),
                    ..Element::default()
                });
                if closed {
                    close_last(&mut open);
                }
            }
            Token::Close(name) => {
                let found = open.iter().rposition(|e| same_name(e.name, name));
                match found.filter(|index| *index > 0) {
                    Some(index) => {
                        if index + 1 < open.len() {
                            note(fixes, OPEN_TAG);
                        }
                        while open.len() > index {
                            close_last(&mut open);
                        }
                    }
                    None => note(fixes, EXTRA_CLOSE),
                }
            }
            Token::Text(text) => add_text(&mut open, decode(text)),
            Token::Raw(text) => add_text(&mut open, Cow::Borrowed(text)),
            Token::Stray => {
                note(fixes, STRAY);
                add_text(&mut open, Cow::Borrowed("<"));
            }
            Token::Unclosed => note(fixes, UNCLOSED),
            Token::Cut => note(fixes, CUT),
            Token::Nothing => {}
        }
    }

    if open.len() > 1 {
        note(fixes, if open.len() == 2 { OPEN_TAG } else { CUT });
    }
    while open.len() > 1 {
        close_last(&mut open);
    }
    open.pop()
        .and_then(|holder| holder.children.into_iter().next())
        .unwrap_or_default()
}

/// Broken files also close <Name> with </name>.
pub fn same_name(open: &str, close: &str) -> bool {
    open.eq_ignore_ascii_case(close)
}

fn close_last(open: &mut Vec<Element>) {
    if let Some(element) = open.pop()
        && let Some(parent) = open.last_mut()
    {
        parent.children.push(element);
    }
}

fn add_text<'a>(open: &mut [Element<'a>], text: Cow<'a, str>) {
    let Some(element) = open.last_mut() else {
        return;
    };
    // Spaces between tags are only there to make the file readable.
    if element.text.trim().is_empty() {
        element.text = text;
    } else {
        element.text.to_mut().push_str(&text);
    }
}

/// Reads id="1" name='ali'.
fn read_attributes<'a>(text: &'a str, fixes: &mut Vec<&'static str>) -> Vec<Pair<'a>> {
    let mut attributes = Vec::new();
    let mut rest = text.trim_start();

    while !rest.is_empty() {
        let end = rest.find(|c: char| c.is_whitespace() || c == '=');
        let name = &rest[..end.unwrap_or(rest.len())];
        rest = rest[name.len()..].trim_start();

        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let quoted = after
                .chars()
                .next()
                .filter(|c| matches!(c, '"' | '\''))
                .and_then(|quote| after[1..].split_once(quote));
            (value, rest) = quoted.unwrap_or_else(|| {
                note(fixes, NO_QUOTES);
                let end = after.find(char::is_whitespace).unwrap_or(after.len());
                (after[..end].trim_matches(['"', '\'']), &after[end..])
            });
            rest = rest.trim_start();
        } else {
            note(fixes, NO_QUOTES);
        }

        if !name.is_empty() && !is_technical(name) {
            attributes.push((Cow::Borrowed(name), decode(value)));
        }
    }
    attributes
}

/// These describe the XML itself, and are not values.
fn is_technical(name: &str) -> bool {
    name == "xmlns" || name.starts_with("xmlns:") || name.starts_with("xsi:")
}

/// True when a tag like <users total="2"> holds values itself.
pub fn has_values(attributes: &str) -> bool {
    !read_attributes(attributes, &mut Vec::new()).is_empty()
}

impl<'a> Element<'a> {
    /// The columns of a row: its attributes, and then the tags inside it.
    fn into_pairs(self) -> Vec<Pair<'a>> {
        let mut pairs = self.attributes;
        if !self.text.trim().is_empty() {
            pairs.push((Cow::Borrowed(self.name), self.text));
        }

        // Most rows have every tag once, so nothing needs to be copied.
        if !has_repeats(&self.children) {
            for child in self.children {
                child.add_to(&mut pairs);
            }
            return pairs;
        }
        for (name, group) in groups(&self.children) {
            let mut json = String::new();
            write_group(&group, &mut json);
            match group[..] {
                [child] if child.children.is_empty() => {
                    pairs.push((Cow::Borrowed(name), child.text.clone()));
                    child.add_attributes(&mut pairs);
                }
                _ => pairs.push((Cow::Borrowed(name), Cow::Owned(json))),
            }
        }
        pairs
    }

    fn add_to(self, pairs: &mut Vec<Pair<'a>>) {
        if self.children.is_empty() {
            let index = pairs.len();
            self.add_attributes(pairs);
            pairs.insert(index, (Cow::Borrowed(self.name), self.text));
        } else {
            let mut json = String::new();
            self.write_json(&mut json);
            pairs.push((Cow::Borrowed(self.name), Cow::Owned(json)));
        }
    }

    /// <price currency="USD">5</price> gives price and price.currency
    fn add_attributes(&self, pairs: &mut Vec<Pair<'a>>) {
        for (name, value) in &self.attributes {
            let name = format!("{}.{name}", self.name);
            pairs.push((Cow::Owned(name), value.clone()));
        }
    }

    /// Tags inside a value become JSON, because a column holds only text.
    fn write_json(&self, json: &mut String) {
        if self.children.is_empty() && self.attributes.is_empty() {
            return write_text(self.text.trim(), json);
        }

        json.push('{');
        let mut first = true;
        let mut write_key = |key: &str, json: &mut String| {
            if !std::mem::take(&mut first) {
                json.push_str(", ");
            }
            write_text(key, json);
            json.push_str(": ");
        };
        for (name, value) in &self.attributes {
            write_key(name, json);
            write_text(value, json);
        }
        if !self.text.trim().is_empty() {
            write_key("text", json);
            write_text(self.text.trim(), json);
        }
        for (name, group) in groups(&self.children) {
            write_key(name, json);
            write_group(&group, json);
        }
        json.push('}');
    }
}

/// Writes one element, or a list when the same tag is there several times.
fn write_group(group: &[&Element], json: &mut String) {
    if let [element] = group {
        return element.write_json(json);
    }
    json.push('[');
    for (index, element) in group.iter().enumerate() {
        if index > 0 {
            json.push_str(", ");
        }
        element.write_json(json);
    }
    json.push(']');
}

fn write_text(text: &str, json: &mut String) {
    json.push('"');
    for c in text.chars() {
        match c {
            '"' => json.push_str("\\\""),
            '\\' => json.push_str("\\\\"),
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            c if c < ' ' => json.push_str(&format!("\\u{:04x}", c as u32)),
            c => json.push(c),
        }
    }
    json.push('"');
}

fn has_repeats(children: &[Element]) -> bool {
    if children.len() > 50 {
        return groups(children).len() < children.len();
    }
    let mut rest = children.iter().enumerate();
    rest.any(|(index, child)| children[..index].iter().any(|c| c.name == child.name))
}

/// Puts elements with the same name together, in the order of the file.
fn groups<'e, 'a>(children: &'e [Element<'a>]) -> Vec<(&'a str, Vec<&'e Element<'a>>)> {
    let mut groups: Vec<(&str, Vec<&Element>)> = Vec::new();
    let mut by_name = HashMap::new();
    for child in children {
        let index = *by_name.entry(child.name).or_insert(groups.len());
        if index == groups.len() {
            groups.push((child.name, Vec::new()));
        }
        groups[index].1.push(child);
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(text: &str, pairs: &[(&str, &str)], fixes: &[&str]) {
        let (found, found_fixes) = read_row(text);
        let found: Vec<(&str, &str)> = found
            .iter()
            .map(|(key, value)| (key.as_ref(), value.as_ref()))
            .collect();
        assert_eq!(found, pairs, "{text}");
        assert_eq!(found_fixes, fixes, "{text}");
    }

    #[test]
    fn reads_attributes_and_tags() {
        check(
            r#"<user id="1"> <name>A &amp; B</name> <price unit='USD'>5</price><x/></user>"#,
            &[
                ("id", "1"),
                ("name", "A & B"),
                ("price", "5"),
                ("price.unit", "USD"),
                ("x", ""),
            ],
            &[],
        );
        check("<name>ali</name>", &[("name", "ali")], &[]);
        check(
            "<a><b><![CDATA[<i>x</i>]]></b></a>",
            &[("b", "<i>x</i>")],
            &[],
        );
        check(r#"<a xmlns="x" xsi:nil="true"/>"#, &[], &[]);
    }

    #[test]
    fn tags_inside_a_value_become_json() {
        check(
            r#"<a><tag>x</tag><id>1</id><tag>"y"</tag><at no="5"><city>Kabul</city></at></a>"#,
            &[
                ("tag", r#"["x", "\"y\""]"#),
                ("id", "1"),
                ("at", r#"{"no": "5", "city": "Kabul"}"#),
            ],
            &[],
        );
    }

    #[test]
    fn repairs_broken_rows() {
        let pairs = [("id", "1"), ("name", "ali")];
        check("<u><id>1</id><name>ali</u>", &pairs, &[OPEN_TAG]);
        check(
            "<u><id>1</id></b><name>ali</name></u>",
            &pairs,
            &[EXTRA_CLOSE],
        );
        check(
            "<u id=1><Name>ali</name></u>",
            &[("id", "1"), ("Name", "ali")],
            &[NO_QUOTES],
        );
        check(
            "<u><id>1</id><name>al",
            &[("id", "1"), ("name", "al")],
            &[CUT],
        );
        check("<u><a>1 < 2</a></u>", &[("a", "1 < 2")], &[STRAY]);
    }

    #[test]
    fn very_deep_tags_do_not_crash() {
        let text = "<a>".repeat(200_000) + "x";
        let (_, fixes) = read_row(&text);
        assert!(fixes.contains(&TOO_DEEP));
    }
}
