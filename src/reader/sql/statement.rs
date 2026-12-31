use super::copy::CopyFormat;
use super::lexer::{Kind, Lexer, Stop, Token};
use super::schema::Schema;
use super::value::name_text;

/// A table name such as public.users, with every part and whether it had quotes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Name(Vec<(String, bool)>);

impl Name {
    /// The name that the user asked for.
    pub fn from_option(text: &str) -> Self {
        let parts = text.split('.');
        Self(parts.map(|part| (part.trim().to_string(), false)).collect())
    }

    /// A name with one part.
    pub fn plain(text: &str) -> Self {
        Self(vec![(text.to_string(), false)])
    }

    /// Reads [dbo].[users] from a text.
    pub fn from_brackets(text: &str) -> Self {
        let mut parts = vec![String::new()];
        let mut inside = false;
        for letter in text.chars() {
            match letter {
                '[' | '"' if !inside => inside = true,
                ']' | '"' if inside => inside = false,
                '.' if !inside => parts.push(String::new()),
                letter => parts.last_mut().unwrap_or(&mut String::new()).push(letter),
            }
        }
        Self(parts.into_iter().map(|part| (part, false)).collect())
    }

    /// Splits dbo.users.name into dbo.users and name.
    pub fn split_last(&self) -> Option<(Self, String)> {
        let (last, table) = self.0.split_last().filter(|(_, table)| !table.is_empty())?;
        Some((Self(table.to_vec()), last.0.clone()))
    }

    /// The new name of this table. It stays in the same schema.
    pub fn renamed(&self, new: &Self) -> Self {
        let kept = self.0.len().saturating_sub(new.0.len());
        Self(self.0[..kept].iter().chain(&new.0).cloned().collect())
    }

    /// The same name with a number, like public.users_2
    pub fn numbered(&self, number: usize) -> Self {
        let mut name = self.clone();
        if let Some((last, _)) = name.0.last_mut() {
            *last = format!("{last}_{number}");
        }
        name
    }

    /// True for the tables that a database keeps for itself.
    pub fn is_internal(&self) -> bool {
        self.0
            .iter()
            .any(|(part, _)| part.starts_with("sqlite_") || part == "pg_catalog")
    }

    /// "users" and "public.users" are the same table. Capital letters only
    /// matter when both names have quotes.
    pub fn same(&self, other: &Self) -> bool {
        let same = |(a, b): (&(String, bool), &(String, bool))| {
            a.0 == b.0 || (!(a.1 && b.1) && a.0.to_lowercase() == b.0.to_lowercase())
        };
        self.0.iter().rev().zip(other.0.iter().rev()).all(same)
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let parts: Vec<&str> = self.0.iter().map(|(part, _)| part.as_str()).collect();
        f.write_str(&parts.join("."))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// Rows such as (1, 'ali'), (2, 'sara')
    Values,
    /// SET id = 1, name = 'ali'
    Set,
    /// Lines of COPY ... FROM stdin
    Lines(CopyFormat),
    /// INSERT ALL: the tables follow
    Many,
    /// Rows that are not in the file, such as INSERT ... SELECT
    Elsewhere,
}

/// The start of an INSERT or COPY, until its first row.
#[derive(Debug, Clone, PartialEq)]
pub struct Head {
    pub length: usize,
    pub table: Name,
    pub columns: Vec<String>,
    /// The columns could not be read.
    pub broken: bool,
    pub content: Content,
}

pub fn is_name(token: &Token) -> bool {
    matches!(token.kind, Kind::Word | Kind::Name)
}

pub fn read_name(lexer: &mut Lexer) -> Result<Name, Stop> {
    let mut parts = Vec::new();
    loop {
        let token = lexer.next()?;
        if is_name(&token) {
            let mut part = name_text(lexer.text, &token);
            let mut quoted = token.kind == Kind::Name;
            if lexer.dialect.small_names && !quoted {
                part = part.to_lowercase();
                quoted = true;
            }
            parts.push((part, quoted));
        }
        loop {
            match lexer.peek() {
                Ok(token) if token.is('.') => lexer.next()?,
                Err(Stop::More) => return Err(Stop::More),
                _ => break,
            };
        }
        // "public.users" ends when no dot follows.
        if !lexer.text[..lexer.pos].ends_with('.') {
            return Ok(Name(parts));
        }
    }
}

/// Reads (id, name). `None` when these are not column names.
fn read_columns(lexer: &mut Lexer) -> Result<Option<Vec<String>>, Stop> {
    let mut columns = Vec::new();
    let mut last = None;
    lexer.next()?; // the bracket
    loop {
        let token = lexer.peek()?;
        // (id, name VALUES (1, 'ali')
        let is_end = token.is_word(lexer.text, &["VALUES"]) && {
            let mut after = *lexer;
            after.next()?;
            after.peek()?.is('(')
        };
        if is_end || token.is(')') {
            if !is_end {
                lexer.next()?;
            }
            columns.extend(last);
            return Ok(Some(columns));
        }
        lexer.next()?;
        if is_name(&token) {
            if columns.is_empty() && token.is_word(lexer.text, &["SELECT", "WITH"]) {
                return Ok(None);
            }
            last = Some(name_text(lexer.text, &token)); // the end of t.id
        } else if token.is(',') {
            columns.extend(last.take());
        } else if !token.is('.') {
            return Ok(None);
        }
    }
}

/// True for (id, \name) VALUES, where the names are broken.
fn values_follow(mut lexer: Lexer) -> Result<bool, Stop> {
    for _ in 0..10_000 {
        let token = match lexer.next() {
            Err(Stop::End) => return Ok(false),
            token => token?,
        };
        if token.is(';') || matches!(token.kind, Kind::Number) {
            return Ok(false);
        }
        if token.is_word(lexer.text, &["VALUES", "VALUE"]) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Reads INSERT INTO users (id, name) VALUES, and REPLACE INTO.
pub fn read_insert(mut lexer: Lexer) -> Result<Head, Stop> {
    let mut head = Head {
        length: 0,
        table: Name::default(),
        columns: Vec::new(),
        broken: false,
        content: Content::Elsewhere,
    };
    const BEFORE: [&str; 13] = [
        "INSERT",
        "REPLACE",
        "INTO",
        "IGNORE",
        "LOW_PRIORITY",
        "HIGH_PRIORITY",
        "DELAYED",
        "OR",
        "ROLLBACK",
        "ABORT",
        "FAIL",
        "OVERWRITE",
        "TABLE",
    ];
    while lexer.peek()?.is_word(lexer.text, &BEFORE) {
        lexer.next()?;
    }
    head.length = lexer.pos;
    if lexer.peek()?.is_word(lexer.text, &["ALL", "FIRST"]) {
        lexer.next()?;
        head.length = lexer.pos;
        head.content = Content::Many;
        return Ok(head);
    }
    if !is_name(&lexer.peek()?) {
        return Ok(head);
    }
    head.table = read_name(&mut lexer)?;
    head.length = lexer.pos;

    loop {
        let token = lexer.peek()?;
        if token.is('(') {
            let mut inside = lexer;
            match read_columns(&mut inside)? {
                Some(columns) if head.columns.is_empty() => {
                    head.columns = columns;
                    lexer = inside;
                    continue;
                }
                // INSERT INTO users (1, 'ali'): the word VALUES is missing
                _ if values_follow(lexer)? => {
                    head.broken = true;
                    while !lexer.peek()?.is_word(lexer.text, &["VALUES", "VALUE"]) {
                        lexer.next()?;
                    }
                    continue;
                }
                _ => {
                    let mut inside = lexer;
                    inside.next()?;
                    let is_query = inside.peek()?.is_word(lexer.text, &["SELECT", "WITH"]);
                    if !is_query {
                        head.length = token.start;
                        head.content = Content::Values;
                    }
                    return Ok(head);
                }
            }
        }
        if !is_name(&token) {
            return Ok(head);
        }
        lexer.next()?;
        if token.is_word(lexer.text, &["VALUES", "VALUE"]) {
            head.content = Content::Values;
        } else if token.is_word(lexer.text, &["SET"]) {
            head.content = Content::Set;
        } else if token.is_word(lexer.text, &["OVERRIDING"]) {
            lexer.next()?; // SYSTEM
            lexer.next()?; // VALUE
            continue;
        } else if token.is_word(lexer.text, &["PARTITION"]) && lexer.peek()?.is('(') {
            while !lexer.next()?.is(')') {}
            continue;
        } else if token.is_word(lexer.text, &["AS"]) {
            lexer.next()?;
            continue;
        }
        if head.content != Content::Elsewhere {
            head.length = lexer.pos;
        }
        return Ok(head);
    }
}

/// Reads COPY users (id, name) FROM stdin; and the end of its line.
pub fn read_copy(whole: Lexer) -> Result<Head, Stop> {
    let mut lexer = whole;
    lexer.next()?;
    let mut head = Head {
        length: lexer.pos,
        table: Name::default(),
        columns: Vec::new(),
        broken: false,
        content: Content::Elsewhere,
    };
    if !is_name(&lexer.peek()?) {
        return Ok(head);
    }
    head.table = read_name(&mut lexer)?;
    if lexer.peek()?.is('(') {
        head.columns = read_columns(&mut lexer)?.unwrap_or_default();
    }
    head.length = lexer.pos;
    if !lexer.peek()?.is_word(lexer.text, &["FROM"]) {
        // The names can be broken, but the lines after them are still rows.
        head.columns.clear();
        head.broken = true;
        loop {
            let token = lexer.peek()?;
            if token.fresh || token.is_word(lexer.text, &["TO"]) {
                return Ok(head);
            }
            if token.is_word(lexer.text, &["FROM"]) {
                break;
            }
            lexer.next()?;
        }
    }
    lexer.next()?;
    if !lexer.peek()?.is_word(lexer.text, &["STDIN"]) {
        return Ok(head);
    }
    lexer.next()?;

    let mut format = CopyFormat::default();
    let mut delimiter = None;
    let mut null = None;

    // The rows start on the next line, also when the semicolon is missing or
    // a quote is open. Only options can stand on more lines.
    let rest = &lexer.text[lexer.pos..];
    let line = match rest.find('\n') {
        Some(end) => &rest[..end],
        None if lexer.at_end => rest,
        None => return Err(Stop::More),
    };
    let options = ["WITH", "CSV", "DELIMITER", "NULL", "HEADER", "FORMAT"];
    let more_lines = !line.contains(';')
        && (line.contains('(')
            || lexer
                .peek()
                .is_ok_and(|next| next.is('(') || next.is_word(lexer.text, &options)));
    if !more_lines {
        lexer.text = &lexer.text[..lexer.pos + line.len()];
        lexer.at_end = true;
    }
    loop {
        let token = match lexer.next() {
            Err(Stop::End) => break,
            token => token?,
        };
        if token.is(';') {
            break;
        }
        if token.is_word(lexer.text, &["CSV"]) {
            format.csv = true;
        } else if token.is_word(lexer.text, &["HEADER"]) {
            format.header = !lexer.peek()?.is_word(lexer.text, &["FALSE", "OFF"]);
        } else if token.is_word(lexer.text, &["DELIMITER", "DELIMITERS", "NULL"]) {
            if lexer.peek()?.is_word(lexer.text, &["AS"]) {
                lexer.next()?;
            }
            let value = lexer.peek()?;
            if matches!(value.kind, Kind::Text(_)) {
                let text = lexer.text[value.inner.0..value.inner.1].to_string();
                if token.is_word(lexer.text, &["NULL"]) {
                    null = Some(text);
                } else {
                    delimiter = Some(text.replace("\\t", "\t"));
                }
            }
        }
    }
    if format.csv {
        (format.delimiter, format.null) = (",".to_string(), String::new());
    }
    format.delimiter = delimiter
        .filter(|d| !d.is_empty())
        .unwrap_or(format.delimiter);
    format.null = null.unwrap_or(format.null);

    let rest = &whole.text[lexer.pos..];
    head.length = match rest.find('\n') {
        Some(end) => lexer.pos + end + 1,
        None if whole.at_end => whole.text.len(),
        None => return Err(Stop::More),
    };
    head.content = Content::Lines(format);
    Ok(head)
}

/// What a CREATE statement makes.
#[derive(Debug, Clone, PartialEq)]
pub enum Created {
    Table(Schema),
    /// A function or trigger, with statements inside it.
    Routine,
    Other,
}

pub fn read_create(mut lexer: Lexer) -> Result<Created, Stop> {
    const ROUTINES: [&str; 6] = [
        "TRIGGER",
        "FUNCTION",
        "PROCEDURE",
        "PROC",
        "EVENT",
        "PACKAGE",
    ];
    const OTHERS: [&str; 8] = [
        "VIEW", "INDEX", "DATABASE", "SCHEMA", "SEQUENCE", "TYPE", "USER", "ROLE",
    ];
    loop {
        let token = lexer.next()?;
        if token.is_word(lexer.text, &ROUTINES) {
            return Ok(Created::Routine);
        }
        if token.is(';') || token.is_word(lexer.text, &OTHERS) {
            return Ok(Created::Other);
        }
        if token.is_word(lexer.text, &["TABLE"]) {
            break;
        }
    }
    let mut if_missing = false;
    while lexer.peek()?.is_word(lexer.text, &["IF", "NOT", "EXISTS"]) {
        lexer.next()?;
        if_missing = true;
    }
    if !is_name(&lexer.peek()?) {
        return Ok(Created::Other);
    }
    let table = read_name(&mut lexer)?;
    if !lexer.peek()?.is('(') {
        return Ok(Created::Other); // CREATE TABLE x AS SELECT ...
    }
    lexer.next()?;

    let mut columns = Vec::new();
    let mut part: Vec<Token> = Vec::new();
    let mut depth = 0;
    let mut broken = true;
    loop {
        let token = match lexer.next() {
            Err(Stop::End) => break, // the file was cut
            token => token?,
        };
        if token.is(';') || token.fresh && token.is_word(lexer.text, &["INSERT", "GO"]) {
            break;
        }
        match token.kind {
            Kind::Symbol(')') if depth == 0 => {
                broken = false;
                break;
            }
            Kind::Symbol(',') if depth == 0 => {
                columns.extend(column_name(lexer.text, &part));
                part.clear();
                continue;
            }
            Kind::Symbol('(') => depth += 1,
            Kind::Symbol(')') => depth -= 1,
            _ => {}
        }
        if part.len() < 6 {
            part.push(token);
        }
    }
    columns.extend(column_name(lexer.text, &part));
    Ok(Created::Table(Schema::new(
        table, columns, broken, if_missing,
    )))
}

/// The column that a line of CREATE TABLE makes. Keys and rules make none.
pub fn column_name(text: &str, part: &[Token]) -> Option<String> {
    let first = part.first().filter(|token| is_name(token))?;
    let next = |words: &[&str]| part.get(1).is_some_and(|token| token.is_word(text, words));
    let bracket = part.get(1).is_some_and(|token| token.is('('));

    let is_rule = first.is_word(text, &["CONSTRAINT"])
        || first.is_word(text, &["PRIMARY", "FOREIGN"]) && next(&["KEY"])
        || first.is_word(text, &["PERIOD"]) && next(&["FOR"])
        || first.is_word(text, &["CHECK", "UNIQUE", "EXCLUDE"]) && bracket
        || first.is_word(text, &["UNIQUE", "FULLTEXT", "SPATIAL"]) && next(&["KEY", "INDEX"])
        || first.is_word(text, &["EXCLUDE"]) && next(&["USING"])
        || first.is_word(text, &["LIKE"]) && part.len() == 2
        // KEY by_name (name), but not key varchar(10)
        || first.is_word(text, &["KEY", "INDEX", "UNIQUE", "FULLTEXT", "SPATIAL"])
            && (bracket
                || part.get(2).is_some_and(|token| token.is('('))
                    && part.get(3).is_some_and(is_name)
                || next(&["CLUSTERED", "NONCLUSTERED"])
                || part.get(2).is_some_and(|token| token.is_word(text, &["USING"])));
    (!is_rule).then(|| name_text(text, first))
}

#[cfg(test)]
mod tests {
    use super::super::lexer::{Mode, tests::OTHER};
    use super::*;

    fn lexer(text: &str) -> Lexer<'_> {
        Lexer {
            text,
            pos: 0,
            at_end: true,
            fresh: true,
            dialect: OTHER,
            mode: Mode::Statement,
        }
    }

    #[test]
    fn reads_inserts_of_every_database() {
        for (text, table, columns, rest) in [
            ("INSERT INTO `users` VALUES (1)", "users", &[][..], " (1)"),
            (
                "INSERT [dbo].[users] ([id], [full name]) VALUES (1)",
                "dbo.users",
                &["id", "full name"],
                " (1)",
            ),
            (
                "insert or replace into \"a b\"(id) values(1)",
                "a b",
                &["id"],
                "(1)",
            ),
            (
                "INSERT INTO public.users (id, name) OVERRIDING SYSTEM VALUE VALUES (1)",
                "public.users",
                &["id", "name"],
                " (1)",
            ),
            ("INSERT INTO users (1, 'ali')", "users", &[], "(1, 'ali')"),
            (
                "INSERT INTO users (id, name VALUES (1)",
                "users",
                &["id", "name"],
                " (1)",
            ),
        ] {
            let head = read_insert(lexer(text)).unwrap();
            assert_eq!(head.content, Content::Values, "{text}");
            assert_eq!(
                (head.table.to_string(), &text[head.length..]),
                (table.into(), rest)
            );
            assert_eq!(head.columns, columns);
        }
        let head = read_insert(lexer("INSERT INTO a (id, \\b) VALUES (1)")).unwrap();
        assert!(head.broken && head.content == Content::Values);
        let head = read_insert(lexer("INSERT INTO a (id) SELECT id FROM b;")).unwrap();
        assert_eq!(head.content, Content::Elsewhere);
    }

    #[test]
    fn reads_columns_of_a_table() {
        let text = "CREATE TABLE IF NOT EXISTS `users` (
            `id` int(11) NOT NULL DEFAULT '0' COMMENT 'a, b',
            key varchar(10), price decimal(10,2), -- the price, in USD
            index_no int, \"check\" int,
            PRIMARY KEY (`id`), UNIQUE KEY `x` (`key`), KEY by_name (key), CONSTRAINT c CHECK (id > 0)
        ) ENGINE=InnoDB;";
        let Created::Table(schema) = read_create(lexer(text)).unwrap() else {
            panic!("not a table");
        };
        assert_eq!(schema.table.to_string(), "users");
        assert_eq!(schema.columns, ["id", "key", "price", "index_no", "check"]);
    }

    #[test]
    fn compares_table_names() {
        let name = |text: &str| read_name(&mut lexer(&format!("{text} "))).unwrap();
        assert!(name("public.users").same(&name("USERS")));
        assert!(!name("a.users").same(&name("b.users")));
        assert!(!name("\"Users\"").same(&name("`users`")));
        assert!(Name::from_option("dbo.Users").same(&name("[dbo].[users]")));
    }
}
