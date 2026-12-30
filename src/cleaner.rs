use crate::hidden::clean_text;
use crate::primitives::{CleanRow, Issue, IssueType, Row};

pub struct Cleaner {
    null_values: Vec<String>,
}

impl Cleaner {
    pub fn new(null_values: &[String]) -> Self {
        Self {
            // Values are trimmed before they are compared.
            null_values: null_values
                .iter()
                .map(|null| null.trim().to_string())
                .collect(),
        }
    }

    fn is_missing(&self, text: &str) -> bool {
        text.is_empty() || self.null_values.iter().any(|null| null == text)
    }

    pub fn clean(&self, row: Row) -> (CleanRow, Vec<Issue>) {
        let mut issues = Vec::new();
        let mut clean = CleanRow::new(row.ptr);

        for (index, value) in row.values.into_iter().enumerate() {
            let Some(before) = value else {
                clean.add_value(None::<String>);
                continue;
            };

            let text = clean_text(&before);
            if text != before.trim() {
                issues.push(Issue::new(
                    IssueType::HIDDEN,
                    clean.ptr.clone(),
                    format!("removed hidden characters in column {}", index + 1),
                    before.as_str(),
                ));
            }
            clean.add_value(Some(text).filter(|text| !self.is_missing(text)));
        }
        for extra in row.extra {
            clean.add_extra(extra);
        }

        (clean, issues)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Pointer;

    fn cleaner() -> Cleaner {
        Cleaner::new(&["NULL".to_string(), "N/A".to_string()])
    }

    fn row(values: &[Option<&str>]) -> Row {
        let mut row = Row::new(Pointer::new("users", 2));
        for value in values {
            row.add_value(*value);
        }
        row
    }

    #[test]
    fn trims_spaces() {
        let (clean, _) = cleaner().clean(row(&[Some(" ali ")]));
        assert_eq!(clean.values, [Some("ali".to_string())]);
    }

    #[test]
    fn hidden_characters_are_reported() {
        let (clean, issues) = cleaner().clean(row(&[Some("NULL\u{200B}"), Some(" ali ")]));
        assert_eq!(clean.values, [None, Some("ali".to_string())]);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].issue_type, IssueType::HIDDEN);
    }

    #[test]
    fn turns_missing_values_into_none() {
        let (clean, _) = cleaner().clean(row(&[Some("NULL"), Some(" N/A "), Some(""), None]));
        assert_eq!(clean.values, [None, None, None, None]);
    }

    #[test]
    fn spaces_in_null_values_are_ignored() {
        let cleaner = Cleaner::new(&[" NULL ".to_string()]);
        assert_eq!(cleaner.clean(row(&[Some("NULL")])).0.values, [None]);
    }

    #[test]
    fn keeps_pointer_and_extra() {
        let mut row = row(&[Some("1")]);
        row.add_extra("x");

        let (clean, _) = cleaner().clean(row);
        assert_eq!(clean.ptr, Pointer::new("users", 2));
        assert_eq!(clean.extra, Some(vec!["x".to_string()]));
    }
}
