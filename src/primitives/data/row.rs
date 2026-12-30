use crate::primitives::Pointer;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub ptr: Pointer,
    pub values: Vec<Option<String>>,
    pub extra: Vec<String>,
    pub sha256_digest: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CleanRow {
    pub ptr: Pointer,
    pub values: Vec<Option<String>>,
    pub extra: Option<Vec<String>>,
}

impl Row {
    pub fn new(ptr: Pointer) -> Self {
        Self {
            ptr,
            ..Default::default() // Automatically fills empty Vecs and String
        }
    }

    pub fn add_value(&mut self, value: Option<impl Into<String>>) {
        self.values.push(value.map(Into::into));
    }

    pub fn add_extra(&mut self, extra: impl Into<String>) {
        self.extra.push(extra.into());
    }

    pub fn set_digest(&mut self) {
        let mut hasher = Sha256::new();

        hasher.update((self.values.len() as u64).to_le_bytes());
        for value in &self.values {
            match value {
                None => hasher.update([0]),
                Some(text) => {
                    hasher.update([1]);
                    hasher.update((text.len() as u64).to_le_bytes());
                    hasher.update(text.as_bytes());
                }
            }
        }

        for text in &self.extra {
            hasher.update((text.len() as u64).to_le_bytes());
            hasher.update(text.as_bytes());
        }

        self.sha256_digest = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
    }
}

impl CleanRow {
    pub fn new(ptr: Pointer) -> Self {
        Self {
            ptr,
            ..Default::default()
        }
    }

    pub fn add_value(&mut self, value: Option<impl Into<String>>) {
        self.values.push(value.map(Into::into));
    }

    pub fn add_extra(&mut self, extra: impl Into<String>) {
        self.extra.get_or_insert_with(Vec::new).push(extra.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(line: usize, values: &[Option<&str>]) -> Row {
        let mut row = Row::new(Pointer::new("users", line));
        for value in values {
            row.add_value(*value);
        }
        row.set_digest();
        row
    }

    #[test]
    fn same_values_on_different_lines_match() {
        let a = row(1, &[Some("ab"), Some("c")]);
        let b = row(2, &[Some("ab"), Some("c")]);
        assert_eq!(a.sha256_digest.len(), 64);
        assert_eq!(a.sha256_digest, b.sha256_digest);
    }

    #[test]
    fn different_values_do_not_match() {
        let a = row(1, &[Some("ab"), Some("c")]);
        let b = row(1, &[Some("a"), Some("bc")]);
        assert_ne!(a.sha256_digest, b.sha256_digest);

        let empty = row(1, &[Some("")]);
        let missing = row(1, &[None]);
        assert_ne!(empty.sha256_digest, missing.sha256_digest);
    }
}
