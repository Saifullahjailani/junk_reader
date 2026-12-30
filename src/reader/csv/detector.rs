use super::spliter::Spliter;
use crate::primitives::{Dialect, ReadOptions};

/// How many lines are used to guess the dialect.
pub const SAMPLE_LINES: usize = 100;

const DELIMITERS: [&str; 5] = [",", ";", "\t", "|", "||"];

/// Guesses every setting that the user did not choose.
pub fn detect(lines: &[&str], options: &ReadOptions) -> Dialect {
    let mut dialect = Dialect::default();

    if let Some(has_header) = options.has_header {
        dialect.has_header = has_header;
    }
    dialect.quote = Some(options.quote.unwrap_or_else(|| detect_quote(lines)));
    dialect.delimiter = match &options.delimiter {
        Some(delimiter) => delimiter.clone(),
        None => detect_delimiter(lines, &dialect),
    };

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
    let mut best = (0, 0, 0); // lines that agree, delimiter length, values per line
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

        for &width in widths.iter().filter(|width| **width > 1) {
            let agree = widths.iter().filter(|other| **other == width).count();
            let score = (agree, delimiter.len(), width);
            if agree * 2 >= lines.len() && score > best {
                best = score;
                winner = delimiter.to_string();
            }
        }
    }

    winner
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
