use crate::primitives::DataType;

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub original_name: String,
    pub data_type: DataType,
    pub remote_types: Vec<String>,
    pub nullable: bool,
    pub primary_key: bool,
}
