use crate::checker::Checker;
use crate::cleaner::Cleaner;
use crate::header::clean_headers;
use crate::primitives::{CleanRow, Column, DataType, IssueType, Pointer, Report, Source, Table};
use crate::reader::{self, Parser, ReadError};

pub struct RowStream {
    parser: Box<dyn Parser>,
    checker: Checker,
    cleaner: Cleaner,
    pub report: Report,
    names: Vec<String>,
}

impl RowStream {
    pub fn open(source: &Source) -> Result<Self, ReadError> {
        let parser = reader::open(source)?;
        let mut report = Report::new(source.table.clone());

        for issue in parser.header_issues() {
            report.add_issue(issue.clone());
        }

        let ptr = Pointer::new(source.table.clone(), 1);
        let (names, issues) = clean_headers(parser.headers(), &ptr);
        for issue in issues {
            report.add_issue(issue);
        }
        Ok(Self {
            checker: Checker::new(parser.headers()),
            cleaner: Cleaner::new(&source.options.null_values),
            report,
            names,
            parser,
        })
    }

    pub fn columns(&self) -> Vec<Column> {
        let headers = self.parser.headers();
        let mut columns = Vec::new();

        for index in 0..self.checker.width() {
            let name = match self.names.get(index) {
                Some(name) => name.clone(),
                None => format!("column_{}", index + 1), // no header in the file
            };

            columns.push(Column {
                name,
                original_name: headers.get(index).cloned().unwrap_or_default(),
                data_type: DataType::TEXT,
                remote_types: Vec::new(),
                nullable: true,
                primary_key: false,
            });
        }

        columns
    }
}

impl Iterator for RowStream {
    type Item = Result<CleanRow, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let record = match self.parser.next()? {
                Ok(record) => record,
                Err(error) => return Some(Err(error)),
            };
            let (row, issues) = self.checker.check(record);
            self.report.rows_read += 1;

            let clean = issues
                .iter()
                .all(|issue| issue.issue_type == IssueType::REPEATED);
            for issue in issues {
                self.report.add_issue(issue);
            }

            match row {
                None => self.report.rows_skipped += 1, // blank: try the next one
                Some(row) => {
                    if clean {
                        self.report.rows_clean += 1;
                    } else {
                        self.report.rows_fixed += 1;
                    }
                    return Some(Ok(self.cleaner.clean(row)));
                }
            }
        }
    }
}

pub fn read(source: &Source) -> Result<(Table, Report), ReadError> {
    let mut stream = RowStream::open(source)?;
    let mut rows = Vec::new();

    for row in &mut stream {
        rows.push(row?);
    }

    let mut table = Table::new(source.table.clone(), stream.columns());
    table.rows = rows;

    Ok((table, stream.report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::{Dialect, ReadOptions};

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
        result.unwrap()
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

        assert_eq!(report.rows_read, 5);
        assert_eq!(report.rows_clean, 2);
        assert_eq!(report.rows_fixed, 2);
        assert_eq!(report.rows_skipped, 1);
        assert_eq!(report.issues.len(), 5);
    }

    #[test]
    fn names_columns_without_a_header() {
        let options = ReadOptions {
            dialect: Some(Dialect {
                has_header: false,
                ..Default::default()
            }),
            ..Default::default()
        };
        let (table, _) = read_text("no_header", "1,ali\n2,sara\n", options);

        assert_eq!(table.columns[1].name, "column_2");
        assert_eq!(table.rows.len(), 2);
    }
}
