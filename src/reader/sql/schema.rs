use super::change::Place;
use super::statement::Name;

/// A table with its columns, from CREATE TABLE and ALTER TABLE.
#[derive(Debug, Clone, PartialEq)]
pub struct Schema {
    pub table: Name,
    /// All columns that the user gets. A dropped column stays here.
    pub columns: Vec<String>,
    /// The columns that exist now, in the order of the database: the name in
    /// the next statements, and the column that the user gets.
    pub now: Vec<(String, String)>,
    /// `now` is not the same as `columns` any more.
    pub changed: bool,
    /// The bracket after the columns was not found.
    pub broken: bool,
    /// CREATE TABLE IF NOT EXISTS
    pub if_missing: bool,
}

fn same(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

/// A name that no other column has.
pub fn free_name(name: &str, taken: &[String]) -> String {
    let mut free = name.to_string();
    let mut number = 2;
    while taken.iter().any(|other| same(other, &free)) {
        free = format!("{name}_{number}");
        number += 1;
    }
    free
}

impl Schema {
    pub fn new(table: Name, columns: Vec<String>, broken: bool, if_missing: bool) -> Self {
        Self {
            table,
            now: columns.iter().map(|c| (c.clone(), c.clone())).collect(),
            columns,
            changed: false,
            broken,
            if_missing,
        }
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.now.iter().position(|(now, _)| same(now, name))
    }

    /// The column that a statement means with this name.
    pub fn column(&self, name: &str) -> Option<&str> {
        self.find(name).map(|index| self.now[index].1.as_str())
    }

    fn index_of(&self, place: Option<&Place>) -> usize {
        match place {
            Some(Place::First) => 0,
            Some(Place::After(name)) => self.find(name).map_or(self.now.len(), |i| i + 1),
            None => self.now.len(),
        }
    }

    /// Adds a column. A dropped column with the same name is used again.
    pub fn add(&mut self, name: &str, place: Option<&Place>) {
        if self.find(name).is_some() {
            return;
        }
        let index = self.index_of(place);
        let old = self.columns.iter().find(|column| same(column, name));
        let column = old.map_or(name, String::as_str).to_string();
        if old.is_none() {
            // Next to the same column as in the database.
            let next = self.now.get(index).map(|(_, column)| column);
            let next = next.and_then(|next| self.columns.iter().position(|c| c == next));
            let at = next.unwrap_or(self.columns.len());
            self.columns.insert(at, column.clone());
        }
        self.now.insert(index, (name.to_string(), column));
        self.changed = true;
    }

    /// Gives the old and the new name of the column that the user gets.
    /// `taken` are the names that the new one cannot have.
    pub fn rename(&mut self, from: &str, to: &str, taken: &[String]) -> Option<(String, String)> {
        let index = self.find(from)?;
        let old = self.now[index].1.clone();
        let is_other = |name: &&String| **name != old;
        let taken: Vec<String> = self
            .columns
            .iter()
            .chain(taken)
            .filter(is_other)
            .cloned()
            .collect();
        let new = free_name(to, &taken);

        for column in self.columns.iter_mut().filter(|column| **column == old) {
            column.clone_from(&new);
        }
        self.now[index] = (to.to_string(), new.clone());
        self.changed = true;
        Some((old, new))
    }

    pub fn move_column(&mut self, name: &str, place: &Place) {
        if let Some(index) = self.find(name) {
            let column = self.now.remove(index);
            let index = self.index_of(Some(place));
            self.now.insert(index, column);
            self.changed = true;
        }
    }

    /// The next rows do not have this column, but its values stay.
    pub fn forget(&mut self, name: &str) {
        if let Some(index) = self.find(name) {
            self.now.remove(index);
            self.changed = true;
        }
    }
}
