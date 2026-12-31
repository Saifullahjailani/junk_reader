use std::fs::File;
use std::io::BufReader;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;

use calamine::{Data, Ods, Reader, SheetType, Sheets, Xls, Xlsb, Xlsx};

use super::cells::cell_text;
use crate::reader::ReadError;

type Workbook = Sheets<BufReader<File>>;

/// How many rows are sent at once, and how many such groups can wait.
const GROUP: usize = 256;
const WAITING: usize = 4;

/// One row that is not blank. Empty cells at the end are left out.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetRow {
    pub line: usize, // the row number in Excel
    pub cells: Vec<String>,
}

enum Message {
    Sheet(String),
    Rows(Vec<SheetRow>),
    Failed(String),
    /// The end of one sheet.
    End,
}

/// The rows of all sheets. calamine must keep the file open and borrowed while
/// it reads, so that happens in another thread, which waits when nobody reads.
pub struct SheetRows {
    receiver: Mutex<Receiver<Message>>,
    rows: std::vec::IntoIter<SheetRow>,
    done: bool,                 // with this sheet
    next_sheet: Option<String>, // already received
    /// How many sheets were not started yet.
    pub sheets_left: usize,
}

/// Tries every kind of Excel file, because the extension can be wrong.
pub fn open_workbook(file: File) -> Result<Workbook, ReadError> {
    let input = || file.try_clone().map(BufReader::new);

    let error = match Xlsx::new(input()?) {
        Ok(workbook) => return Ok(Sheets::Xlsx(workbook)),
        Err(error) => error, // it also says when there is a password
    };
    if let Ok(workbook) = Xls::new(input()?) {
        return Ok(Sheets::Xls(workbook));
    }
    if let Ok(workbook) = Xlsb::new(input()?) {
        return Ok(Sheets::Xlsb(workbook));
    }
    if let Ok(workbook) = Ods::new(input()?) {
        return Ok(Sheets::Ods(workbook));
    }
    Err(broken(error))
}

fn broken(error: impl ToString) -> ReadError {
    ReadError::Excel(error.to_string())
}

/// The names of all sheets, or only the one that the user asked for.
pub fn sheet_names(workbook: &Workbook, wanted: Option<&str>) -> Result<Vec<String>, ReadError> {
    let sheets = workbook.sheets_metadata().iter();
    let names: Vec<String> = sheets
        .filter(|sheet| sheet.typ == SheetType::WorkSheet)
        .map(|sheet| sheet.name.clone())
        .collect();
    match wanted {
        Some(wanted) if names.iter().any(|name| name == wanted) => Ok(vec![wanted.to_string()]),
        Some(wanted) => Err(ReadError::NoSheet {
            name: wanted.to_string(),
            sheets: names,
        }),
        None if names.is_empty() => Err(broken("it has no sheets")),
        None => Ok(names),
    }
}

/// Gives every row that is not blank to `send`, until it returns false.
fn read_rows(
    workbook: &mut Workbook,
    name: &str,
    mut send: impl FnMut(SheetRow) -> bool,
) -> Result<(), String> {
    // .xlsx files can be read cell by cell, without loading the whole sheet.
    if let Sheets::Xlsx(xlsx) = workbook {
        let mut reader = xlsx
            .worksheet_cells_reader(name)
            .map_err(|error| error.to_string())?;
        let mut row = SheetRow {
            line: 0,
            cells: Vec::new(),
        };

        loop {
            let cell = match reader.next_cell() {
                Ok(Some(cell)) => cell,
                Ok(None) => break,
                Err(error) => {
                    // Keep the cells before the broken place.
                    if !row.cells.is_empty() {
                        send(row);
                    }
                    return Err(error.to_string());
                }
            };
            let text = cell_text(Data::from(cell.get_value().clone()));
            if text.trim().is_empty() {
                continue;
            }

            let (line, column) = cell.get_position();
            let (line, column) = (line as usize + 1, column as usize);
            if line != row.line {
                let next = SheetRow {
                    line,
                    cells: Vec::with_capacity(row.cells.len()),
                };
                let finished = std::mem::replace(&mut row, next);
                if !finished.cells.is_empty() && !send(finished) {
                    return Ok(());
                }
            }
            if row.cells.len() <= column {
                row.cells.resize(column + 1, String::new());
            }
            row.cells[column] = text;
        }
        if !row.cells.is_empty() {
            send(row);
        }
        return Ok(());
    }

    let range = workbook
        .worksheet_range(name)
        .map_err(|error| error.to_string())?;
    let (first_line, first_column) = range.start().unwrap_or_default();
    for (index, values) in range.into_rows().enumerate() {
        let mut cells = vec![String::new(); first_column as usize];
        cells.extend(values.into_iter().map(cell_text));
        while cells.last().is_some_and(|text| text.trim().is_empty()) {
            cells.pop();
        }
        let line = first_line as usize + index + 1;
        if !cells.is_empty() && !send(SheetRow { line, cells }) {
            break;
        }
    }
    Ok(())
}

impl SheetRows {
    pub fn start(mut workbook: Workbook, names: Vec<String>) -> Result<Self, ReadError> {
        let (sender, receiver) = sync_channel(WAITING);
        let sheets_left = names.len();
        thread::Builder::new()
            .name("junk-reader".to_string())
            .spawn(move || {
                for name in names {
                    let start = Message::Sheet(name.clone());
                    if sender.send(start).is_err() || !send_rows(&mut workbook, &name, &sender) {
                        return; // nobody needs the rows any more
                    }
                }
            })?;

        Ok(Self {
            receiver: Mutex::new(receiver),
            rows: Vec::new().into_iter(),
            done: true,
            next_sheet: None,
            sheets_left,
        })
    }

    /// Goes to the next sheet, and gives its name. The sheet before it must be
    /// read to its end.
    pub fn next_sheet(&mut self) -> Option<String> {
        let name = self.next_sheet.take().or_else(|| match self.receive() {
            Some(Message::Sheet(name)) => Some(name),
            _ => None,
        });
        self.sheets_left = match name {
            Some(_) => self.sheets_left.saturating_sub(1),
            None => 0,
        };
        self.done = name.is_none();
        name
    }

    fn receive(&mut self) -> Option<Message> {
        self.receiver.get_mut().ok()?.recv().ok()
    }

    /// Gives the next row, or what went wrong. `None` at the end.
    pub fn next(&mut self) -> Option<Result<SheetRow, String>> {
        loop {
            if let Some(row) = self.rows.next() {
                return Some(Ok(row));
            }
            if self.done {
                return None;
            }

            match self.receive() {
                Some(Message::Rows(rows)) => self.rows = rows.into_iter(),
                Some(Message::End) => self.done = true,
                Some(Message::Sheet(name)) => {
                    self.next_sheet = Some(name);
                    self.done = true;
                }

                Some(Message::Failed(error)) => {
                    self.done = true;
                    return Some(Err(error));
                }
                // The thread crashed without saying that it was finished.
                None => {
                    self.done = true;
                    return Some(Err("reading stopped too early".to_string()));
                }
            }
        }
    }
}

/// Sends the rows of one sheet. False when nobody needs them any more.
fn send_rows(workbook: &mut Workbook, name: &str, sender: &SyncSender<Message>) -> bool {
    let mut group = Vec::with_capacity(GROUP);
    let result = read_rows(workbook, name, |row| {
        group.push(row);
        // Sending fails when nobody needs the rows any more.
        group.len() < GROUP
            || sender
                .send(Message::Rows(std::mem::replace(
                    &mut group,
                    Vec::with_capacity(GROUP),
                )))
                .is_ok()
    });

    let last = match result {
        Ok(()) => Message::End,
        Err(error) => Message::Failed(error),
    };
    sender.send(Message::Rows(group)).is_ok() && sender.send(last).is_ok()
}
