use super::spliter::Spliter;
use crate::primitives::Dialect;

/// One row from the start of the file, used to guess the dialect.
pub struct SampleRow {
    pub line: usize,  // index of its first line
    pub lines: usize, // how many lines it uses
    pub closed: bool, // false when a quote was never closed
    pub values: Vec<String>,
}

/// Splits lines into rows. A quoted value can hold line breaks, so a row can
/// use several lines.
pub fn split_rows(lines: &[&str], dialect: &Dialect) -> Vec<SampleRow> {
    let mut rows = Vec::new();
    let mut line = 0;

    while line < lines.len() {
        let mut spliter = Spliter::new(dialect);
        spliter.feed(lines[line]);
        let mut end = line + 1;
        while spliter.in_quotes() && end < lines.len() {
            spliter.feed("\n");
            spliter.feed(lines[end]);
            end += 1;
        }

        // The quote is only text, so the lines below are rows of their own.
        let closed = !spliter.in_quotes() && !spliter.broken_quotes;
        if !closed {
            spliter = Spliter::new(dialect);
            spliter.feed(lines[line]);
            end = line + 1;
        }

        rows.push(SampleRow {
            line,
            lines: end - line,
            closed,
            values: spliter.finish(),
        });
        line = end;
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_lines_of_one_row() {
        let lines = ["id,note", r#"1,"a"#, "", r#"b",x"#, "2,c"];
        let rows = split_rows(&lines, &Dialect::default());

        let starts: Vec<usize> = rows.iter().map(|row| row.line).collect();
        assert_eq!(starts, [0, 1, 4]);
        assert_eq!(rows[1].lines, 3);
        assert_eq!(rows[1].values, ["1", "a\n\nb", "x"]);
    }

    #[test]
    fn unclosed_quotes_do_not_join_lines() {
        let rows = split_rows(&[r#"1,"ali"#, "2,sara", "3,omar"], &Dialect::default());
        assert_eq!(rows.len(), 3);
        assert!(!rows[0].closed && rows[1].closed);
    }
}
