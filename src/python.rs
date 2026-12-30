use std::path::PathBuf;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::pipeline::{self, RowStream};
use crate::primitives::{Dialect, Issue, ReadOptions, Source};
use crate::reader::ReadError;

impl From<ReadError> for PyErr {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Io(error) => error.into(),
            error => PyValueError::new_err(error.to_string()),
        }
    }
}

fn make_source(
    path: PathBuf,
    delimiter: String,
    has_header: bool,
    null_values: Vec<String>,
) -> Source {
    Source {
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
    }
}

fn issue_dicts(py: Python<'_>, issues: Vec<Issue>) -> PyResult<Vec<Bound<'_, PyDict>>> {
    let mut items = Vec::new();
    for issue in issues {
        let item = PyDict::new(py);
        item.set_item("type", format!("{:?}", issue.issue_type))?;
        item.set_item("line", issue.ptr.line)?;
        item.set_item("fix", issue.fix)?;
        item.set_item("before", issue.before)?;
        items.push(item);
    }
    Ok(items)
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
    let source = make_source(path, delimiter, has_header, null_values);
    let (table, report) = pipeline::read(&source)?;

    let mut columns = Vec::new();
    for column in table.columns {
        columns.push(column.name);
    }

    let mut rows = Vec::new();
    for row in table.rows {
        rows.push(row.values);
    }

    let result = PyDict::new(py);
    result.set_item("columns", columns)?;
    result.set_item("rows", rows)?;
    result.set_item("issues", issue_dicts(py, report.issues)?)?;
    Ok(result)
}

#[pyclass]
pub struct RowReader {
    stream: RowStream,
    batch_size: usize,
}

#[pymethods]
impl RowReader {
    #[new]
    #[pyo3(signature = (path, delimiter=",".to_string(), has_header=true, null_values=Vec::new(), batch_size=10_000))]
    fn new(
        path: PathBuf,
        delimiter: String,
        has_header: bool,
        null_values: Vec<String>,
        batch_size: usize,
    ) -> PyResult<Self> {
        if batch_size == 0 {
            return Err(PyValueError::new_err("batch_size must be at least 1"));
        }

        let source = make_source(path, delimiter, has_header, null_values);

        Ok(Self {
            stream: RowStream::open(&source)?,
            batch_size,
        })
    }

    #[getter]
    fn columns(&self) -> Vec<String> {
        self.stream
            .columns()
            .into_iter()
            .map(|column| column.name)
            .collect()
    }

    /// Returns the issues found since the last call.
    fn take_issues<'py>(&mut self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        issue_dicts(py, std::mem::take(&mut self.stream.report.issues))
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&mut self) -> PyResult<Option<Vec<Vec<Option<String>>>>> {
        let mut batch = Vec::new();

        while batch.len() < self.batch_size {
            match self.stream.next() {
                Some(row) => batch.push(row?.values),
                None => break,
            }
        }

        if batch.is_empty() {
            Ok(None)
        } else {
            Ok(Some(batch))
        }
    }
}
