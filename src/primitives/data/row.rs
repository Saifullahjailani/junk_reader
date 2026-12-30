use crate::primitives::Pointer;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub ptr: Pointer,
    pub values: Vec<Option<String>>,
    pub extra: Vec<String>,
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
            ..Default::default() // Automatically fills empty Vecs
        }
    }

    pub fn add_value(&mut self, value: Option<impl Into<String>>) {
        self.values.push(value.map(Into::into));
    }

    pub fn add_extra(&mut self, extra: impl Into<String>) {
        self.extra.push(extra.into());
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
