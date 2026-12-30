use crate::checker::Checker;
use crate::cleaner::Cleaner;
use crate::primitives::{Column, DataType, IssueType, Report, Source, Table};
use crate::reader::{self, ReadError};

pub fn read(source: &Source) -> Result<(Table, Report), ReadError> {
    let parser = reader::open(source)?;
    let headers = parser.headers().to_vec();

    let mut checker = Checker::new(&headers);
    let cleaner = Cleaner::new(&source.options.null_values);
    let mut report = Report::new(source.table.clone());
    let mut rows = Vec::new();

    for record in parser {
        let (row, issues) = checker.check(record?);
        report.rows_read += 1;

        match row {
            None => report.rows_skipped += 1,
            Some(row) => {
                if issues
                    .iter()
                    .all(|issue| issue.issue_type == IssueType::REPEATED)
                {
                    report.rows_clean += 1;
                } else {
                    report.rows_fixed += 1;
                }
                rows.push(cleaner.clean(row));
            }
        }

        for issue in issues {
            report.add_issue(issue);
        }
    }
    let width = if headers.is_empty() {
        rows.first().map_or(0, |row| row.values.len())
    } else {
        headers.len()
    };

    let mut table = Table::new(source.table.clone(), columns(&headers, width));
    table.rows = rows;

    Ok((table, report))
}

fn columns(headers: &[String], width: usize) -> Vec<Column> {
    let mut columns = Vec::new();

    for index in 0..width {
        let original_name = headers.get(index).cloned().unwrap_or_default();
        let name = match original_name.trim() {
            "" => format!("column_{}", index + 1),
            name => name.to_string(),
        };

        columns.push(Column {
            name,
            original_name,
            data_type: DataType::TEXT,
            remote_types: Vec::new(),
            nullable: true,
            primary_key: false,
        });
    }

    columns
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
        assert_eq!(report.issues.len(), 4);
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
