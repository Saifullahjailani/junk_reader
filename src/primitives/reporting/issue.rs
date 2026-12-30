use crate::primitives::Pointer;

#[derive(Debug, Clone, PartialEq)]
pub enum IssueType {
    BLANK,
    HEADER,
    SHORT,
    LONG,
    QUOTES,
    ENCODING,
    UNREADABLE,
    BROKEN,
    REPEATED,
    SKIPPED,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub issue_type: IssueType,
    pub ptr: Pointer,
    pub fix: String,
    pub before: String,
    pub after: Option<Vec<String>>,
}

impl Issue {
    pub fn new(
        issue_type: IssueType,
        ptr: Pointer,
        fix: impl Into<String>,
        before: impl Into<String>,
    ) -> Self {
        Self {
            issue_type,
            ptr,
            fix: fix.into(),
            before: before.into(),
            after: None,
        }
    }
}
