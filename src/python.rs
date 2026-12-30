use std::path::PathBuf;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::pipeline;
use crate::primitives::{Dialect, ReadOptions, Source};
use crate::reader::ReadError;

impl From<ReadError> for PyErr {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Io(error) => error.into(),
            error => PyValueError::new_err(error.to_string()),
        }
    }
}

#[pyfunction]
#[pyo3(signature = (path, delimiter=",".to_string(), has_header=true, null_values=Vec::new()))]
pub fn read(
    py: Python<'_>,
    path: PathBuf,
    delimiter: String,
    has_header: bool,
    null_values: Vec<String>,
) -> PyResult<Bound<'_, PyDict>> {
    let source = Source {
        table: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path,
        options: ReadOptions {
            dialect: Some(Dialect {
                delimiter,
                has_header,
                ..Default::default()
            }),
            null_values,
            ..Default::default()
        },
    };

    let (table, report) = pipeline::read(&source)?;

    let mut columns = Vec::new();
    for column in table.columns {
        columns.push(column.name);
    }

    let mut rows = Vec::new();
    for row in table.rows {
        rows.push(row.values);
    }

    let mut issues = Vec::new();
    for issue in report.issues {
        let item = PyDict::new(py);
        item.set_item("type", format!("{:?}", issue.issue_type))?;
        item.set_item("line", issue.ptr.line)?;
        item.set_item("fix", issue.fix)?;
        item.set_item("before", issue.before)?;
        issues.push(item);
    }
    let result = PyDict::new(py);
    result.set_item("columns", columns)?;
    result.set_item("rows", rows)?;
    result.set_item("issues", issues)?;
    Ok(result)
}
