use crate::checker::Checker;
use crate::cleaner::Cleaner;
use crate::header::clean_headers;
use crate::primitives::{
    CleanRow, Column, DataType, Issue, IssueType, Pointer, Report, Source, Table,
};
use crate::reader::ReadError;
use crate::reader::file::{self, Parser};

/// What is known about one table of the file.
struct TableState {
    name: String,
    checker: Checker,
    names: Vec<String>,
    original_names: Vec<String>,
    filled: Vec<usize>, // rows with a value, for every column
    returned: usize,
}

pub struct RowStream {
    parser: Box<dyn Parser>,
    cleaner: Cleaner,
    pub report: Report,
    tables: Vec<TableState>,
    current: usize,
    max_rows: Option<usize>, // in every table
    finished: bool,
}

impl RowStream {
    pub fn open(source: &Source) -> Result<Self, ReadError> {
        let parser = file::open(source)?;
        let mut report = Report::new(source.table.clone());
        report.settings = parser.settings();

        let mut stream = Self {
            cleaner: Cleaner::new(&source.options.null_values),
            report,
            tables: Vec::new(),
            current: 0,
            parser,
            max_rows: source.options.max_rows,
            finished: false,
        };
        stream.start_table();
        Ok(stream)
    }

    fn start_table(&mut self) {
        for issue in self.parser.header_issues() {
            self.report.add_issue(issue.clone());
        }

        let name = match self.parser.table_name() {
            Some(name) => name.to_string(),
            None => self.report.table.clone(),
        };
        let headers = self.parser.headers();
        let ptr = Pointer::new(name.as_str(), self.parser.header_line());
        let (names, issues) = clean_headers(headers, &ptr);
        for issue in issues {
            self.report.add_issue(issue);
        }
        self.tables.push(TableState {
            name,
            checker: Checker::new(headers),
            names,
            original_names: headers.to_vec(),
            filled: Vec::new(),
            returned: 0,
        });
    }

    /// Reports when the rest of the file could not be read.
    fn finish(&mut self) {
        if !self.finished
            && let Some((line, error)) = self.parser.damage()
        {
            let ptr = Pointer::new(self.report.table.as_str(), line);
            let fix = "returned the rows before the damaged part of this .gz file, \
                       the last one can be incomplete";
            let issue = Issue::new(IssueType::UNREADABLE, ptr, fix, error);
            self.report.add_issue(issue);
        }
        self.finished = true;
    }

    /// The position of the table that the last row belongs to.
    pub fn table(&self) -> usize {
        self.current
    }

    /// The number of tables found so far.
    pub fn table_count(&self) -> usize {
        self.tables.len()
    }

    pub fn table_name(&self, table: usize) -> &str {
        &self.tables[table].name
    }

    /// The number of columns found so far.
    pub fn width(&self, table: usize) -> usize {
        self.tables[table].checker.width()
    }

    pub fn columns(&self, table: usize) -> Vec<Column> {
        let table = &self.tables[table];
        let mut columns = Vec::new();

        for index in 0..table.checker.width() {
            let name = match table.names.get(index) {
                Some(name) => name.clone(),
                None => format!("column_{}", index + 1), // no header in the file
            };

            columns.push(Column {
                name,
                original_name: table.original_names.get(index).cloned().unwrap_or_default(),
                data_type: DataType::TEXT,
                remote_types: Vec::new(),
                nullable: table.returned == 0 || table.filled.get(index) != Some(&table.returned),
                primary_key: false,
            });
        }

        columns
    }
}

impl TableState {
    /// Adds the columns that the parser found in the last record.
    fn add_new_columns(&mut self, headers: &[String]) {
        if headers.len() > self.names.len() {
            self.names.extend_from_slice(&headers[self.names.len()..]);
            let known = self.original_names.len();
            self.original_names.extend_from_slice(&headers[known..]);
            self.checker.set_width(self.names.len());
        }
    }

    fn count(&mut self, row: &CleanRow) {
        self.returned += 1;
        if self.filled.len() < row.values.len() {
            self.filled.resize(row.values.len(), 0);
        }
        for (count, value) in self.filled.iter_mut().zip(&row.values) {
            *count += usize::from(value.is_some());
        }
    }
}

impl Iterator for RowStream {
    type Item = Result<CleanRow, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        let max = self.max_rows.unwrap_or(usize::MAX);
        loop {
            if self.tables[self.current].returned >= max && !self.parser.more_tables() {
                return None;
            }
            let record = match self.parser.next() {
                Some(Ok(record)) => record,
                Some(Err(error)) => return Some(Err(error)),
                None => {
                    self.finish();
                    return None;
                }
            };

            self.current = self.parser.table();
            if self.current == self.tables.len() {
                self.start_table();
            }
            let table = &mut self.tables[self.current];
            if table.returned >= max {
                continue; // only the tables after this one are needed
            }

            table.add_new_columns(self.parser.headers());
            let (row, mut issues) = table.checker.check(record);
            let row = row.map(|row| {
                let (row, hidden) = self.cleaner.clean(row);
                issues.extend(hidden);
                row
            });

            let clean = issues.is_empty();
            for issue in issues {
                self.report.add_issue(issue);
            }

            match row {
                None => self.report.rows_skipped += usize::from(!clean), // try the next one
                Some(row) => {
                    table.count(&row);
                    if clean {
                        self.report.rows_clean += 1;
                    } else {
                        self.report.rows_fixed += 1;
                    }
                    return Some(Ok(row));
                }
            }
        }
    }
}

pub fn read(source: &Source) -> Result<(Vec<Table>, Report), ReadError> {
    let mut stream = RowStream::open(source)?;
    let mut rows: Vec<Vec<CleanRow>> = Vec::new();

    while let Some(row) = stream.next() {
        rows.resize_with(stream.table_count(), Vec::new);
        rows[stream.table()].push(row?);
    }
    rows.resize_with(stream.table_count(), Vec::new);

    let mut tables = Vec::new();
    for (index, mut rows) in rows.into_iter().enumerate() {
        // The first rows can be shorter, when columns were found later.
        for row in &mut rows {
            row.values.resize(stream.width(index), None);
        }
        let mut table = Table::new(stream.table_name(index), stream.columns(index));
        table.rows = rows;
        tables.push(table);
    }

    Ok((tables, stream.report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::ReadOptions;

    fn read_text(name: &str, text: &str, options: ReadOptions) -> (Table, Report) {
        let path = std::env::temp_dir().join(format!("junk_{name}_{}.csv", std::process::id()));
        std::fs::write(&path, text).unwrap();

        let source = Source {
            table: "users".to_string(),
            path: path.clone(),
            options,
        };
        let result = read(&source);
        std::fs::remove_file(path).unwrap();
        let (mut tables, report) = result.unwrap();
        assert_eq!(tables.len(), 1);
        (tables.remove(0), report)
    }

    #[test]
    fn reads_a_messy_file() {
        let text = "id, name ,\n1, ali ,x\n\n2\n3,NULL,y,extra\n1, ali ,x\n";
        let options = ReadOptions {
            null_values: vec!["NULL".to_string()],
            ..Default::default()
        };
        let (table, report) = read_text("messy", text, options);

        let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "name", "column_3"]);

        assert_eq!(table.rows.len(), 4);
        assert_eq!(table.rows[0].values[1], Some("ali".to_string()));
        assert_eq!(table.rows[2].values[1], None);

        assert_eq!(report.rows_read(), 5);
        assert_eq!(report.rows_clean, 2);
        assert_eq!(report.rows_fixed, 2);
        assert_eq!(report.rows_skipped, 1);
        assert_eq!(report.issues.len(), 4);
    }

    #[test]
    fn names_columns_without_a_header() {
        let options = ReadOptions {
            has_header: Some(false),
            ..Default::default()
        };
        let (table, _) = read_text("no_header", "1,ali\n2,sara\n", options);

        assert_eq!(table.columns[1].name, "column_2");
        assert_eq!(table.rows.len(), 2);
    }

    #[test]
    fn skips_and_limits_rows() {
        let options = ReadOptions {
            skip_rows: Some(2),
            max_rows: Some(2),
            ..Default::default()
        };
        let text = "Sales report\n\nid;name;\n1;ali;x\n\n2;sara;y\n3;omar;z\n";
        let (table, report) = read_text("limits", text, options);

        assert_eq!(table.columns[1].name, "name");
        assert_eq!(table.rows.len(), 2); // the blank line does not count
        assert_eq!(table.rows[1].values[1], Some("sara".to_string()));
        assert_eq!(report.issues[0].ptr.line, 3); // the blank header
    }
}
