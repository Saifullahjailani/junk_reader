use super::value::{Escapes, unescape};

/// How the lines after COPY ... FROM stdin are written.
#[derive(Debug, Clone, PartialEq)]
pub struct CopyFormat {
    pub delimiter: String,
    pub null: String,
    pub csv: bool,
    pub header: bool,
}

impl Default for CopyFormat {
    fn default() -> Self {
        Self {
            delimiter: "\t".to_string(),
            null: "\\N".to_string(),
            csv: false,
            header: false,
        }
    }
}

impl CopyFormat {
    /// The length of the first row, without its line break. `None` when more
    /// of the file is needed.
    pub fn row_length(&self, text: &str, at_end: bool) -> Option<usize> {
        let first_line = text.find('\n');
        if !self.csv {
            return first_line.or(at_end.then_some(text.len()));
        }

        // A line break inside quotes belongs to the value.
        let mut quoted = false;
        for (at, byte) in text.bytes().enumerate() {
            match byte {
                b'"' => quoted = !quoted,
                b'\n' if !quoted => return Some(at),
                _ => {}
            }
        }
        // A quote that never closes must not take all rows.
        at_end.then(|| first_line.filter(|_| quoted).unwrap_or(text.len()))
    }

    /// Splits a row into its values. NULL becomes an empty text.
    pub fn values(&self, row: &str) -> Vec<String> {
        if self.csv {
            return self.csv_values(row);
        }
        row.split(self.delimiter.as_str())
            .map(|value| match value {
                value if value == self.null => String::new(),
                value if value.contains('\\') => unescape(value, None, Escapes::Postgres),
                value => value.to_string(),
            })
            .collect()
    }

    fn csv_values(&self, row: &str) -> Vec<String> {
        let mut values = Vec::new();
        let mut value = String::new();
        let mut quoted = false;
        let mut had_quotes = false;
        let mut rest = row;

        while let Some(first) = rest.chars().next() {
            if first == '"' && quoted && rest[1..].starts_with('"') {
                value.push('"');
                rest = &rest[2..];
            } else if first == '"' {
                quoted = !quoted;
                had_quotes = true;
                rest = &rest[1..];
            } else if !quoted && rest.starts_with(&self.delimiter) {
                values.push(self.csv_value(std::mem::take(&mut value), had_quotes));
                had_quotes = false;
                rest = &rest[self.delimiter.len()..];
            } else {
                value.push(first);
                rest = &rest[first.len_utf8()..];
            }
        }
        values.push(self.csv_value(value, had_quotes));
        values
    }

    fn csv_value(&self, value: String, had_quotes: bool) -> String {
        if !had_quotes && value == self.null {
            return String::new();
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_postgres_lines() {
        let format = CopyFormat::default();
        let row = r"1	\N	a\tb\\c\nd		\303\251";
        assert_eq!(format.values(row), ["1", "", "a\tb\\c\nd", "", "é"]);
        assert_eq!(format.row_length("1\t2\n3", false), Some(3));
        assert_eq!(format.row_length("1\t2", false), None);
    }

    #[test]
    fn reads_csv_lines() {
        let format = CopyFormat {
            delimiter: ",".to_string(),
            null: String::new(),
            csv: true,
            header: false,
        };
        let text = "1,\"a \"\"b\"\"\nc\",,x\n2";
        let length = format.row_length(text, false).unwrap();
        assert_eq!(format.values(&text[..length]), ["1", "a \"b\"\nc", "", "x"]);
    }
}
