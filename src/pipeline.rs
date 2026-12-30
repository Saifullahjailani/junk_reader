use crate::checker::Checker;
use crate::cleaner::Cleaner;
use crate::header::clean_headers;
use crate::primitives::{CleanRow, Column, DataType, Pointer, Report, Source, Table};
use crate::reader::{self, Parser, ReadError};

pub struct RowStream {
    parser: Box<dyn Parser>,
    checker: Checker,
    cleaner: Cleaner,
    pub report: Report,
    names: Vec<String>,
    max_rows: Option<usize>,
}

impl RowStream {
    pub fn open(source: &Source) -> Result<Self, ReadError> {
        let parser = reader::open(source)?;
        let mut report = Report::new(source.table.clone());
        report.settings = parser.settings();

        for issue in parser.header_issues() {
            report.add_issue(issue.clone());
        }

        let ptr = Pointer::new(source.table.clone(), parser.header_line());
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
            max_rows: source.options.max_rows,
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
        let returned = self.report.rows_clean + self.report.rows_fixed;
        if self.max_rows.is_some_and(|max| returned >= max) {
            return None;
        }
        loop {
            let record = match self.parser.next()? {
                Ok(record) => record,
                Err(error) => return Some(Err(error)),
            };
            let (row, mut issues) = self.checker.check(record);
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
                None => self.report.rows_skipped += 1, // blank: try the next one
                Some(row) => {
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
