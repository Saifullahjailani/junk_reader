use std::collections::VecDeque;
use std::path::PathBuf;

use pyo3::exceptions::{PyConnectionError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyType};

use crate::pipeline::{self, RowStream};
use crate::primitives::{CleanRow, Issue, ReadOptions, Source};
use crate::reader::ReadError;
use crate::reader::file::inner_path;
use crate::reader::remote::{self, Batch, RemoteSource, RemoteTable};
use crate::writer::{ChunkWriter, WriteError};

impl From<ReadError> for PyErr {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Io(error) => error.into(),
            ReadError::Connection(_) => PyConnectionError::new_err(error.to_string()),
            error => PyValueError::new_err(error.to_string()),
        }
    }
}

impl From<WriteError> for PyErr {
    fn from(error: WriteError) -> Self {
        match error {
            WriteError::Read(error) => error.into(),
            WriteError::Io(error) => error.into(),
            WriteError::Vortex(_) => PyValueError::new_err(error.to_string()),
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
    sheet: Option<String>,
    table: Option<String>,
    max_unpacked_bytes: Option<u64>,
) -> Source {
    Source {
        table: inner_path(&path)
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
            sheet,
            table,
            max_unpacked_bytes,
            ..Default::default()
        },
    }
}

/// Finds a dataclass from models.py. Python is only asked the first time.
fn model<'py>(
    py: Python<'py>,
    class: &'static PyOnceLock<Py<PyType>>,
    name: &str,
) -> PyResult<&'py Bound<'py, PyType>> {
    class.import(py, "junk_reader.models", name)
}

fn make_settings<'py>(
    py: Python<'py>,
    settings: &[(&'static str, String)],
) -> PyResult<Bound<'py, PyAny>> {
    static CLASS: PyOnceLock<Py<PyType>> = PyOnceLock::new();

    let values = PyDict::new(py);
    for (name, value) in settings {
        match *name {
            "has_header" => values.set_item(name, value == "true")?,
            _ if value.is_empty() => {} // stays None
            _ => values.set_item(name, value)?,
        }
    }
    model(py, &CLASS, "Settings")?.call((), Some(&values))
}

/// Empties the list, but keeps its memory for the next issues. Some systems do
/// not reuse the memory of large lists, so new ones would add up.
fn make_issues<'py>(py: Python<'py>, issues: &mut Vec<Issue>) -> PyResult<Vec<Bound<'py, PyAny>>> {
    static CLASS: PyOnceLock<Py<PyType>> = PyOnceLock::new();
    let class = model(py, &CLASS, "Issue")?;

    let mut items = Vec::with_capacity(issues.len());
    for issue in issues.drain(..) {
        let issue_type = format!("{:?}", issue.issue_type);
        items.push(class.call1((
            issue_type,
            issue.ptr.line,
            issue.fix,
            issue.before,
            &*issue.ptr.table,
        ))?);
    }
    Ok(items)
}

/// Values that did not fit in the columns of a row.
struct Extra {
    row: usize, // position in the returned rows, starting at 0
    line: usize,
    values: Vec<String>,
}

/// Empties the list and keeps its memory, like `make_issues`.
fn make_extras<'py>(py: Python<'py>, extras: &mut Vec<Extra>) -> PyResult<Vec<Bound<'py, PyAny>>> {
    static CLASS: PyOnceLock<Py<PyType>> = PyOnceLock::new();
    let class = model(py, &CLASS, "Extra")?;

    let mut items = Vec::with_capacity(extras.len());
    for extra in extras.drain(..) {
        items.push(class.call1((extra.row, extra.line, extra.values))?);
    }
    Ok(items)
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (path, delimiter=None, has_header=None, null_values=Vec::new(), encoding=None, skip_rows=None, max_rows=None, quote=None, comment=None, sheet=None, table=None, max_unpacked_bytes=1_000_000_000))]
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
    sheet: Option<String>,
    table: Option<String>,
    max_unpacked_bytes: Option<u64>,
) -> PyResult<Bound<'_, PyAny>> {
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
        sheet,
        table,
        max_unpacked_bytes,
    );
    let (found, mut report) = py.detach(|| pipeline::read(&source))?;

    static TABLE: PyOnceLock<Py<PyType>> = PyOnceLock::new();
    let class = model(py, &TABLE, "Table")?;
    let mut tables = Vec::new();
    for table in found {
        let columns: Vec<String> = table.columns.into_iter().map(|c| c.name).collect();
        let mut rows = Vec::with_capacity(table.rows.len());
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
        tables.push(class.call1((table.name, columns, rows, make_extras(py, &mut extras)?))?);
    }

    static CLASS: PyOnceLock<Py<PyType>> = PyOnceLock::new();
    model(py, &CLASS, "ReadResult")?.call1((
        tables,
        make_settings(py, &report.settings)?,
        make_issues(py, &mut report.issues)?,
    ))
}

#[pyclass]
pub struct RowReader {
    stream: RowStream,
    batch_size: usize,
    /// The table of the last batch.
    current: usize,
    rows_returned: Vec<usize>, // in every table
    /// The first row of the next table, which starts the next batch.
    next_row: Option<(usize, CleanRow)>,
    extras: Vec<Extra>,
}

#[pymethods]
impl RowReader {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (path, delimiter=None, has_header=None, null_values=Vec::new(), batch_size=10_000, encoding=None, skip_rows=None, max_rows=None, quote=None, comment=None, sheet=None, table=None, max_unpacked_bytes=1_000_000_000))]
    fn new(
        py: Python<'_>,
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
        sheet: Option<String>,
        table: Option<String>,
        max_unpacked_bytes: Option<u64>,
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
            sheet,
            table,
            max_unpacked_bytes,
        );

        Ok(Self {
            stream: py.detach(|| RowStream::open(&source))?,
            batch_size,
            current: 0,
            rows_returned: Vec::new(),
            next_row: None,

            extras: Vec::new(),
        })
    }

    /// The name of the table that the last batch belongs to.
    #[getter]
    fn table(&self) -> &str {
        self.stream.table_name(self.current)
    }

    #[getter]
    fn columns(&self) -> Vec<String> {
        self.stream
            .columns(self.current)
            .into_iter()
            .map(|column| column.name)
            .collect()
    }

    /// How the file is being read, such as its encoding and delimiter.
    #[getter]
    fn settings<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        make_settings(py, &self.stream.report.settings)
    }

    /// Returns the issues found since the last call.
    fn take_issues<'py>(&mut self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyAny>>> {
        make_issues(py, &mut self.stream.report.issues)
    }

    /// Returns the extra values found since the last call.
    fn take_extra<'py>(&mut self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyAny>>> {
        make_extras(py, &mut self.extras)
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
        let mut batch: Vec<Vec<Option<String>>> = Vec::new();

        while batch.len() < self.batch_size {
            let (table, row) = match self.next_row.take() {
                Some(next) => next,
                None => match self.stream.next() {
                    Some(row) => (self.stream.table(), row?),
                    None => break,
                },
            };

            // Every batch has rows of only one table.
            if table != self.current {
                if !batch.is_empty() {
                    self.next_row = Some((table, row));
                    break;
                }
                self.current = table;
            }
            if self.rows_returned.len() <= table {
                self.rows_returned.resize(table + 1, 0);
            }
            if let Some(values) = row.extra {
                self.extras.push(Extra {
                    row: self.rows_returned[table],
                    line: row.ptr.line,
                    values,
                });
            }
            self.rows_returned[table] += 1;
            batch.push(row.values);
        }

        // Columns can be found in the middle of a batch.
        for values in &mut batch {
            values.resize(self.stream.width(self.current), None);
        }

        Ok(batch)
    }

    /// Looks for another row, which stays for the next batch.
    fn has_more(&mut self) -> Result<bool, ReadError> {
        if self.next_row.is_none()
            && let Some(row) = self.stream.next()
        {
            self.next_row = Some((self.stream.table(), row?));
        }
        Ok(self.next_row.is_some())
    }

    /// Saves rows until there is a new file, and returns false at the end. The
    /// issues are the ones from the rows that were read.
    fn write_chunk(
        &mut self,
        writer: &mut ChunkWriter,
        issues: &mut Vec<Issue>,
    ) -> Result<bool, WriteError> {
        let result = self.write_batch(writer);
        issues.append(&mut self.stream.report.issues);
        if !matches!(result, Ok(true)) || !writer.has_written() {
            return result;
        }
        // Issues after the last row belong to the last file, so the end must be
        // found now. Other issues stay for the next file.
        let result = match self.has_more() {
            Ok(true) => return Ok(true),
            Ok(false) => self.write_batch(writer),
            Err(error) => writer.finish().and(Err(error.into())),
        };
        issues.append(&mut self.stream.report.issues);
        result
    }

    /// Saves the next rows, and returns false at the end.
    fn write_batch(&mut self, writer: &mut ChunkWriter) -> Result<bool, WriteError> {
        let batch = match self.next_batch() {
            Ok(batch) => batch,
            Err(error) => {
                writer.finish()?; // the rows before the error are good
                return Err(error.into());
            }
        };
        if !batch.is_empty() {
            writer.add(self.current, self.table(), self.columns(), batch)?;
            return Ok(true);
        }

        for table in 0..self.stream.table_count() {
            if self.rows_returned.get(table).is_none_or(|rows| *rows == 0) {
                let columns = self.stream.columns(table);
                let columns = columns.into_iter().map(|column| column.name).collect();
                writer.add(table, self.stream.table_name(table), columns, Vec::new())?;
            }
        }
        writer.finish()?;
        Ok(false)
    }
}

/// Reads one table from a server, in batches.
#[pyclass]
pub struct RemoteReader {
    reader: Box<dyn RemoteTable>,
    batch_size: usize,
    table: String,
    has_returned_rows: bool,
}

#[pymethods]
impl RemoteReader {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (url, table, *, batch_size=10_000, user=None, password=None, ssl=None, ssl_ca=None))]
    fn new(
        py: Python<'_>,
        url: String,
        table: String,
        batch_size: usize,
        user: Option<String>,
        password: Option<String>,
        ssl: Option<bool>,
        ssl_ca: Option<PathBuf>,
    ) -> PyResult<Self> {
        if batch_size == 0 {
            return Err(PyValueError::new_err("batch_size must be at least 1"));
        }
        let source = RemoteSource {
            url,
            table,
            user,
            password,
            ssl,
            ssl_ca,
        };
        Ok(Self {
            reader: py.detach(|| remote::open(&source))?,
            batch_size,
            table: source.table,
            has_returned_rows: false,
        })
    }

    #[getter]
    fn table(&self) -> &str {
        &self.table
    }

    #[getter]
    fn columns(&self) -> Vec<String> {
        self.reader.columns().to_vec()
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&mut self, py: Python<'_>) -> PyResult<Option<Vec<Vec<Option<String>>>>> {
        let batch = py.detach(|| self.next_batch())?;
        Ok(Some(batch).filter(|batch| !batch.is_empty()))
    }
}

impl RemoteReader {
    fn next_batch(&mut self) -> Result<Batch, ReadError> {
        let batch = self.reader.next_batch(self.batch_size)?;
        self.has_returned_rows |= !batch.is_empty();
        Ok(batch)
    }

    /// Saves the next rows, and returns false at the end.
    fn write_batch(&mut self, writer: &mut ChunkWriter) -> Result<bool, WriteError> {
        let batch = match self.next_batch() {
            Ok(batch) => batch,
            Err(error) => {
                writer.finish()?;
                return Err(error.into());
            }
        };
        let is_end = batch.is_empty();
        if !is_end || !self.has_returned_rows {
            writer.add(0, &self.table, self.columns(), batch)?;
        }
        if is_end {
            writer.finish()?;
        }
        Ok(!is_end)
    }
}

#[derive(FromPyObject)]
pub enum SharedReader {
    File(Py<RowReader>),
    Remote(Py<RemoteReader>),
}

/// Saves every batch of a reader as a Vortex file. The files are written one at
/// a time, when Python asks for the next one.
#[pyfunction]
pub fn write(py: Python<'_>, reader: SharedReader, folder: PathBuf) -> PyResult<WriteStream> {
    let chunk_rows = match &reader {
        SharedReader::File(reader) => reader.try_borrow(py)?.batch_size,
        SharedReader::Remote(reader) => reader.try_borrow(py)?.batch_size,
    };
    Ok(WriteStream {
        reader,
        writer: ChunkWriter::new(folder, chunk_rows)?,
        ready: VecDeque::new(),
        issues: Vec::new(),
        error: None,
        finished: false,
    })
}

/// What `write` returns.
#[pyclass]
pub struct WriteStream {
    reader: SharedReader,
    writer: ChunkWriter,
    /// Files that are written, but not returned yet.
    ready: VecDeque<(PathBuf, Vec<Issue>)>,
    /// Issues that were found since the last file.
    issues: Vec<Issue>,
    /// Is raised after the files that are ready.
    error: Option<WriteError>,
    finished: bool,
}

#[pymethods]
impl WriteStream {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        while self.ready.is_empty() && !self.finished {
            self.write_next(py)?;
            py.check_signals()?; // Ctrl+C, or a time limit of Celery
        }

        if let Some((path, mut issues)) = self.ready.pop_front() {
            static CLASS: PyOnceLock<Py<PyType>> = PyOnceLock::new();
            let chunk = model(py, &CLASS, "Chunk")?;
            let chunk = chunk.call1((path, make_issues(py, &mut issues)?))?;
            if self.issues.is_empty() {
                self.issues = issues; // its memory is used again
            }
            return Ok(Some(chunk));
        }
        match self.error.take() {
            Some(error) => Err(error.into()),
            None => Ok(None),
        }
    }
}

impl WriteStream {
    /// Saves the next rows. Not every call makes a file, because the tables of
    /// a file can take turns.
    fn write_next(&mut self, py: Python<'_>) -> PyResult<()> {
        let writer = &mut self.writer;
        let result = match &self.reader {
            SharedReader::File(reader) => {
                let mut reader = reader.try_borrow_mut(py)?;
                let reader = &mut *reader;
                let issues = &mut self.issues;
                py.detach(|| reader.write_chunk(writer, issues))
            }
            SharedReader::Remote(reader) => {
                let mut reader = reader.try_borrow_mut(py)?;
                let reader = &mut *reader;
                py.detach(|| reader.write_batch(writer))
            }
        };

        for path in self.writer.take_written() {
            let issues = std::mem::take(&mut self.issues);
            self.ready.push_back((path, issues));
        }
        match result {
            Ok(more) => self.finished = !more,
            Err(error) => {
                self.finished = true;
                self.error = Some(error);
            }
        }
        // Without a file to return them with, the issues go back to the reader.
        if self.finished
            && let SharedReader::File(reader) = &self.reader
        {
            let mut reader = reader.try_borrow_mut(py)?;
            reader.stream.report.issues.append(&mut self.issues);
        }
        Ok(())
    }
}
