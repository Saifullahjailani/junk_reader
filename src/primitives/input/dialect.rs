#[derive(Debug, Clone, PartialEq)]
pub struct Dialect {
    pub delimiter: String,
    pub quote: Option<char>,
    pub escape: Option<char>,
    pub has_header: bool,
}

impl Default for Dialect {
    fn default() -> Self {
        Self {
            delimiter: ",".to_string(),
            quote: Some('"'),
            escape: None,
            has_header: true,
        }
    }
}
