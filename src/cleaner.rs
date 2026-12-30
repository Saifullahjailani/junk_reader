use crate::primitives::CleanRow;
use crate::primitives::Row;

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

    fn clean_value(&self, text: &str) -> Option<String> {
        let text = text.trim();

        if text.is_empty() || self.null_values.iter().any(|null| null == text) {
            None
        } else {
            Some(text.to_string())
        }
    }

    pub fn clean(&self, row: Row) -> CleanRow {
        let mut clean = CleanRow::new(row.ptr);

        for value in row.values {
            clean.add_value(value.and_then(|text| self.clean_value(&text)));
        }
        for extra in row.extra {
            clean.add_extra(extra);
        }

        clean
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
        let clean = cleaner().clean(row(&[Some(" ali ")]));
        assert_eq!(clean.values, [Some("ali".to_string())]);
    }

    #[test]
    fn turns_missing_values_into_none() {
        let clean = cleaner().clean(row(&[Some("NULL"), Some(" N/A "), Some(""), None]));
        assert_eq!(clean.values, [None, None, None, None]);
    }

    #[test]
    fn spaces_in_null_values_are_ignored() {
        let cleaner = Cleaner::new(&[" NULL ".to_string()]);
        assert_eq!(cleaner.clean(row(&[Some("NULL")])).values, [None]);
    }

    #[test]
    fn keeps_pointer_and_extra() {
        let mut row = row(&[Some("1")]);
        row.add_extra("x");

        let clean = cleaner().clean(row);
        assert_eq!(clean.ptr, Pointer::new("users", 2));
        assert_eq!(clean.extra, Some(vec!["x".to_string()]));
    }
}
