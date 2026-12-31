use std::sync::Arc;

use super::Parser;
use crate::primitives::{Issue, Record};
use crate::reader::ReadError;

/// Gives only the table that the user asked for.
pub struct OneTable<P> {
    parser: P,
    asked: String,
    /// Where each table of the file stands in the result.
    places: Vec<Option<usize>>,
    first: Option<Record>,
    header_issues: Vec<Issue>,
}

impl<P: Parser> OneTable<P> {
    pub fn open(parser: P, asked: &str) -> Result<Self, ReadError> {
        let mut only = Self {
            asked: asked.trim().to_string(),
            places: Vec::new(),
            first: None,
            header_issues: parser.header_issues().to_vec(),
            parser,
        };
        let mut tables: Vec<String> = Vec::new();
        while let Some(record) = only.parser.next().transpose()? {
            if only.place().is_some() {
                only.first = Some(record);
                return Ok(only);
            }
            if only.places.len() > tables.len() {
                let name = only.parser.table_name();
                tables.push(name.map_or(String::new(), |name| name.to_string()));
            }
        }
        if tables.is_empty() {
            return Ok(only); // an empty file
        }
        Err(ReadError::NoTable {
            name: only.asked,
            tables,
        })
    }

    /// The place of the last record in the result. "users" also means data.users
    fn place(&mut self) -> Option<usize> {
        let table = self.parser.table();
        if table >= self.places.len() {
            let is_asked = self.parser.table_name().is_some_and(|name| {
                let before = name.strip_suffix(self.asked.as_str());
                before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
            });
            let next = self.places.iter().flatten().count();
            self.places.push(is_asked.then_some(next));
        }
        self.places[table]
    }
}

impl<P: Parser> Parser for OneTable<P> {
    fn headers(&self) -> &[String] {
        match self.first {
            Some(_) => &[], // no row was returned yet
            None => self.parser.headers(),
        }
    }

    fn header_line(&self) -> usize {
        self.parser.header_line()
    }

    fn header_issues(&self) -> &[Issue] {
        match self.table() {
            0 => &self.header_issues,
            _ => &[],
        }
    }

    fn table(&self) -> usize {
        let place = self.places.get(self.parser.table());
        place.copied().flatten().unwrap_or(0)
    }

    fn table_name(&self) -> Option<Arc<str>> {
        self.parser.table_name()
    }

    fn more_tables(&self) -> bool {
        self.parser.more_tables()
    }

    fn damage(&self) -> Option<(usize, &str)> {
        self.parser.damage()
    }

    fn settings(&self) -> Vec<(&'static str, String)> {
        let mut settings = self.parser.settings();
        for (key, value) in &mut settings {
            if *key == "list_name"
                && let Some(name) = self.parser.table_name()
            {
                *value = name.to_string();
            }
        }
        settings
    }
}

impl<P: Parser> Iterator for OneTable<P> {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(record) = self.first.take() {
            return Some(Ok(record));
        }
        loop {
            let record = self.parser.next()?;
            if record.is_err() || self.place().is_some() {
                return Some(record);
            }
        }
    }
}
