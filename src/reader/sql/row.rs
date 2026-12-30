use super::lexer::{Kind, Lexer, Stop, Token, starts_with};

/// One value of a row, as a place in the text.
#[derive(Debug, Clone, Copy)]
pub struct Value {
    pub start: usize,
    pub end: usize,
    /// The token, when the value is nothing else.
    pub only: Option<Token>,
}

#[derive(Debug, Default)]
pub struct Row {
    pub length: usize,
    pub values: Vec<Value>,
    /// What was repaired.
    pub fixes: Vec<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Start {
    /// (1, 'ali')
    Bracket,
    /// 1, 'ali')
    NoBracket,
    /// SET id = 1, name = 'ali'
    Set,
}

impl Row {
    fn fix(&mut self, fix: &'static str) {
        if !self.fixes.contains(&fix) {
            self.fixes.push(fix);
        }
    }
}

const NEW_STATEMENT: [&str; 6] = ["INSERT", "CREATE", "GO", "COMMIT", "UNLOCK", "COPY"];

/// Reads one row, which starts at the position of the lexer. A broken row ends
/// where the next one starts, so it never hides other rows.
pub fn read_row(mut lexer: Lexer, start: Start) -> Result<Row, Stop> {
    let mut row = Row::default();
    match start {
        Start::Bracket => lexer.pos += 1,
        Start::NoBracket => row.fix("added a missing opening bracket"),
        Start::Set => {}
    }
    let missing_bracket = "added a missing closing bracket";

    let mut depth = 0;
    let mut value: Option<Value> = None;
    let mut last = Kind::Symbol('(');
    let mut group = None; // where a value started with a bracket
    let mut after_comma = false;

    loop {
        let mut token = match lexer.next() {
            Ok(token) => token,
            Err(Stop::More) => return Err(Stop::More),
            Err(Stop::End) => {
                if start != Start::Set {
                    row.fix("kept what was left of a cut row");
                }
                row.length = lexer.text.len();
                break;
            }
        };

        if matches!(token.kind, Kind::Text(_)) && (token.odd || !token.closed) {
            let (from, to) = token.inner;
            if let Some(end) = row_end(&lexer.text[from..to]) {
                // The quote never closed, and the text took the next rows too.
                let end = from + end;
                let comma = lexer.text[from..end].find(',').map(|at| from + at);
                token.end = comma.unwrap_or(end);
                token.inner = (from, token.end);
                lexer.text = &lexer.text[..=end];
                lexer.at_end = true;
                lexer.pos = token.end;
                row.fix("closed an open quote");
            } else if token.odd {
                row.fix("kept a quote as text");
            }
        }

        match token.kind {
            Kind::Symbol(')') if depth == 0 && start != Start::Set => {
                row.length = token.end;
                break;
            }
            Kind::Symbol(';') if inside_row(&lexer)? => {
                let next = lexer.peek()?;
                if depth == 0 && value.is_some() && !next.is(',') && !next.is(')') {
                    row.fix("read a semicolon as a comma");
                    push(&mut row, value.take(), token.start);
                    after_comma = true;
                    last = Kind::Symbol(',');
                } else {
                    row.fix("removed a semicolon");
                }
                continue;
            }
            Kind::Symbol(';') => {
                if start != Start::Set {
                    row.fix(missing_bracket);
                }
                row.length = token.start;
                break;
            }
            Kind::Word if token.fresh && token.is_word(lexer.text, &NEW_STATEMENT) => {
                if start != Start::Set {
                    row.fix(missing_bracket);
                }
                row.length = token.start;
                break;
            }
            Kind::Word
                if start == Start::Set
                    && depth == 0
                    && value.is_some()
                    && token.is_word(lexer.text, &["ON"]) =>
            {
                row.length = token.start;
                break;
            }
            Kind::Symbol(',') if depth == 0 => {
                push(&mut row, value.take(), token.start);
                after_comma = true;
                group = None;
                last = token.kind;
                continue;
            }
            // (1, 'ali', (2, 'sara')
            Kind::Symbol(',') if depth == 1 && group.is_some() => {
                row.fix(missing_bracket);
                row.length = group.unwrap_or(token.start);
                value = None;
                break;
            }
            Kind::Symbol('(') if depth == 0 => {
                if matches!(last, Kind::Text(_) | Kind::Number) {
                    row.fix(missing_bracket);
                    row.length = token.start;
                    break;
                }
                let is_query = lexer.peek()?.is_word(lexer.text, &["SELECT"]);
                if value.is_none() && !is_query && start != Start::Set {
                    group = Some(token.start);
                }
                depth += 1;
            }
            Kind::Symbol('(' | '[') => depth += 1,
            Kind::Symbol(')' | ']') if depth > 0 => depth -= 1,
            _ => {}
        }

        value = Some(match value {
            Some(value) => Value {
                end: token.end,
                only: None,
                ..value
            },
            None => Value {
                start: token.start,
                end: token.end,
                only: Some(token),
            },
        });
        last = token.kind;
    }

    match value {
        Some(_) => push(&mut row, value, 0),
        None if after_comma => row.fix("removed an extra comma"),
        None => {}
    }
    Ok(row)
}

/// True when the row continues after a semicolon, as in (1; 'ali').
fn inside_row(lexer: &Lexer) -> Result<bool, Stop> {
    let rest = &lexer.text[lexer.pos..];
    match rest.chars().next() {
        None if !lexer.at_end => Err(Stop::More),
        None | Some('\n' | '\r') => Ok(false),
        Some(_) => match lexer.peek() {
            Ok(next) => Ok(!next.fresh && next.kind != Kind::Word && !next.is('/')),
            Err(Stop::More) => Err(Stop::More),
            Err(Stop::End) => Ok(false),
        },
    }
}

fn push(row: &mut Row, value: Option<Value>, at: usize) {
    if value.is_none() {
        row.fix("added a missing value");
    }
    row.values.push(value.unwrap_or(Value {
        start: at,
        end: at,
        only: None,
    }));
}

/// Finds the bracket that ends a row, as in `ali), (2, ` or `ali);`.
fn row_end(text: &str) -> Option<usize> {
    text.match_indices(')').map(|(at, _)| at).find(|at| {
        let after = &text[at + 1..];
        let rest = after.trim_start();
        if let Some(rest) = rest.strip_prefix(',') {
            return rest.trim_start().starts_with('(');
        }
        if let Some(rest) = rest.strip_prefix(';') {
            let next = rest.trim_start();
            return next.is_empty()
                || rest.starts_with(['\n', '\r'])
                || starts_with(next, "INSERT");
        }
        let new_line = after[..after.len() - rest.len()].contains('\n');
        new_line && (starts_with(rest, "INSERT") || starts_with(rest, "GO\n"))
    })
}

#[cfg(test)]
mod tests {
    use super::super::lexer::{Mode, tests::OTHER};
    use super::*;

    fn read(text: &str) -> (Vec<&str>, &str, Vec<&str>) {
        let lexer = Lexer {
            text,
            pos: 0,
            at_end: true,
            fresh: true,
            dialect: OTHER,
            mode: Mode::Values,
        };
        let start = if text.starts_with('(') {
            Start::Bracket
        } else {
            Start::NoBracket
        };
        let row = read_row(lexer, start).unwrap();
        let values = row.values.iter().map(|v| &text[v.start..v.end]).collect();
        (values, &text[row.length..], row.fixes)
    }

    #[test]
    fn reads_values() {
        let (values, rest, fixes) = read("(1, 'a),(b', f(2, 3), ARRAY[1,2], -5), (2)");
        assert_eq!(values, ["1", "'a),(b'", "f(2, 3)", "ARRAY[1,2]", "-5"]);
        assert_eq!((rest, fixes.len()), (", (2)", 0));
    }

    #[test]
    fn a_broken_row_does_not_hide_the_next_one() {
        for (text, values, rest) in [
            ("(1,'ali),\n(2,'sara')", &["1", "'ali"][..], ",\n(2,'sara')"),
            (
                "(1,'ali,5),(2,'sara',6)",
                &["1", "'ali", "5"],
                ",(2,'sara',6)",
            ),
            ("(1,'ali',\n(2,'sara')", &["1", "'ali'"], "(2,'sara')"),
            ("(1,'ali'\n(2,'sara')", &["1", "'ali'"], "(2,'sara')"),
            ("(1,'ali';\nINSERT", &["1", "'ali'"], ";\nINSERT"),
            ("(1,'ali'\nINSERT INTO", &["1", "'ali'"], "INSERT INTO"),
            ("1,'ali'),(2)", &["1", "'ali'"], ",(2)"),
            ("(1; 'ali';)", &["1", "'ali'"], ""),
            ("(1,,'ali',)", &["1", "", "'ali'"], ""),
            ("(1,'al", &["1", "'al"], ""),
        ] {
            let (found, left, fixes) = read(text);
            assert_eq!((found.as_slice(), left), (values, rest), "{text}");
            assert!(!fixes.is_empty());
        }
    }
}
