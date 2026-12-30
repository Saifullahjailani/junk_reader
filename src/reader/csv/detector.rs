use super::header_check::has_header;
use super::spliter::Spliter;
use crate::primitives::{Dialect, ReadOptions};

/// How many lines are used to guess the dialect.
pub const SAMPLE_LINES: usize = 100;

const DELIMITERS: [&str; 5] = [",", ";", "\t", "|", "||"];

/// Guesses every setting that the user did not choose.
pub fn detect(lines: &[&str], options: &ReadOptions) -> Dialect {
    let lines = &without_comments(lines, options.comment.as_deref());
    let mut dialect = Dialect::default();

    dialect.quote = Some(options.quote.unwrap_or_else(|| detect_quote(lines)));
    dialect.delimiter = match &options.delimiter {
        Some(delimiter) => delimiter.clone(),
        None => detect_delimiter(lines, &dialect),
    };
    dialect.has_header = options
        .has_header
        .unwrap_or_else(|| has_header(lines, &dialect, &options.null_values));

    dialect
}

/// Lines like "# note" say nothing about the table. The first line stays,
/// because it can be a header like "#id,name".
fn without_comments<'a>(lines: &[&'a str], comment: Option<&str>) -> Vec<&'a str> {
    // The user said how comments start, so there is nothing to guess.
    if let Some(comment) = comment {
        let is_comment = |line: &str| line.trim_start().starts_with(comment);
        return lines.iter().copied().filter(|l| !is_comment(l)).collect();
    }

    let first = lines.iter().position(|line| !line.trim().is_empty());
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(index, line)| Some(*index) == first || !line.trim_start().starts_with('#'))
        .map(|(_, line)| *line)
        .collect();

    // In "#1,ali" and "#2,sara" the # is part of the values.
    let rows = kept.iter().filter(|line| !line.trim().is_empty()).count();
    if rows > 1 { kept } else { lines.to_vec() }
}

/// Uses `'` only when it surrounds values and there is no `"` at all.
fn detect_quote(lines: &[&str]) -> char {
    let is_edge = |c: Option<char>| c.is_none_or(|c| ",;\t|".contains(c));
    let mut opening = 0;
    let mut closing = 0;

    for line in lines {
        if line.contains('"') {
            return '"';
        }
        for (index, _) in line.match_indices('\'') {
            if is_edge(line[..index].chars().next_back()) {
                opening += 1;
            } else if is_edge(line[index + 1..].chars().next()) {
                closing += 1;
            }
        }
    }

    if opening >= 2 && closing >= 2 {
        '\''
    } else {
        '"'
    }
}

/// Picks the delimiter that gives the same number of values on most lines.
fn detect_delimiter(lines: &[&str], dialect: &Dialect) -> String {
    let lines: Vec<&&str> = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .collect();
    // lines that agree, not a decimal comma, delimiter length, values per line
    let mut best = (0, false, 0, 0);
    let mut winner = dialect.delimiter.clone();

    for delimiter in DELIMITERS {
        let candidate = Dialect {
            delimiter: delimiter.to_string(),
            ..dialect.clone()
        };
        let widths: Vec<usize> = lines
            .iter()
            .map(|line| {
                let mut spliter = Spliter::new(&candidate);
                spliter.feed(line);
                spliter.finish().len()
            })
            .collect();

        let decimal_comma = delimiter == "," && only_decimal_commas(&lines);

        for &width in widths.iter().filter(|width| **width > 1) {
            let agree = widths.iter().filter(|other| **other == width).count();
            let score = (agree, !decimal_comma, delimiter.len(), width);
            if agree * 2 >= lines.len() && score > best {
                best = score;
                winner = delimiter.to_string();
            }
        }
    }

    winner
}

/// True when every comma is between two digits, like 2,50.
fn only_decimal_commas(lines: &[&&str]) -> bool {
    lines.iter().all(|line| {
        line.match_indices(',').all(|(index, _)| {
            let before = line[..index].chars().next_back();
            let after = line[index + 1..].chars().next();
            before.is_some_and(|c| c.is_ascii_digit()) && after.is_some_and(|c| c.is_ascii_digit())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delimiter(lines: &[&str]) -> String {
        detect(lines, &ReadOptions::default()).delimiter
    }

    #[test]
    fn detects_delimiters() {
        assert_eq!(delimiter(&["id,name", "1,ali"]), ",");
        assert_eq!(delimiter(&["id;price", "1;2,50", "2;3,75"]), ";");
        assert_eq!(delimiter(&["id\tname", "1\tali"]), "\t");
        assert_eq!(delimiter(&["id|name", "1|ali"]), "|");
        assert_eq!(delimiter(&["id||name", "1||a|b"]), "||");
    }

    #[test]
    fn ignores_delimiters_inside_quotes() {
        assert_eq!(delimiter(&["id;name", "1;\"a,b,c\"", "2;\"d,e,f\""]), ";");
    }

    #[test]
    fn decimal_commas_are_not_delimiters() {
        assert_eq!(delimiter(&["ali;2,50", "sara;3,75"]), ";");
        assert_eq!(delimiter(&["1,50;2,50;3,50", "4,50;5,50;6,50"]), ";");
        assert_eq!(delimiter(&["1,2,3", "4,5,6"]), ",");
        assert_eq!(delimiter(&["a;b,c", "d;e,f"]), ",");
    }

    #[test]
    fn uses_a_comma_when_nothing_fits() {
        assert_eq!(delimiter(&[]), ",");
        assert_eq!(delimiter(&["notes", "one; two", "three", "four"]), ",");
    }

    #[test]
    fn detects_single_quotes() {
        let options = ReadOptions::default();
        let quoted = detect(&["id,name", "1,'a, b'", "2,'c, d'"], &options);
        assert_eq!(quoted.quote, Some('\''));

        let text = detect(&["id,name", "1,O'Brien", "2,it's"], &options);
        assert_eq!(text.quote, Some('"'));
    }

    #[test]
    fn comments_do_not_hide_the_delimiter() {
        let lines = ["id\tname", "# a, b", "# c, d", "# e, f", "", "1\tali"];
        assert_eq!(delimiter(&lines), "\t");
        assert_eq!(delimiter(&["no;name", "#1;ali", "#2;sara"]), ";");
    }

    #[test]
    fn user_choices_win() {
        let options = ReadOptions {
            delimiter: Some(";".to_string()),
            has_header: Some(false),
            ..Default::default()
        };
        let dialect = detect(&["id,name", "1,ali"], &options);
        assert_eq!(dialect.delimiter, ";");
        assert!(!dialect.has_header);
    }
}
