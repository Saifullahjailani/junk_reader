use std::collections::HashSet;

use crate::primitives::{Issue, IssueType, Record, Row};

pub struct Checker {
    width: Option<usize>,
    seen: HashSet<u128>,
}

impl Checker {
    pub fn new(headers: &[String]) -> Self {
        let width = if headers.is_empty() {
            None
        } else {
            Some(headers.len())
        };
        Self {
            width,
            seen: HashSet::new(),
        }
    }

    pub fn width(&self) -> usize {
        self.width.unwrap_or(0)
    }

    pub fn check(&mut self, record: Record) -> (Option<Row>, Vec<Issue>) {
        let Record {
            ptr,
            values,
            raw,
            mut issues,
        } = record;

        if values.iter().all(|value| value.trim().is_empty()) {
            issues.push(Issue::new(IssueType::BLANK, ptr, "skipped", raw));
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
        row.set_digest();
        if found < width {
            let fix = format!("filled {} missing", width - found);
            issues.push(Issue::new(IssueType::SHORT, ptr.clone(), fix, raw.clone()));
        } else if found > width {
            let fix = format!("moved {} to extra", found - width);
            issues.push(Issue::new(IssueType::LONG, ptr.clone(), fix, raw.clone()));
        }
        let digest = u128::from_str_radix(&row.sha256_digest[..32], 16).unwrap();
        if !self.seen.insert(digest) {
            issues.push(Issue::new(IssueType::REPEATED, ptr, "kept", raw));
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
    fn blank_row_is_skipped() {
        let (row, issues) = checker().check(record(2, &["", " "]));
        assert!(row.is_none());
        assert_eq!(issues[0].issue_type, IssueType::BLANK);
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
    fn repeated_row_is_reported() {
        let mut checker = checker();
        checker.check(record(2, &["1", "ali"]));
        let (row, issues) = checker.check(record(3, &["1", "ali"]));
        assert!(row.is_some());
        assert_eq!(issues[0].issue_type, IssueType::REPEATED);
    }
}
