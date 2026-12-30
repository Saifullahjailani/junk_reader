use super::spliter::Spliter;
use crate::primitives::Dialect;

/// What a value looks like. Only used to compare rows: values stay text.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Number, // also phone numbers, times and amounts like $5
    Year,
    Date,
    Email,
    Boolean,
    Code, // letters and digits, like A12 or 15 kg
    Text,
}

/// Without clear evidence, the first row is a header.
pub fn has_header(lines: &[&str], dialect: &Dialect, null_values: &[String]) -> bool {
    // How words look only counts when the kinds of values do not decide.
    let (strong, weak) = votes(lines, dialect, null_values);
    if strong != 0 { strong > 0 } else { weak >= 0 }
}

/// Compares the first row with the rows below it, column by column.
/// Gives the clear evidence and the small hints. Above zero means header,
/// below zero means data.
pub fn votes(lines: &[&str], dialect: &Dialect, null_values: &[String]) -> (i32, i32) {
    let rows: Vec<Vec<String>> = lines
        .iter()
        .map(|line| {
            let mut spliter = Spliter::new(dialect);
            spliter.feed(line);
            let values = spliter.finish();
            values.iter().map(|v| v.trim().to_string()).collect()
        })
        .filter(|row: &Vec<String>| row.iter().any(|value| !value.is_empty()))
        .collect();

    let Some((first, rest)) = rows.split_first() else {
        return (0, 0);
    };
    let is_missing =
        |text: &str| text.is_empty() || null_values.iter().any(|null| null.trim() == text);

    let mut strong = 0;
    let mut weak = 0;

    for (index, name) in first.iter().enumerate() {
        if is_missing(name) {
            continue;
        }

        let below: Vec<&str> = rest
            .iter()
            .filter(|row| !repeats_header(row, first))
            .filter_map(|row| row.get(index))
            .map(String::as_str)
            .filter(|text| !is_missing(text))
            .collect();

        match compare_kinds(name, &below) {
            0 => weak += compare_looks(name, &below),
            vote => strong += vote,
        }
    }

    (strong, weak)
}

/// A header can be repeated in the file, also as a comment: "#id,name".
fn repeats_header(row: &[String], header: &[String]) -> bool {
    if row == header {
        return true;
    }
    let is_comment = row.first().is_some_and(|value| value.starts_with('#'));
    let same = row
        .iter()
        .zip(header)
        .filter(|(value, name)| value.trim_start_matches('#').trim() == name.as_str())
        .count();
    is_comment && same * 2 > header.len()
}

/// Clear evidence: 1 for a header, -1 for data, 0 when unsure.
fn compare_kinds(name: &str, below: &[&str]) -> i32 {
    use Kind::*;

    let kind = kind_of(name);
    let mostly_kind = |kinds: &[Kind]| mostly(below, |text| kinds.contains(&kind_of(text)));

    match kind {
        // 1 above 2, 3, 4
        Number if below.is_empty() || mostly_kind(&[Number, Year]) => -1,
        Year | Date | Email if below.is_empty() || mostly_kind(&[kind]) => -1,
        Boolean if mostly_kind(&[Boolean]) => -1,
        Number | Year | Date | Email => 0,

        // "Kabul" is used again below
        _ if below.contains(&name) => -1,

        // A1 above A2, A3
        Code if mostly(below, |text| pattern(text) == pattern(name)) => -1,
        Code if mostly(below, |text| {
            kind_of(text) == Code && same_length(text, name)
        }) =>
        {
            -1
        }

        // "id" above 1, 2, 3
        _ if mostly_kind(&[Number, Year, Date, Email]) || mostly_kind(&[Boolean]) => 1,
        _ => 0,
    }
}

/// Small hints: above zero for a header, below zero for data.
fn compare_looks(name: &str, below: &[&str]) -> i32 {
    use Kind::*;

    if below.is_empty() {
        return 0;
    }

    match kind_of(name) {
        // 2025 or 2026-01 as a column name above 10, 20, 30
        Year | Date => return i32::from(mostly(below, |text| kind_of(text) == Number)),
        Number | Email => return 0,
        Boolean | Code | Text => {}
    }

    let is_upper = |text: &str| letter_case(text) == Some("upper");
    // Short codes, like AF, IR and US
    let short_codes = below.len() >= 3
        && below
            .iter()
            .all(|text| is_upper(text) && same_length(text, below[0]));

    // AF above IR, US, DE
    if short_codes && is_upper(name) && same_length(name, below[0]) {
        return -1;
    }

    let mut hints = 0;

    // "COUNTRY" above AF, IR, US
    if short_codes && !same_length(name, below[0]) {
        hints += 1;
    }
    // "city" or "CITY" above Kabul, Herat
    if let Some(case) = letter_case(name)
        && mostly(below, |text| {
            letter_case(text).is_some_and(|other| other != case)
        })
    {
        hints += 1;
    }
    // "first_name" above values without a _
    if name.contains('_') && !mostly(below, |text| text.contains('_')) {
        hints += 1;
    }
    // "product" above A12, B34
    if kind_of(name) == Text && mostly(below, |text| kind_of(text) == Code) {
        hints += 1;
    }

    hints
}

fn mostly(texts: &[&str], test: impl Fn(&str) -> bool) -> bool {
    texts.iter().filter(|text| test(text)).count() * 2 > texts.len()
}

fn kind_of(text: &str) -> Kind {
    let has_digit = text.chars().any(|c| c.is_ascii_digit());
    let has_letter = text.chars().any(char::is_alphabetic);
    let is_boolean = ["true", "false", "yes", "no"]
        .iter()
        .any(|word| text.eq_ignore_ascii_case(word));

    if text.contains('@') {
        Kind::Email
    } else if is_boolean {
        Kind::Boolean
    } else if starts_with_year(text) {
        if text.len() == 4 {
            Kind::Year
        } else {
            Kind::Date
        }
    } else if has_digit && has_letter {
        Kind::Code
    } else if has_digit {
        Kind::Number
    } else {
        Kind::Text
    }
}

/// True for 2026, 2026-01 and 2026-01-05T10:00:00Z.
fn starts_with_year(text: &str) -> bool {
    let year = text.split(['-', '/']).next().unwrap_or_default();
    year.len() == 4
        && year
            .parse()
            .is_ok_and(|year: u32| (1900..=2100).contains(&year))
}

/// The shape of a value: AB-12 and XY-345 are both "A-9".
fn pattern(text: &str) -> String {
    let mut shape = String::new();
    for c in text.chars() {
        let symbol = match c {
            c if c.is_ascii_digit() => '9',
            c if c.is_uppercase() => 'A',
            c if c.is_alphabetic() => 'a',
            c => c,
        };
        if !shape.ends_with(symbol) {
            shape.push(symbol);
        }
    }
    shape
}

fn same_length(a: &str, b: &str) -> bool {
    a.chars().count() == b.chars().count()
}

/// `None` for writing systems without upper and lower case.
fn letter_case(text: &str) -> Option<&'static str> {
    let upper = text.chars().any(char::is_uppercase);
    let lower = text.chars().any(char::is_lowercase);
    match (upper, lower) {
        (true, true) => Some("mixed"),
        (true, false) => Some("upper"),
        (false, true) => Some("lower"),
        (false, false) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(lines: &[&str]) -> bool {
        has_header(lines, &Dialect::default(), &["N/A".to_string()])
    }

    #[test]
    fn names_above_another_kind_are_a_header() {
        assert!(check(&["id,name", "1,ali", "2,sara"]));
        assert!(check(&["name,email", "ali,ali@example.com"]));
        assert!(check(&["name,active", "ali,yes", "sara,no", "omar,yes"]));
        assert!(check(&["No,city", "1,Kabul", "2,Kabul"]));
        assert!(check(&["address1,zip", "Kabul,1001", "Herat,3001"]));
    }

    #[test]
    fn dates_can_be_column_names() {
        assert!(check(&["country,2025,2026", "AF,10,20", "IR,30,40"]));
        assert!(check(&["country,2026-01", "AF,10", "IR,30"]));
        assert!(check(&["2019,2020", "10,20", "30,40"]));
    }

    #[test]
    fn a_header_can_be_repeated_in_the_file() {
        assert!(check(&["id,name", "1,ali", "id,name", "2,sara"]));
        assert!(check(&[
            "name,city",
            "ali,Kabul",
            "name,city",
            "sara,Herat"
        ]));
    }

    #[test]
    fn a_header_can_be_repeated_as_a_comment() {
        assert!(check(&["name,city,job", "#name,city,job,x", "ali,Kabul,x"]));
        assert!(!check(&["ali,Kabul", "#sara,Kabul", "omar,Herat"]));
    }

    #[test]
    fn the_same_kind_is_data() {
        assert!(!check(&["1,ali", "2,sara"]));
        assert!(!check(&["1,ali"]));
        assert!(!check(&["ali,2026-01-05", "sara,2026-02-11"]));
        assert!(!check(&[
            "2026-01-01T10:00:00Z,a",
            "2026-01-02T10:00:00Z,b"
        ]));
        assert!(!check(&["2024,x", "2025,y"]));
        assert!(!check(&["yes,a", "no,b", "yes,c"]));
        assert!(!check(&["a@example.com,x", "b@example.com,y"]));
    }

    #[test]
    fn the_same_pattern_is_data() {
        assert!(!check(&["A1,x", "A2,y", "A10,z"]));
        assert!(!check(&["12 kg,x", "7 kg,y"]));
        assert!(!check(&["3f2a9c,x", "a81b0d,y", "77fe1a,z"]));
        assert!(!check(&[
            "AF,Kabul",
            "IR,Tehran",
            "US,Washington",
            "DE,Berlin"
        ]));
    }

    #[test]
    fn a_name_used_again_is_data() {
        assert!(!check(&["ali,Kabul", "sara,Herat", "omar,Kabul"]));
    }

    #[test]
    fn different_looking_words_are_a_header() {
        assert!(check(&[
            "country,city",
            "AF,Kabul",
            "IR,Tehran",
            "US,Boston"
        ]));
        assert!(check(&["product", "A12", "B34"]));
        assert!(compare_looks("city", &["Kabul", "Herat"]) > 0);
        assert!(compare_looks("first_name", &["ali", "sara"]) > 0);
        assert_eq!(compare_looks("Omar", &["Ali", "Sara"]), 0);
    }

    #[test]
    fn kinds_count_more_than_looks() {
        // The first names are in lower case, but 1 above 2 and 3 is clear.
        assert!(!check(&["1,ali,kabul", "2,Sara,Herat", "3,Omar,Balkh"]));
    }

    #[test]
    fn missing_values_do_not_vote() {
        assert!(!check(&["N/A,5", "2,6", "3,7"]));
    }

    #[test]
    fn expects_a_header_when_unsure() {
        assert!(check(&[]));
        assert!(check(&["id,name"]));
        assert!(check(&["name,city", "ali,kabul", "sara,herat"]));
    }
}
