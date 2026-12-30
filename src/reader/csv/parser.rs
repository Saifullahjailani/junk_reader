use std::{
    fs::File,
    io::{BufRead, BufReader, Lines},
};

use super::spliter::Spliter;
use crate::primitives::{Dialect, Pointer, Record, Source};
use crate::reader::{Parser, ReadError};

pub struct CsvParser {
    table: String,
    dialect: Dialect,
    headers: Vec<String>,
    lines: Lines<BufReader<File>>,
    line: usize,
}

impl CsvParser {
    pub fn open(source: &Source) -> Result<Self, ReadError> {
        let mut parser = Self {
            table: source.table.clone(),
            dialect: source.options.dialect.clone().unwrap_or_default(),
            headers: Vec::new(),
            lines: BufReader::new(File::open(&source.path)?).lines(),
            line: 0,
        };

        if parser.dialect.has_header
            && let Some(first) = parser.next()
        {
            parser.headers = first?.values;
        }

        Ok(parser)
    }
}

impl Parser for CsvParser {
    fn headers(&self) -> &[String] {
        &self.headers
    }
}

impl Iterator for CsvParser {
    type Item = Result<Record, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut raw = match self.lines.next()? {
            Ok(line) => line,
            Err(error) => return Some(Err(error.into())),
        };
        self.line += 1;
        let start = self.line;

        let mut spliter = Spliter::new(&self.dialect);
        spliter.feed(&raw);

        // A quoted value can continue on the next line.
        while spliter.in_quotes() {
            match self.lines.next() {
                Some(Ok(line)) => {
                    self.line += 1;
                    spliter.feed("\n");
                    spliter.feed(&line);
                    raw.push('\n');
                    raw.push_str(&line);
                }
                Some(Err(error)) => return Some(Err(error.into())),
                None => break,
            }
        }

        Some(Ok(Record {
            ptr: Pointer::new(self.table.clone(), start),
            values: spliter.finish(),
            raw,
        }))
    }
}
