use std::path::PathBuf;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::pipeline::{self, RowStream};
use crate::primitives::{Issue, ReadOptions, Source};
use crate::reader::ReadError;

impl From<ReadError> for PyErr {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Io(error) => error.into(),
            error => PyValueError::new_err(error.to_string()),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn make_source(
    path: PathBuf,
    delimiter: Option<String>,
    has_header: Option<bool>,
    null_values: Vec<String>,
    encoding: Option<String>,
    skip_rows: Option<usize>,
    max_rows: Option<usize>,
    quote: Option<char>,
    comment: Option<String>,
) -> Source {
    Source {
        table: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path,
        options: ReadOptions {
            encoding,
            delimiter,
            has_header,
            null_values,
            skip_rows,
            max_rows,
            quote,
            comment,
            ..Default::default()
        },
    }
}

fn settings_dict<'py>(
    py: Python<'py>,
    settings: &[(&'static str, String)],
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    for (name, value) in settings {
        dict.set_item(name, value)?;
    }
    Ok(dict)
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

/// Values that did not fit in the columns of a row.
struct Extra {
    row: usize, // position in the returned rows, starting at 0
    line: usize,
    values: Vec<String>,
}

fn extra_dicts(py: Python<'_>, extras: Vec<Extra>) -> PyResult<Vec<Bound<'_, PyDict>>> {
    let mut items = Vec::new();
    for extra in extras {
        let item = PyDict::new(py);
        item.set_item("row", extra.row)?;
        item.set_item("line", extra.line)?;
        item.set_item("values", extra.values)?;
        items.push(item);
    }
    Ok(items)
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (path, delimiter=None, has_header=None, null_values=Vec::new(), encoding=None, skip_rows=None, max_rows=None, quote=None, comment=None))]
pub fn read(
    py: Python<'_>,
    path: PathBuf,
    delimiter: Option<String>,
    has_header: Option<bool>,
    null_values: Vec<String>,
    encoding: Option<String>,
    skip_rows: Option<usize>,
    max_rows: Option<usize>,
    quote: Option<char>,
    comment: Option<String>,
) -> PyResult<Bound<'_, PyDict>> {
    let source = make_source(
        path,
        delimiter,
        has_header,
        null_values,
        encoding,
        skip_rows,
        max_rows,
        quote,
        comment,
    );
    let (table, report) = py.detach(|| pipeline::read(&source))?;

    let mut columns = Vec::new();
    for column in table.columns {
        columns.push(column.name);
    }

    let mut rows = Vec::new();
    let mut extras = Vec::new();
    for row in table.rows {
        if let Some(values) = row.extra {
            extras.push(Extra {
                row: rows.len(),
                line: row.ptr.line,
                values,
            });
        }
        rows.push(row.values);
    }

    let result = PyDict::new(py);
    result.set_item("columns", columns)?;
    result.set_item("rows", rows)?;
    result.set_item("extra", extra_dicts(py, extras)?)?;
    result.set_item("settings", settings_dict(py, &report.settings)?)?;
    result.set_item("issues", issue_dicts(py, report.issues)?)?;
    Ok(result)
}

#[pyclass]
pub struct RowReader {
    stream: RowStream,
    batch_size: usize,
    rows_returned: usize,
    extras: Vec<Extra>,
}

#[pymethods]
impl RowReader {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (path, delimiter=None, has_header=None, null_values=Vec::new(), batch_size=10_000, encoding=None, skip_rows=None, max_rows=None, quote=None, comment=None))]
    fn new(
        path: PathBuf,
        delimiter: Option<String>,
        has_header: Option<bool>,
        null_values: Vec<String>,
        batch_size: usize,
        encoding: Option<String>,
        skip_rows: Option<usize>,
        max_rows: Option<usize>,
        quote: Option<char>,
        comment: Option<String>,
    ) -> PyResult<Self> {
        if batch_size == 0 {
            return Err(PyValueError::new_err("batch_size must be at least 1"));
        }

        let source = make_source(
            path,
            delimiter,
            has_header,
            null_values,
            encoding,
            skip_rows,
            max_rows,
            quote,
            comment,
        );

        Ok(Self {
            stream: RowStream::open(&source)?,
            batch_size,
            rows_returned: 0,
            extras: Vec::new(),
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

    /// How the file is being read, such as its encoding and delimiter.
    #[getter]
    fn settings<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        settings_dict(py, &self.stream.report.settings)
    }

    /// Returns the issues found since the last call.
    fn take_issues<'py>(&mut self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        issue_dicts(py, std::mem::take(&mut self.stream.report.issues))
    }

    /// Returns the extra values found since the last call.
    fn take_extra<'py>(&mut self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        extra_dicts(py, std::mem::take(&mut self.extras))
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&mut self, py: Python<'_>) -> PyResult<Option<Vec<Vec<Option<String>>>>> {
        let batch = py.detach(|| self.next_batch())?;

        if batch.is_empty() {
            Ok(None)
        } else {
            Ok(Some(batch))
        }
    }
}

impl RowReader {
    /// Reads the next rows without using Python.
    fn next_batch(&mut self) -> Result<Vec<Vec<Option<String>>>, ReadError> {
        let mut batch = Vec::new();

        while batch.len() < self.batch_size {
            let row = match self.stream.next() {
                Some(row) => row?,
                None => break,
            };

            if let Some(values) = row.extra {
                self.extras.push(Extra {
                    row: self.rows_returned,
                    line: row.ptr.line,
                    values,
                });
            }
            self.rows_returned += 1;
            batch.push(row.values);
        }

        Ok(batch)
    }
}
