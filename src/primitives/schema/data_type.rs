#[derive(Debug, Clone, PartialEq)]
pub enum DataType {
    TEXT,
    INTEGER,
    DECIMAL,
    BOOLEAN,
    DATETIME,
    OBJECT,
    BINARY,
    LIST,
}
