use super::lexer::{Kind, Lexer, Stop, Token};
use super::statement::{Name, column_name, is_name, read_name};
use super::value::name_text;

/// Where MySQL puts a new column.
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    First,
    After(String),
}

/// A change to one table.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Add(String, Option<Place>),
    Rename(String, String),
    Move(String, Place),
    RenameTable(Name),
    /// This would remove data, so it is only reported.
    DropColumn(String),
    /// This would remove or overwrite rows, such as DROP PARTITION.
    Rows(&'static str),
}

/// What a statement would change, besides adding rows.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Tables(Vec<(Name, Vec<Change>)>),
    /// Rows of these tables would be removed or overwritten.
    Rows(&'static str, Vec<Name>),
    /// Rows would be changed, but the table is not known.
    Unknown(&'static str),
    /// Keys, owners and other things that are not data.
    Nothing,
}

/// Words that can start a statement on a new line without a semicolon.
const NEXT: [&str; 14] = [
    "INSERT", "CREATE", "GO", "COPY", "UPDATE", "DELETE", "SELECT", "EXEC", "EXECUTE", "COMMIT",
    "BEGIN", "TRUNCATE", "MERGE", "USE",
];

/// Reads ALTER, RENAME, DROP, TRUNCATE, UPDATE, DELETE, MERGE and EXEC.
pub fn read_change(mut lexer: Lexer) -> Result<Effect, Stop> {
    let first = lexer.next()?;
    let text = lexer.text;
    let is = |words: &[&str]| first.is_word(text, words);

    if is(&["UPDATE"]) {
        return read_target(lexer, "UPDATE");
    }
    if is(&["DELETE"]) {
        return read_target(lexer, "DELETE");
    }
    if is(&["MERGE"]) {
        return read_target(lexer, "MERGE");
    }
    if is(&["TRUNCATE"]) {
        skip_words(&mut lexer, &["TABLE", "ONLY"])?;
        return Ok(Effect::Rows("TRUNCATE", read_names(&mut lexer)?));
    }
    if is(&["DROP"]) {
        let kind = peek(&lexer)?;
        if kind.is_some_and(|kind| kind.is_word(text, &["DATABASE", "SCHEMA"])) {
            return Ok(Effect::Unknown("DROP"));
        }
        if !kind.is_some_and(|kind| kind.is_word(text, &["TABLE"])) {
            return Ok(Effect::Nothing);
        }
        skip_words(&mut lexer, &["TABLE", "IF", "EXISTS"])?;
        return Ok(Effect::Rows("DROP TABLE", read_names(&mut lexer)?));
    }
    if is(&["EXEC", "EXECUTE"]) {
        return read_sp_rename(lexer);
    }

    if !peek(&lexer)?.is_some_and(|token| token.is_word(text, &["TABLE"])) {
        return Ok(Effect::Nothing); // ALTER SEQUENCE, ALTER INDEX
    }
    if is(&["RENAME"]) {
        // RENAME TABLE a TO b, c TO d
        lexer.next()?;
        let mut tables = Vec::new();
        while peek(&lexer)?.is_some_and(|token| is_name(&token)) {
            let from = read_name(&mut lexer)?;
            if !peek(&lexer)?.is_some_and(|token| token.is_word(text, &["TO"])) {
                break;
            }
            lexer.next()?;
            if !peek(&lexer)?.is_some_and(|token| is_name(&token)) {
                break;
            }
            let to = read_name(&mut lexer)?;
            tables.push((from, vec![Change::RenameTable(to)]));
            if peek(&lexer)?.is_some_and(|token| token.is(',')) {
                lexer.next()?;
            }
        }
        return Ok(Effect::Tables(tables));
    }

    skip_words(&mut lexer, &["TABLE", "ONLY", "IF", "EXISTS"])?;
    if !peek(&lexer)?.is_some_and(|token| is_name(&token)) {
        return Ok(Effect::Nothing);
    }
    let table = read_name(&mut lexer)?;
    let tokens = read_rest(&mut lexer)?;
    Ok(Effect::Tables(vec![(table, read_actions(lexer, &tokens))]))
}

/// The next token, or `None` at the end of the file.
fn peek(lexer: &Lexer) -> Result<Option<Token>, Stop> {
    match lexer.peek() {
        Ok(token) => Ok(Some(token)),
        Err(Stop::End) => Ok(None),
        Err(Stop::More) => Err(Stop::More),
    }
}

fn skip_words(lexer: &mut Lexer, words: &[&str]) -> Result<(), Stop> {
    while peek(lexer)?.is_some_and(|token| token.is_word(lexer.text, words)) {
        lexer.next()?;
    }
    Ok(())
}

/// Reads a, b, c.
fn read_names(lexer: &mut Lexer) -> Result<Vec<Name>, Stop> {
    let mut names = Vec::new();
    while peek(lexer)?.is_some_and(|token| is_name(&token)) {
        names.push(read_name(lexer)?);
        if !peek(lexer)?.is_some_and(|token| token.is(',')) {
            break;
        }
        lexer.next()?;
    }
    Ok(names)
}

/// Finds the table of UPDATE users SET, and DELETE FROM users.
fn read_target(mut lexer: Lexer, what: &'static str) -> Result<Effect, Stop> {
    let words = [
        "FROM",
        "INTO",
        "ONLY",
        "LOW_PRIORITY",
        "QUICK",
        "IGNORE",
        "OR",
        "ROLLBACK",
        "ABORT",
        "REPLACE",
        "FAIL",
    ];
    skip_words(&mut lexer, &words)?;
    match peek(&lexer)? {
        Some(token) if token.is_word(lexer.text, &["TOP", "SET"]) => Ok(Effect::Unknown(what)),
        Some(token) if is_name(&token) => Ok(Effect::Rows(what, vec![read_name(&mut lexer)?])),
        _ => Ok(Effect::Unknown(what)),
    }
}

/// The tokens until the end of the statement.
fn read_rest(lexer: &mut Lexer) -> Result<Vec<Token>, Stop> {
    let mut tokens: Vec<Token> = Vec::new();
    while let Some(token) = peek(lexer)? {
        let after_on = tokens
            .last()
            .is_some_and(|last| last.is_word(lexer.text, &["ON"]));
        let is_next = token.fresh && !after_on && token.is_word(lexer.text, &NEXT);
        // The next ALTER TABLE, but not ALTER COLUMN.
        let is_alter = token.fresh && token.is_word(lexer.text, &["ALTER", "DROP"]) && {
            let mut after = *lexer;
            after.next()?;
            peek(&after)?.is_some_and(|next| next.is_word(lexer.text, &["TABLE"]))
        };
        if token.is(';') || is_next || is_alter {
            break;
        }
        tokens.push(token);
        lexer.next()?;
    }
    Ok(tokens)
}

/// Splits at the commas outside brackets.
fn split(tokens: &[Token]) -> Vec<&[Token]> {
    let mut depth = 0;
    tokens
        .split(|token| {
            match token.kind {
                Kind::Symbol('(') => depth += 1,
                Kind::Symbol(')') => depth -= 1,
                _ => {}
            }
            depth == 0 && token.is(',')
        })
        .collect()
}

/// Goes past words such as COLUMN.
fn after<'a>(text: &str, mut tokens: &'a [Token], words: &[&str]) -> &'a [Token] {
    while let [first, rest @ ..] = tokens
        && first.is_word(text, words)
    {
        tokens = rest;
    }
    tokens
}

/// The tokens inside (a, b), or all of them.
fn inside(tokens: &[Token]) -> &[Token] {
    match tokens {
        [first, inner @ .., last] if first.is('(') && last.is(')') => inner,
        _ => tokens,
    }
}

const EXISTS: [&str; 3] = ["IF", "NOT", "EXISTS"];

fn read_actions(lexer: Lexer, tokens: &[Token]) -> Vec<Change> {
    let text = lexer.text;
    let name = |token: &Token| is_name(token).then(|| name_text(text, token));
    let mut changes = Vec::new();
    let mut last_action = "";

    for part in split(tokens) {
        let Some(first) = part.first() else {
            continue;
        };
        let is = |words: &[&str]| first.is_word(text, words);
        let rest = &part[1..];
        let has_column = rest
            .first()
            .is_some_and(|token| token.is_word(text, &["COLUMN"]));
        let columns = after(text, after(text, rest, &["COLUMN"]), &EXISTS);

        if is(&["ADD"]) {
            last_action = "ADD";
            let keys = ["PARTITION", "DEFAULT", "SUPPLEMENTAL"];
            if has_column
                || !columns
                    .first()
                    .is_some_and(|token| token.is_word(text, &keys))
            {
                add_columns(text, columns, &mut changes);
            }
        } else if is(&["DROP"]) {
            let others = [
                "CONSTRAINT",
                "PRIMARY",
                "FOREIGN",
                "INDEX",
                "KEY",
                "CHECK",
                "UNIQUE",
                "PERIOD",
            ];
            let is_other = !has_column
                && rest
                    .first()
                    .is_some_and(|token| token.is_word(text, &others));
            last_action = if is_other { "" } else { "DROP" };
            if rest
                .first()
                .is_some_and(|token| token.is_word(text, &["PARTITION"]))
            {
                last_action = "";
                changes.push(Change::Rows("DROP PARTITION"));
            } else if !is_other {
                for part in split(inside(columns)) {
                    changes.extend(part.first().and_then(name).map(Change::DropColumn));
                }
            }
        } else if is(&["RENAME"]) {
            last_action = "";
            let is_to = |token: &Token| token.is_word(text, &["TO", "AS"]);
            match columns {
                [to, ..] if !has_column && is_to(to) => {
                    changes.extend(rename_table(lexer, &rest[1..]));
                }
                [from, to, new, ..] if is_to(to) => {
                    if let (Some(from), Some(new)) = (name(from), name(new)) {
                        changes.push(Change::Rename(from, new));
                    }
                }
                // RENAME INDEX a TO b
                [_, _, to, ..] if is_to(to) => {}
                _ if !has_column => changes.extend(rename_table(lexer, rest)),
                _ => {}
            }
        } else if is(&["CHANGE", "MODIFY"]) {
            last_action = "";
            let is_change = is(&["CHANGE"]);
            let old = columns.first().and_then(name);
            let new = columns.get(usize::from(is_change)).and_then(name);
            if let (Some(old), Some(new)) = (old, new) {
                if old != new {
                    changes.push(Change::Rename(old, new.clone()));
                }
                changes.extend(place(text, part).map(|place| Change::Move(new, place)));
            }
        } else if is(&["TRUNCATE"]) {
            changes.push(Change::Rows("TRUNCATE PARTITION"));
        } else if is(&["ALTER"]) {
            last_action = "";
            // TYPE int USING price * 100
            if part.iter().any(|token| token.is_word(text, &["USING"])) {
                changes.push(Change::Rows("ALTER COLUMN ... USING"));
            }
        } else if !lexer.dialect.mysql && !part.get(1).is_some_and(|token| token.is('=')) {
            // SQL Server writes ADD a int, b int
            match last_action {
                "ADD" => add_columns(text, part, &mut changes),
                "DROP" => changes.extend(
                    after(text, part, &["COLUMN"])
                        .first()
                        .and_then(name)
                        .map(Change::DropColumn),
                ),
                _ => {}
            }
        }
    }
    changes
}

fn add_columns(text: &str, tokens: &[Token], changes: &mut Vec<Change>) {
    for part in split(inside(tokens)) {
        let part = after(text, part, &EXISTS);
        if let Some(name) = column_name(text, part) {
            changes.push(Change::Add(name, place(text, part)));
        }
    }
}

/// Reads FIRST or AFTER name at the end of a column.
fn place(text: &str, part: &[Token]) -> Option<Place> {
    match part {
        [_, .., after, name] if after.is_word(text, &["AFTER"]) => {
            Some(Place::After(name_text(text, name)))
        }
        [_, _, .., first] if first.is_word(text, &["FIRST"]) => Some(Place::First),
        _ => None,
    }
}

fn rename_table(mut lexer: Lexer, tokens: &[Token]) -> Option<Change> {
    let first = tokens.first().filter(|token| is_name(token))?;
    lexer.pos = first.start;
    lexer.text = &lexer.text[..tokens.last()?.end];
    lexer.at_end = true;
    read_name(&mut lexer).ok().map(Change::RenameTable)
}

/// Reads EXEC sp_rename 'dbo.users.name', 'full_name', 'COLUMN' from SQL Server.
fn read_sp_rename(mut lexer: Lexer) -> Result<Effect, Stop> {
    let mut is_rename = false;
    while let Some(token) = peek(&lexer)?
        && (is_name(&token) || token.is('.'))
        && !is_rename
    {
        is_rename = name_text(lexer.text, &token).eq_ignore_ascii_case("sp_rename");
        lexer.next()?;
    }
    if !is_rename {
        return Ok(Effect::Nothing);
    }

    let tokens = read_rest(&mut lexer)?;
    let value = |token: &Token| {
        let text = &lexer.text[token.inner.0..token.inner.1];
        matches!(token.kind, Kind::Text(_)).then(|| text.replace("''", "'"))
    };
    let values: Vec<Option<String>> = split(&tokens)
        .into_iter()
        // @objname = 'users'
        .map(|part| part.last().and_then(value))
        .collect();
    let (Some(Some(old)), Some(Some(new))) = (values.first(), values.get(1)) else {
        return Ok(Effect::Unknown("sp_rename"));
    };
    let table = Name::from_brackets(old);
    match values.get(2) {
        Some(Some(kind)) if kind.eq_ignore_ascii_case("COLUMN") => Ok(match table.split_last() {
            Some((table, column)) => {
                Effect::Tables(vec![(table, vec![Change::Rename(column, new.clone())])])
            }
            None => Effect::Unknown("sp_rename"),
        }),
        Some(Some(kind)) if !kind.eq_ignore_ascii_case("OBJECT") => Ok(Effect::Nothing),
        _ => {
            let new = Change::RenameTable(Name::plain(new));
            Ok(Effect::Tables(vec![(table, vec![new])]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::lexer::{Dialect, Mode, tests::MYSQL, tests::OTHER};
    use super::*;

    fn read(text: &str, dialect: Dialect) -> String {
        let lexer = Lexer {
            text,
            pos: 0,
            at_end: true,
            fresh: true,
            dialect,
            mode: Mode::Statement,
        };
        let show = |change: &Change| match change {
            Change::Add(name, None) => format!("+{name}"),
            Change::Add(name, Some(Place::First)) => format!("+{name} first"),
            Change::Add(name, Some(Place::After(other))) => format!("+{name} after {other}"),
            Change::Rename(from, to) => format!("{from}>{to}"),
            Change::Move(name, place) => format!("{name} {place:?}"),
            Change::RenameTable(name) => format!("table>{name}"),
            Change::DropColumn(name) => format!("-{name}"),
            Change::Rows(what) => what.to_string(),
        };
        match read_change(lexer).unwrap() {
            Effect::Tables(tables) => tables
                .iter()
                .map(|(table, changes)| {
                    let changes: Vec<String> = changes.iter().map(show).collect();
                    format!("{table}: {}", changes.join(", "))
                })
                .collect::<Vec<_>>()
                .join("; "),
            Effect::Rows(what, tables) => {
                let tables: Vec<String> = tables.iter().map(Name::to_string).collect();
                format!("{what} {}", tables.join(", "))
            }
            Effect::Unknown(what) => format!("{what} ?"),
            Effect::Nothing => String::new(),
        }
    }

    #[test]
    fn reads_alter_table() {
        for (text, want) in [
            (
                "ALTER TABLE ONLY public.a ADD COLUMN IF NOT EXISTS b int DEFAULT 1, DROP COLUMN c;",
                "public.a: +b, -c",
            ),
            ("ALTER TABLE a RENAME COLUMN b TO c;", "a: b>c"),
            ("ALTER TABLE a RENAME b TO c;", "a: b>c"),
            ("ALTER TABLE a RENAME TO b;", "a: table>b"),
            (
                "ALTER TABLE [dbo].[a] ADD b decimal(10,2) NULL, c int\nGO",
                "dbo.a: +b, +c",
            ),
            ("ALTER TABLE a ADD (b int, c varchar(5));", "a: +b, +c"),
            ("ALTER TABLE a DROP COLUMN b, c;", "a: -b, -c"),
            ("ALTER TABLE a DROP (b, c);", "a: -b, -c"),
            (
                "ALTER TABLE a DROP CONSTRAINT b, ADD CONSTRAINT c CHECK (id > 0);",
                "a: ",
            ),
            (
                "ALTER TABLE a ADD CONSTRAINT c FOREIGN KEY (x) REFERENCES y (x)\nON\nDELETE CASCADE;",
                "a: ",
            ),
            ("ALTER TABLE a OWNER TO shop;", "a: "),
            (
                "ALTER TABLE a ALTER COLUMN b SET DEFAULT nextval('x'::regclass);",
                "a: ",
            ),
            (
                "ALTER TABLE a ALTER COLUMN b TYPE int USING b * 100;",
                "a: ALTER COLUMN ... USING",
            ),
            ("ALTER SEQUENCE a OWNED BY b.id;", ""),
            ("EXEC sp_rename 'dbo.a.b', 'c', 'COLUMN'", "dbo.a: b>c"),
            ("EXEC sys.sp_rename N'[dbo].[a]', N'b'", "dbo.a: table>b"),
            ("EXEC sp_who", ""),
        ] {
            assert_eq!(read(text, OTHER), want, "{text}");
        }
        for (text, want) in [
            (
                "ALTER TABLE `a` ADD `b` int AFTER `id`, ADD c int FIRST;",
                "a: +b after id, +c first",
            ),
            (
                "ALTER TABLE a CHANGE COLUMN `b` `c` int, MODIFY `d` text FIRST;",
                "a: b>c, d First",
            ),
            (
                "ALTER TABLE a ADD PRIMARY KEY (`id`), ADD KEY `x` (`b`);",
                "a: ",
            ),
            (
                "ALTER TABLE a MODIFY `id` int NOT NULL AUTO_INCREMENT, AUTO_INCREMENT=5;",
                "a: ",
            ),
            ("ALTER TABLE a RENAME INDEX b TO c;", "a: "),
            ("ALTER TABLE a DROP PARTITION p0;", "a: DROP PARTITION"),
            (
                "RENAME TABLE a TO b, s.c TO s.d;",
                "a: table>b; s.c: table>s.d",
            ),
        ] {
            assert_eq!(read(text, MYSQL), want, "{text}");
        }
    }

    #[test]
    fn finds_statements_that_change_rows() {
        for (text, want) in [
            ("UPDATE ONLY public.a SET b = 1;", "UPDATE public.a"),
            ("DELETE FROM a WHERE id = 1;", "DELETE a"),
            ("DELETE a", "DELETE a"),
            ("UPDATE TOP (5) a SET b = 1", "UPDATE ?"),
            ("MERGE INTO a USING b ON (1=1)", "MERGE a"),
            ("TRUNCATE TABLE a, b;", "TRUNCATE a, b"),
            ("DROP TABLE IF EXISTS a, s.b;", "DROP TABLE a, s.b"),
            ("DROP INDEX a;", ""),
        ] {
            assert_eq!(read(text, OTHER), want, "{text}");
        }
    }
}
