use super::header_check::votes;
use super::sample::{SampleRow, split_rows};
use crate::primitives::Dialect;

/// Excel can write the delimiter on the first line, like `sep=;`.
pub fn named_delimiter(line: &str) -> Option<&str> {
    let name = line.get(..4)?;
    let delimiter = &line[4..];
    let is_named = name.eq_ignore_ascii_case("sep=") && (1..=3).contains(&delimiter.len());
    is_named.then_some(delimiter)
}

/// Counts the title and comment lines above the table.
/// When it is not clear, nothing is skipped.
pub fn find(lines: &[&str], dialect: &Dialect, null_values: &[String]) -> usize {
    let rows = split_rows(lines, dialect);
    let is_comment = |row: usize| lines[rows[row].line].trim_start().starts_with('#');
    let has_clear_header = |start: usize| votes(&rows[start..], null_values).0 > 0;

    let mut start = match first_full_row(&rows) {
        Some(start) => start,
        None => {
            let above = comments_above_one_column(lines);
            rows.iter().take_while(|row| row.line < above).count()
        }
    };

    // In "ali, omar" the comma can be normal text under a header like "name".
    if start > 0
        && is_text(&lines[rows[start].line..], &dialect.delimiter)
        && !has_clear_header(start)
    {
        return 0;
    }

    // The line above can be a real row or header with a value too few or too many.
    while start > 0 && !is_comment(start - 1) {
        let above = &rows[start - 1].values;
        let is_row = filled(above) > 0 && (above.len() > 1 || is_number(&above[0]));
        if !is_row || has_clear_header(start) {
            break;
        }
        start -= 1;
    }

    // A comment can have as many values as the table by accident.
    while start + 1 < rows.len() && is_comment(start) && has_clear_header(start + 1) {
        start += 1;
    }

    start = skip_padded_titles(&rows, start);

    // A line with an open quote is probably not a title.
    if rows[..start].iter().any(|row| !row.closed) {
        return 0;
    }
    rows[..start].iter().map(|row| row.lines).sum()
}

/// Finds the first row that has as many values as most rows in the table.
fn first_full_row(rows: &[SampleRow]) -> Option<usize> {
    let rows: Vec<&Vec<String>> = rows.iter().map(|row| &row.values).collect();
    let used: Vec<&&Vec<String>> = rows.iter().filter(|row| filled(row) > 0).collect();
    let count = |width: usize| used.iter().filter(|row| row.len() == width).count();

    let width = used
        .iter()
        .map(|row| row.len())
        .filter(|width| *width > 1)
        .max_by_key(|width| count(*width))?;
    let start = rows
        .iter()
        .position(|row| row.len() == width && filled(row) > 0)?;

    let below: Vec<&&Vec<String>> = rows[start..].iter().filter(|r| filled(r) > 0).collect();
    let same = below.iter().filter(|row| row.len() == width).count();
    let is_table = same >= 2 && same * 4 >= below.len() * 3;
    // Rows like "1," only have a delimiter too many.
    let has_columns = below.iter().any(|row| filled(row) > 1);

    (is_table && has_columns).then_some(start)
}

/// Without columns to compare, only lines like "# made by ali" are skipped.
fn comments_above_one_column(lines: &[&str]) -> usize {
    let is_above = |line: &&&str| line.starts_with("# ") || line.trim().is_empty();
    let above = lines.iter().take_while(is_above).count();
    if above == lines.len() {
        return 0; // there is nothing below
    }
    lines[..above]
        .iter()
        .rposition(|line| line.starts_with('#'))
        .map_or(0, |last| last + 1)
}

/// Spreadsheets fill title lines with delimiters: `Sales report,,,`
fn skip_padded_titles(rows: &[SampleRow], start: usize) -> usize {
    let rows: Vec<&Vec<String>> = rows.iter().map(|row| &row.values).collect();
    let Some(first) = rows.get(start) else {
        return start;
    };
    let is_title = |row: &&&Vec<String>| match filled(row) {
        0 => true,
        1 => row.len() >= 3 && !row.iter().any(|value| is_number(value)),
        _ => false,
    };

    let titles = rows[start..].iter().take_while(is_title).count();
    match rows.get(start + titles) {
        // The header must have a name for every column.
        Some(header) if header.len() == first.len() && filled(header) == header.len() => {
            start + titles
        }
        _ => start,
    }
}

/// True when a space follows every delimiter, like in a sentence.
pub fn is_text(lines: &[&str], delimiter: &str) -> bool {
    !delimiter.is_empty()
        && lines.iter().any(|line| line.contains(delimiter))
        && lines
            .iter()
            .flat_map(|line| line.split(delimiter).skip(1))
            .all(|after| after.starts_with(' '))
}

fn filled(row: &[String]) -> usize {
    row.iter().filter(|value| !value.trim().is_empty()).count()
}

fn is_number(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_digit()) && !text.contains(char::is_alphabetic)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(lines: &[&str]) -> usize {
        find(lines, &Dialect::default(), &[])
    }

    #[test]
    fn reads_the_named_delimiter() {
        assert_eq!(named_delimiter("sep=;"), Some(";"));
        assert_eq!(named_delimiter("SEP=\t"), Some("\t"));
        assert_eq!(named_delimiter("sep="), None);
        assert_eq!(named_delimiter("sep=ali,name"), None);
        assert_eq!(named_delimiter("é"), None);
    }

    #[test]
    fn skips_titles() {
        assert_eq!(start(&["Sales report", "id,name", "1,ali"]), 1);
        assert_eq!(start(&["Sales report", "id, name", "1, ali"]), 1);
        assert_eq!(start(&["Sales", "2026", "", "id,name", "1,ali"]), 3);
        assert_eq!(start(&["Sales, May, 2026", "id,name", "1,ali", "2,b"]), 1);
        assert_eq!(start(&["Sales,,", ",,", "id,name,city", "1,ali,x"]), 2);
        assert_eq!(start(&["Sales report", "1,ali", "2,sara"]), 1);
    }

    #[test]
    fn skips_comments() {
        assert_eq!(start(&["# by ali", "# May", "id,name", "1,ali"]), 2);
        assert_eq!(start(&["# by ali, omar", "id,name", "1,ali", "2,b"]), 1);
        assert_eq!(start(&["# by ali", "name", "omar"]), 1);
    }

    #[test]
    fn keeps_normal_files() {
        assert_eq!(start(&[]), 0);
        assert_eq!(start(&["id,name"]), 0);
        assert_eq!(start(&["id,name", "1,ali", "2,sara"]), 0);
        assert_eq!(start(&["name", "ali", "sara"]), 0);
        assert_eq!(start(&["name", "ali, omar", "sara, zoe"]), 0);
        assert_eq!(start(&["#id,name", "1,ali", "2,sara"]), 0);
        assert_eq!(start(&["# only", "# comments"]), 0);
    }

    #[test]
    fn keeps_headers_with_too_few_or_too_many_names() {
        assert_eq!(start(&["id,name", "1,ali,x", "2,sara,y"]), 0);
        assert_eq!(start(&["id,name,city", "1,ali", "2,sara"]), 0);
        assert_eq!(start(&["id", "1,", "2,"]), 0);
    }

    #[test]
    fn keeps_short_rows_at_the_top() {
        assert_eq!(start(&["1", "2,ali", "3,sara"]), 0);
        assert_eq!(start(&["1,a", "2,b", "3,c,x", "4,d,y", "5,e,z"]), 0);
        assert_eq!(start(&["1,,", "2,ali,x", "3,sara,y"]), 0);
        assert_eq!(start(&["id", "1", "2,x", "3", "4,y"]), 0);
    }

    #[test]
    fn keeps_values_on_many_lines() {
        assert_eq!(start(&["\"id", "number\",name", "1,ali", "2,sara"]), 0);
    }
}
