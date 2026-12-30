use crate::primitives::{Issue, IssueType, Record, Row};

pub struct Checker {
    headers: Vec<String>,
    width: Option<usize>,
}

impl Checker {
    pub fn new(headers: &[String]) -> Self {
        let width = if headers.is_empty() {
            None
        } else {
            Some(headers.len())
        };
        Self {
            headers: headers.to_vec(),
            width,
        }
    }

    pub fn width(&self) -> usize {
        self.width.unwrap_or(0)
    }

    /// Used when new columns are found while the file is being read.
    pub fn set_width(&mut self, width: usize) {
        self.width = Some(width);
    }

    fn is_header(&self, values: &[String]) -> bool {
        let same = |(a, b): (&String, &String)| a.trim() == b.trim();
        !self.headers.is_empty()
            && self.headers.len() == values.len()
            && self.headers.iter().zip(values).all(same)
    }

    pub fn check(&mut self, record: Record) -> (Option<Row>, Vec<Issue>) {
        let Record {
            ptr,
            values,
            raw,
            mut issues,
        } = record;

        if values.is_empty() {
            return (None, issues); // a comment
        }

        if values.iter().all(|value| value.trim().is_empty()) {
            issues.push(Issue::new(IssueType::BLANK, ptr, "skipped", raw));
            return (None, issues);
        }

        if self.is_header(&values) {
            let fix = "skipped repeated header";
            issues.push(Issue::new(IssueType::HEADER, ptr, fix, raw));
            return (None, issues);
        }

        let found = values.len();
        let width = *self.width.get_or_insert(found);

        let mut row = Row::new(ptr.clone());
        for value in values {
            if row.values.len() < width {
                row.add_value(Some(value));
            } else {
                row.add_extra(value);
            }
        }
        while row.values.len() < width {
            row.add_value(None::<String>);
        }

        if found < width {
            let fix = format!("filled {} missing", width - found);
            issues.push(Issue::new(IssueType::SHORT, ptr, fix, raw));
        } else if found > width {
            let fix = format!("moved {} to extra", found - width);
            issues.push(Issue::new(IssueType::LONG, ptr, fix, raw));
        }
        (Some(row), issues)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Pointer;

    fn record(line: usize, values: &[&str]) -> Record {
        Record {
            ptr: Pointer::new("users", line),
            values: values.iter().map(|value| value.to_string()).collect(),
            raw: values.join(","),
            issues: Vec::new(),
        }
    }

    fn checker() -> Checker {
        Checker::new(&["id".to_string(), "name".to_string()])
    }

    #[test]
    fn good_row_has_no_issues() {
        let (row, issues) = checker().check(record(2, &["1", "ali"]));
        assert_eq!(row.unwrap().values.len(), 2);
        assert!(issues.is_empty());
    }

    #[test]
    fn row_without_values_is_skipped() {
        let (row, issues) = checker().check(record(2, &[]));
        assert!(row.is_none());
        assert!(issues.is_empty()); // the parser reports it
    }

    #[test]
    fn blank_row_is_skipped() {
        let (row, issues) = checker().check(record(2, &["", " "]));
        assert!(row.is_none());
        assert_eq!(issues[0].issue_type, IssueType::BLANK);
    }

    #[test]
    fn repeated_header_is_skipped() {
        let (row, issues) = checker().check(record(5, &["id", " name"]));
        assert!(row.is_none());
        assert_eq!(issues[0].issue_type, IssueType::HEADER);
    }

    #[test]
    fn short_row_is_filled() {
        let (row, issues) = checker().check(record(2, &["1"]));
        assert_eq!(row.unwrap().values, [Some("1".to_string()), None]);
        assert_eq!(issues[0].issue_type, IssueType::SHORT);
    }

    #[test]
    fn long_row_keeps_extra() {
        let (row, issues) = checker().check(record(2, &["1", "ali", "x"]));
        assert_eq!(row.unwrap().extra, ["x"]);
        assert_eq!(issues[0].issue_type, IssueType::LONG);
    }

    #[test]
    fn identical_rows_are_fine() {
        let mut checker = checker();
        for line in 2..4 {
            let (row, issues) = checker.check(record(line, &["1", "ali"]));
            assert!(row.is_some());
            assert!(issues.is_empty());
        }
    }
}
