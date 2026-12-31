use super::sheet::SheetRow;
use crate::reader::file::csv::header_check::votes;
use crate::reader::file::csv::sample::SampleRow;

/// Where the table is in the sheet.
#[derive(Debug, PartialEq)]
pub struct Table {
    /// How many rows stand above it, such as titles.
    pub above: usize,
    /// The first column, because a table can also start in column B.
    pub first_column: usize,
    /// How many columns it has.
    pub width: usize,
    pub has_header: bool,
}

/// Finds the table from the first rows of a sheet.
pub fn find_table(
    rows: &[SheetRow],
    find_titles: bool,
    has_header: Option<bool>,
    null_values: &[String],
) -> Table {
    let above = if find_titles {
        titles_above(rows, null_values)
    } else {
        0
    };
    let rows = &rows[above..];

    let is_filled =
        |row: &SheetRow, column: usize| row.cells.get(column).is_some_and(|c| filled(c));
    let columns = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
    let first_column = (0..columns)
        .find(|column| rows.iter().any(|row| is_filled(row, *column)))
        .unwrap_or(0);

    // A single value far to the right is not a column of its own.
    let used = |column: &usize| {
        let count = rows.iter().filter(|row| is_filled(row, *column)).count();
        is_filled(&rows[0], *column) || count > 1
    };
    let last = (first_column..columns).rev().find(used);
    let width = last.map_or(0, |last| last + 1 - first_column);

    let has_header = has_header.unwrap_or_else(|| {
        let (strong, weak) = votes(&samples(rows), null_values);
        if strong != 0 { strong > 0 } else { weak >= 0 }
    });
    Table {
        above,
        first_column,
        width,
        has_header: has_header && !rows.is_empty(),
    }
}

/// Counts the rows above the table that are clearly not a part of it.
fn titles_above(rows: &[SheetRow], null_values: &[String]) -> usize {
    let count = |row: &SheetRow| row.cells.iter().filter(|cell| filled(cell)).count();
    // The titles themselves do not say how wide the table is.
    let single = rows.iter().take_while(|row| count(row) == 1).count();
    let below = if single * 2 < rows.len() { single } else { 0 };
    let mut counts: Vec<usize> = rows[below..].iter().map(count).collect();
    counts.sort_unstable();
    let typical = counts.get(counts.len() / 2).copied().unwrap_or(0);
    if typical < 2 {
        return 0; // one column: a title looks like any other value
    }

    // A title has one value, or two in a table with many columns. A row that
    // starts with a number is more likely data.
    let is_title = |row: &&SheetRow| {
        let first = row.cells.iter().find(|cell| filled(cell));
        let is_text = first.is_some_and(|cell| cell.contains(char::is_alphabetic));
        is_text && (count(row) == 1 || (count(row) == 2 && typical > 3))
    };
    let mut above = rows.iter().take_while(is_title).count();
    if above == rows.len() {
        return 0;
    }

    // "Date | 2026-01-05" above "id | name | city"
    let clear = |start: usize| votes(&samples(&rows[start..]), null_values).0 > 0;
    while above + 2 < rows.len()
        && count(&rows[above]) < count(&rows[above + 1])
        && !clear(above)
        && clear(above + 1)
    {
        above += 1;
    }
    above
}

fn filled(cell: &str) -> bool {
    !cell.trim().is_empty()
}

fn samples(rows: &[SheetRow]) -> Vec<SampleRow> {
    let sample = |(line, row): (usize, &SheetRow)| SampleRow {
        line,
        lines: 1,
        closed: true,
        values: row.cells.clone(),
    };
    rows.iter().enumerate().map(sample).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(rows: &[&[&str]]) -> Table {
        let rows: Vec<SheetRow> = rows
            .iter()
            .enumerate()
            .map(|(index, cells)| SheetRow {
                line: index + 1,
                cells: cells.iter().map(|cell| cell.to_string()).collect(),
            })
            .collect();
        find_table(&rows, true, None, &[])
    }

    fn table(above: usize, first_column: usize, width: usize, has_header: bool) -> Table {
        Table {
            above,
            first_column,
            width,
            has_header,
        }
    }

    #[test]
    fn finds_a_simple_table() {
        let rows: [&[&str]; 3] = [&["id", "name"], &["1", "ali"], &["2", "sara"]];
        assert_eq!(find(&rows), table(0, 0, 2, true));
        assert_eq!(find(&rows[1..]), table(0, 0, 2, false));
        assert_eq!(find(&[]), table(0, 0, 0, false));
    }

    #[test]
    fn finds_a_table_below_titles_and_beside_empty_columns() {
        let rows: [&[&str]; 6] = [
            &["Sales report"],
            &["Date", "2026-01-05"],
            &["", "id", "name", "city"],
            &["", "1", "ali", "Kabul"],
            &["", "2", "sara"],
            &["", "3", "omar", "Herat"],
        ];
        assert_eq!(find(&rows), table(2, 1, 3, true));
    }

    #[test]
    fn finds_a_small_table_with_empty_cells_below_titles() {
        let rows: [&[&str]; 7] = [
            &["My list"],
            &["made by ali"],
            &["id", "name"],
            &["1"],
            &["2", "sara"],
            &["3"],
            &["4", "omar"],
        ];
        assert_eq!(find(&rows), table(2, 0, 2, true));
    }

    #[test]
    fn a_far_value_is_not_a_column() {
        let mut far = vec!["2", "sara"];
        far.resize(50, "");
        far.push("note");
        let rows: [&[&str]; 4] = [&["id", "name"], &["1", "ali"], &far, &["3", "omar"]];
        assert_eq!(find(&rows), table(0, 0, 2, true));
    }

    #[test]
    fn an_empty_first_row_of_data_is_not_a_title() {
        let rows: [&[&str]; 3] = [&["1"], &["2", "sara", "x"], &["3", "omar", "y"]];
        assert_eq!(find(&rows).above, 0);
    }
}
