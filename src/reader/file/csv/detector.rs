use super::header_check::has_header;
use super::sample::split_rows;
use super::spliter::Spliter;
use super::table_start::is_text;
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

/// Some exports put quotes around whole lines, like "1,ali". Returns the rows
/// without those quotes, or `None` when the file is not written like that.
pub fn open_quoted_lines(lines: &[&str], options: &ReadOptions) -> Option<Vec<String>> {
    let quote = options.quote.unwrap_or_else(|| detect_quote(lines));
    let whole_line = Dialect {
        delimiter: String::new(), // never splits
        quote: Some(quote),
        ..Default::default()
    };

    let mut opened = Vec::new();
    let mut result = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        // A value can hold a line break, so a row can use several lines.
        let mut spliter = Spliter::new(&whole_line);
        spliter.feed(lines[index]);
        let mut end = index + 1;
        while spliter.in_quotes() && end < lines.len() {
            spliter.feed("\n");
            spliter.feed(lines[end]);
            end += 1;
        }

        let text_after = spliter.text_after_quotes || spliter.broken_quotes;
        if spliter.after_quotes && !text_after {
            let text = spliter.finish().concat();
            opened.push(text.clone());
            result.push(text);
            index = end;
        } else {
            result.push(lines[index].to_string());
            index += 1;
        }
    }
    if opened.is_empty() {
        return None;
    }

    let all: Vec<&str> = result.iter().map(String::as_str).collect();
    let rows: Vec<&str> = without_comments(&all, options.comment.as_deref())
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect();

    // The header can be without quotes, but most other lines need them.
    if rows.len() < 2 || opened.len() * 2 < rows.len() {
        return None;
    }

    let mut dialect = Dialect {
        quote: Some(quote),
        ..Default::default()
    };
    dialect.delimiter = match &options.delimiter {
        Some(delimiter) => delimiter.clone(),
        None => detect_delimiter(&rows, &dialect),
    };

    // One column can hold text like "Kabul, Afghanistan" or "2,50".
    let opened: Vec<&str> = opened.iter().map(String::as_str).collect();
    let decimals =
        dialect.delimiter == "," && only_decimal_commas(&rows.iter().collect::<Vec<_>>());
    if decimals || is_text(&opened, &dialect.delimiter) {
        return None;
    }

    // The lines must fit the first line, which is usually the header.
    let width = |line: &&str| {
        let mut spliter = Spliter::new(&dialect);
        spliter.feed(line);
        spliter.finish().len()
    };
    let first = width(&rows[0]);
    let same = rows.iter().filter(|line| width(line) == first).count();
    (first > 1 && same * 4 >= rows.len() * 3).then_some(result)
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
    let filled: Vec<&&str> = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .collect();
    // lines that agree, not a decimal comma, delimiter length, values per row
    let mut best = (0, false, 0, 0);
    let mut winner = dialect.delimiter.clone();

    for delimiter in DELIMITERS {
        let candidate = Dialect {
            delimiter: delimiter.to_string(),
            ..dialect.clone()
        };
        let mut rows = split_rows(lines, &candidate);
        rows.retain(|row| row.lines > 1 || !lines[row.line].trim().is_empty());

        // A wrong delimiter cuts rows into more pieces, so count lines, not rows.
        let total: usize = rows.iter().map(|row| row.lines).sum();
        let decimal_comma = delimiter == "," && only_decimal_commas(&filled);

        for width in rows.iter().map(|row| row.values.len()).filter(|w| *w > 1) {
            let agree: usize = rows
                .iter()
                .filter(|row| row.values.len() == width)
                .map(|row| row.lines)
                .sum();
            let score = (agree, !decimal_comma, delimiter.len(), width);
            if agree * 2 >= total && score > best {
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

    fn opened(lines: &[&str]) -> Option<Vec<String>> {
        open_quoted_lines(lines, &ReadOptions::default())
    }

    #[test]
    fn opens_lines_that_are_fully_quoted() {
        let lines = [r#""id,name""#, r#""1,ali""#, r#""2,""a, b""""#];
        assert_eq!(opened(&lines).unwrap(), ["id,name", "1,ali", r#"2,"a, b""#]);

        let lines = ["id;name", r#""1;ali""#, "", r#""2;sara""#];
        assert_eq!(opened(&lines).unwrap(), ["id;name", "1;ali", "", "2;sara"]);
    }

    #[test]
    fn normal_quoted_values_stay() {
        for lines in [
            vec![r#""id","name""#, r#""1","ali""#],
            vec![r#""city""#, r#""Kabul,AF""#, r#""Paris,FR""#],
            vec![r#""Kabul, AF""#, r#""Paris, FR""#],
            vec![r#""2,50""#, r#""3,75""#],
            vec!["id,name", "1,ali", "2,sara", r#""Smith,John""#],
            vec!["id,name", "1,ali"],
            vec![r#""id,name""#],
        ] {
            assert_eq!(opened(&lines), None, "{lines:?}");
        }
    }

    #[test]
    fn line_breaks_in_values_do_not_hide_the_delimiter() {
        let lines = [
            "id\taddress\tname",
            "1\t\"Street 5",
            "Kabul\"\tSmith, John",
            "2\t\"Street 6",
            "Herat\"\tDoe, Jane",
        ];
        assert_eq!(delimiter(&lines), "\t");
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
