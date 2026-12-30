use crate::primitives::Issue;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report {
    pub table: String,
    pub settings: Vec<(&'static str, String)>, // how the file was read
    pub rows_clean: usize,
    pub rows_fixed: usize,
    pub rows_skipped: usize,
    pub issues: Vec<Issue>,
}

impl Report {
    pub fn new(table: impl Into<String>) -> Self {
        Self {
            table: table.into(),
            ..Default::default()
        }
    }

    pub fn rows_read(&self) -> usize {
        self.rows_clean + self.rows_fixed + self.rows_skipped
    }

    pub fn add_issue(&mut self, issue: Issue) {
        self.issues.push(issue);
    }
}
