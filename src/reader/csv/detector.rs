use super::spliter::Spliter;
use crate::primitives::{Dialect, ReadOptions};

/// How many lines are used to guess the dialect.
pub const SAMPLE_LINES: usize = 100;

const DELIMITERS: [&str; 5] = [",", ";", "\t", "|", "||"];

/// Guesses every setting that the user did not choose.
pub fn detect(lines: &[&str], options: &ReadOptions) -> Dialect {
    let mut dialect = Dialect::default();

    dialect.quote = Some(options.quote.unwrap_or_else(|| detect_quote(lines)));
    dialect.delimiter = match &options.delimiter {
        Some(delimiter) => delimiter.clone(),
        None => detect_delimiter(lines, &dialect),
    };
    dialect.has_header = options
        .has_header
        .unwrap_or_else(|| detect_header(lines, &dialect, &options.null_values));

    dialect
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

/// Compares the first row with the rows below it. Each column can vote.
/// Without clear evidence, the first row is a header.
fn detect_header(lines: &[&str], dialect: &Dialect, null_values: &[String]) -> bool {
    let rows: Vec<Vec<String>> = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut spliter = Spliter::new(dialect);
            spliter.feed(line);
            let values = spliter.finish();
            values.iter().map(|v| v.trim().to_string()).collect()
        })
        .filter(|row: &Vec<String>| row.iter().any(|value| !value.is_empty()))
        .collect();

    let Some((first, rest)) = rows.split_first() else {
        return true;
    };
    let is_missing = |text: &str| text.is_empty() || null_values.iter().any(|null| null == text);
    let mut header_votes = 0;
    let mut data_votes = 0;

    for (index, name) in first.iter().enumerate() {
        if is_missing(name) {
            continue;
        }

        let below: Vec<&str> = rest
            .iter()
            .filter(|row| *row != first) // a header can be repeated in the file
            .filter_map(|row| row.get(index))
            .map(String::as_str)
            .filter(|text| !is_missing(text))
            .collect();
        let mostly = |test: fn(&str) -> bool| {
            below.iter().filter(|text| test(text)).count() * 2 > below.len()
        };

        if looks_like_data(name) {
            if is_date(name) && !below.is_empty() && !mostly(is_date) {
                header_votes += 1; // dates as column names: country,2025,2026
            } else if below.is_empty() || mostly(looks_like_data) {
                data_votes += 1; // 1 above 2, 3, 4
            }
        } else if mostly(looks_like_data) {
            header_votes += 1; // "id" above 1, 2, 3
        } else if below.contains(&name.as_str()) {
            data_votes += 1; // "Kabul" is used again below
        }
    }

    header_votes >= data_votes
}

/// Numbers, dates, phone numbers and emails are almost never column names.
fn looks_like_data(text: &str) -> bool {
    let has_digit = text.chars().any(|c| c.is_ascii_digit());
    text.contains('@') || is_date(text) || (has_digit && !text.chars().any(char::is_alphabetic))
}

/// A year, or a date that starts with one: 2026, 2026-01, 2026-01-05T10:00:00Z.
fn is_date(text: &str) -> bool {
    let year = text.split(['-', '/']).next().unwrap_or_default();
    year.len() == 4
        && year
            .parse()
            .is_ok_and(|year: u32| (1900..=2100).contains(&year))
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

    fn has_header(lines: &[&str]) -> bool {
        detect(lines, &ReadOptions::default()).has_header
    }

    #[test]
    fn detects_a_header() {
        assert!(has_header(&["id,name", "1,ali", "2,sara"]));
        assert!(has_header(&["name,email", "ali,ali@example.com"]));
        assert!(has_header(&["country,2025,2026", "AF,10,20", "IR,30,40"]));
        assert!(has_header(&["country,2026-01", "AF,10", "IR,30"]));
        assert!(has_header(&["id,name", "1,ali", "id,name", "2,sara"]));
    }

    #[test]
    fn detects_a_missing_header() {
        assert!(!has_header(&["1,ali", "2,sara"]));
        assert!(!has_header(&["ali,2026-01-05", "sara,2026-02-11"]));
        assert!(!has_header(&["ali,Kabul", "sara,Herat", "omar,Kabul"]));
        assert!(!has_header(&["2024,x", "2025,y"]));
        assert!(!has_header(&[
            "2026-01-01T10:00:00Z,a",
            "2026-01-02T10:00:00Z,b"
        ]));
        assert!(!has_header(&["1,ali"]));
    }

    #[test]
    fn expects_a_header_when_unsure() {
        assert!(has_header(&[]));
        assert!(has_header(&["id,name"]));
        assert!(has_header(&["name,city", "ali,Kabul", "sara,Herat"]));
    }

    #[test]
    fn missing_values_do_not_vote() {
        let options = ReadOptions {
            null_values: vec!["N/A".to_string()],
            ..Default::default()
        };
        let dialect = detect(&["N/A,5", "2,6", "3,7"], &options);
        assert!(!dialect.has_header);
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
