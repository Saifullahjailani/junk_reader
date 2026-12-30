use std::{collections::HashSet, sync::Arc};

use crate::primitives::{Issue, IssueType, Record, Row};

pub struct Checker {
    headers: Vec<String>,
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
            headers: headers.to_vec(),
            width,
            seen: HashSet::new(),
        }
    }

    pub fn width(&self) -> usize {
        self.width.unwrap_or(0)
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

        let mut found_issues = Vec::new();
        if found < width {
            let fix = format!("filled {} missing", width - found);
            found_issues.push((IssueType::SHORT, fix));
        } else if found > width {
            let fix = format!("moved {} to extra", found - width);
            found_issues.push((IssueType::LONG, fix));
        }

        // Half of the digest is enough to recognise a repeated row.
        let digest = u128::from_be_bytes(row.digest()[..16].try_into().unwrap());
        if !self.seen.insert(digest) {
            found_issues.push((IssueType::REPEATED, "kept".to_string()));
        }

        if !found_issues.is_empty() {
            let raw: Arc<str> = raw.into(); // one copy for all issues
            for (issue_type, fix) in found_issues {
                issues.push(Issue::new(issue_type, ptr.clone(), fix, raw.clone()));
            }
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
    fn issues_share_the_original_text() {
        let mut checker = checker();
        checker.check(record(2, &["1"]));
        let (_, issues) = checker.check(record(3, &["1"]));

        assert_eq!(issues[0].issue_type, IssueType::SHORT);
        assert_eq!(issues[1].issue_type, IssueType::REPEATED);
        assert!(Arc::ptr_eq(&issues[0].before, &issues[1].before));
        assert!(Arc::ptr_eq(&issues[0].ptr.table, &issues[1].ptr.table));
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
