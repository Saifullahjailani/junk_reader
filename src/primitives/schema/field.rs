use crate::primitives::DataType;

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub data_type: DataType,
    pub remote_type: String,
    pub nullable: bool,
    pub primary_key: bool,
}

impl Field {
    pub fn new(name: String, data_type: DataType, remote_type: String) -> Self {
        Self {
            name,
            data_type,
            remote_type,
            nullable: true,
            primary_key: false,
        }
    }
}
