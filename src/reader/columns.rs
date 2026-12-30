use std::borrow::Cow;
use std::collections::HashMap;

use crate::hidden::clean_text;
use crate::primitives::{Issue, IssueType, Pointer, Record};

/// A key and its value.
pub type Pair<'a> = (Cow<'a, str>, Cow<'a, str>);

/// Names that are data, like {"user_1": 5}, would add a column for every row.
const MAX_COLUMNS: usize = 2_000;

/// All columns found so far. A new one goes at the end, and none ever moves,
/// so rows that were already returned stay correct.
#[derive(Default)]
pub struct Columns {
    names: Vec<String>,
    by_key: HashMap<String, usize>,
    /// Keys that needed another name: the column and the key in the file.
    renamed: Vec<(usize, String)>,
}

impl Columns {
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Adds a column at the end, if there is none with this name.
    pub fn add(&mut self, name: &str) {
        self.find(self.names.len(), name);
    }

    /// Gives a column a new name, which no other column has.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(column) = self.names.iter().position(|name| name == from) {
            self.by_key.retain(|_, found| *found != column);
            self.by_key.insert(to.to_string(), column);
            self.names[column] = to.to_string();
        }
    }

    /// Makes the record of one row, and reports new names for its keys.
    pub fn record(
        &mut self,
        pairs: Vec<Pair>,
        raw: &str,
        ptr: Pointer,
        mut issues: Vec<Issue>,
    ) -> Record {
        if pairs.is_empty() {
            issues.push(Issue::new(IssueType::BLANK, ptr.clone(), "skipped", raw)); // {}
            return skipped_record(ptr, issues);
        }

        let values = self.place(pairs);
        for (column, key) in std::mem::take(&mut self.renamed) {
            let name = &self.names[column];
            let fix = format!("renamed column {} to {name}", column + 1);
            issues.push(Issue::new(IssueType::HEADER, ptr.clone(), fix, key));
        }

        Record {
            ptr,
            values,
            raw: raw.to_string(),
            issues,
        }
    }

    /// Puts the values of one object in the order of the columns. Values
    /// without a column of their own follow after the last column.
    pub fn place(&mut self, pairs: Vec<Pair>) -> Vec<String> {
        let mut values = vec![String::new(); self.names.len()];
        let mut extra = Vec::new();

        for (position, (key, value)) in pairs.into_iter().enumerate() {
            let Some(column) = self.find(position, &key) else {
                extra.push(format!("{key}: {value}"));
                continue;
            };
            if column == values.len() {
                values.push(String::new());
            }

            // The same key twice: keep the last value, like other JSON readers.
            let first = std::mem::replace(&mut values[column], value.into_owned());
            if !first.is_empty() && first != values[column] {
                extra.push(format!("{}: {first}", self.names[column]));
            }
        }

        values.extend(extra);
        values
    }

    /// Finds the column of a key, or adds it. `None` when there are too many.
    fn find(&mut self, position: usize, key: &str) -> Option<usize> {
        // Most lines have the same keys in the same order.
        if self.names.get(position).is_some_and(|name| name == key) {
            return Some(position);
        }
        if let Some(column) = self.by_key.get(key) {
            return Some(*column);
        }

        // "id " and "id" are the same column.
        let name = clean_text(key);
        if let Some(column) = self.by_key.get(name.as_ref()).copied() {
            self.by_key.insert(key.to_string(), column);
            return Some(column);
        }
        if self.names.len() == MAX_COLUMNS {
            return None;
        }

        let column = self.names.len();
        let name = self.free_name(name);
        if name != key.trim() {
            self.renamed.push((column, key.to_string()));
        }
        self.by_key.insert(clean_text(key).into_owned(), column);
        self.by_key.insert(key.to_string(), column);
        self.names.push(name);
        Some(column)
    }

    /// An empty key gets a name like column_3.
    fn free_name(&self, name: Cow<str>) -> String {
        let base = if name.is_empty() {
            format!("column_{}", self.names.len() + 1)
        } else {
            name.into_owned()
        };

        let mut free = base.clone();
        let mut number = 2;
        while self.names.contains(&free) {
            free = format!("{base}_{number}");
            number += 1;
        }
        free
    }
}

/// The checker ignores records without values: their issues say why.
pub fn skipped_record(ptr: Pointer, issues: Vec<Issue>) -> Record {
    Record {
        ptr,
        values: Vec::new(),
        raw: String::new(),
        issues,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(columns: &mut Columns, pairs: &[(&'static str, &'static str)]) -> Vec<String> {
        let pairs = pairs.iter().map(|(k, v)| ((*k).into(), (*v).into()));
        columns.place(pairs.collect())
    }

    #[test]
    fn new_columns_go_at_the_end() {
        let mut columns = Columns::default();
        assert_eq!(
            place(&mut columns, &[("id", "1"), ("name", "ali")]),
            ["1", "ali"]
        );
        assert_eq!(
            place(&mut columns, &[("city", "Kabul"), ("id", "2")]),
            ["2", "", "Kabul"]
        );
        assert_eq!(place(&mut columns, &[("name", "sara")]), ["", "sara", ""]);
        assert_eq!(columns.names(), ["id", "name", "city"]);
        assert!(columns.renamed.is_empty());
    }

    #[test]
    fn spaces_around_a_key_do_not_matter() {
        let mut columns = Columns::default();
        place(&mut columns, &[(" id", "1")]);
        assert_eq!(place(&mut columns, &[("id ", "2")]), ["2"]);
        assert_eq!(columns.names(), ["id"]);
    }

    #[test]
    fn a_repeated_key_loses_nothing() {
        let mut columns = Columns::default();
        assert_eq!(
            place(&mut columns, &[("id", "1"), ("id", "2")]),
            ["2", "id: 1"]
        );
        assert_eq!(place(&mut columns, &[("id", "3"), ("id", "3")]), ["3"]);
    }

    #[test]
    fn empty_keys_get_a_free_name() {
        let mut columns = Columns::default();
        place(&mut columns, &[("column_2", "a"), ("", "b"), ("", "b")]);
        place(&mut columns, &[("column_2_2", "c")]);
        assert_eq!(columns.names(), ["column_2", "column_2_2", "column_2_2_2"]);
        assert_eq!(columns.renamed.len(), 2);
    }

    #[test]
    fn too_many_keys_become_extra_values() {
        let mut columns = Columns::default();
        for number in 0..MAX_COLUMNS {
            columns.place(vec![(format!("user_{number}").into(), "1".into())]);
        }
        let values = place(&mut columns, &[("one_more", "5")]);
        assert_eq!(columns.names().len(), MAX_COLUMNS);
        assert_eq!(values.last().unwrap(), "one_more: 5");
    }
}
