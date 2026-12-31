use std::fmt;

/// The kind of file a reader expects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    Csv,
    JsonLines,
    Json,
    Xml,
    Excel,
    Sql,
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Csv => "CSV",
            Self::JsonLines => "JSON Lines",
            Self::Json => "JSON",
            Self::Xml => "XML",
            Self::Excel => "Excel",
            Self::Sql => "SQL",
        })
    }
}

/// The first bytes that name a file type. None of them can start a text file.
const SIGNATURES: [(&[u8], &str); 14] = [
    (b"PK\x03\x04", "an Excel or zip file"),
    (b"\xD0\xCF\x11\xE0", "an old Excel or Word file"),
    (b"%PDF-", "a PDF file"),
    (b"{\\rtf", "an RTF document"),
    (b"\x89PNG", "an image"),
    (b"\xFF\xD8\xFF", "an image"),
    (b"GIF87a", "an image"),
    (b"GIF89a", "an image"),
    (b"\x1F\x8B", "a compressed file"),
    (b"7z\xBC\xAF\x27\x1C", "a compressed file"),
    (b"SQLite format 3\0", "a database"),
    // Without the last byte, it could be a column name.
    (b"PAR1\x15", "a Parquet file"),
    (b"VTXF", "a Vortex file"),
    (
        b"PGDMP",
        "a binary Postgres dump (pg_restore can turn it into SQL)",
    ),
];

/// Finds files that are not text, from the first bytes of the file.
pub fn binary_kind(sample: &[u8], format: Format) -> Option<&'static str> {
    let found = SIGNATURES
        .iter()
        .find(|(start, _)| sample.starts_with(start));
    if let Some((_, kind)) = found {
        return Some(kind);
    }

    // Text has almost no control characters. Older encodings are not valid
    // UTF-8 either, so both signs are needed.
    // Dumps can hold raw images, but they never have zero bytes.
    let is_bad = |b: &&u8| {
        if format == Format::Sql {
            **b == 0
        } else {
            is_control(**b)
        }
    };
    let control = sample.iter().filter(is_bad).count();
    let mostly_text = control * 20 <= sample.len();
    if mostly_text || std::str::from_utf8(sample).is_ok() {
        return None;
    }
    Some("a binary file")
}

/// Some exports use \x01, \x02 or \x1c to \x1f as delimiters, so they are allowed.
fn is_control(byte: u8) -> bool {
    matches!(byte, 0 | 3..=8 | 11 | 12 | 14..=27)
}

/// Finds text files that hold a web page, XML or JSON instead of a table.
pub fn text_kind(sample: &[u8], format: Format) -> Option<&'static str> {
    let text = String::from_utf8_lossy(sample);
    let text = text.trim_start();

    let starts = |tag: &str| {
        text.get(..tag.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(tag))
    };
    if starts("<!doctype html") || starts("<html") {
        return Some("a web page");
    }
    if format != Format::Xml && starts("<?xml") {
        return Some("an XML file");
    }
    (format == Format::Csv && is_json(text)).then_some("a JSON file")
}

fn is_json(text: &str) -> bool {
    // JSON with rows looks like {"id": 1} or [{"id": 1}].
    let inside = text.strip_prefix('[').unwrap_or(text).trim_start();
    let Some(object) = inside.strip_prefix('{') else {
        return false;
    };
    let Some(name) = object.trim_start().strip_prefix('"') else {
        return false;
    };
    let has_name = name
        .split_once('"')
        .is_some_and(|(_, rest)| rest.trim_start().starts_with(':'));

    // In a table, more columns can follow the JSON: {"id": 1};ali
    let first_line = text.lines().next().unwrap_or_default().trim_end();
    has_name && first_line.ends_with(['{', '[', '}', ']', ',', ':', '"'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_binary_files() {
        assert_eq!(
            binary_kind(b"PK\x03\x04abc", Format::Csv),
            Some("an Excel or zip file")
        );
        assert_eq!(binary_kind(b"%PDF-1.7\n", Format::Csv), Some("a PDF file"));

        let noise: Vec<u8> = (0..=255).collect();
        assert_eq!(binary_kind(&noise, Format::Csv), Some("a binary file"));
    }

    #[test]
    fn text_is_not_binary() {
        assert_eq!(binary_kind(b"", Format::Csv), None);
        assert_eq!(binary_kind(b"id,name\n1,a\0li\n", Format::Csv), None);
        assert_eq!(binary_kind(b"PK,name\n1,Jos\xE9\n", Format::Csv), None);
        assert_eq!(
            binary_kind(b"id\x01name\n1\x01Jos\xE9\n", Format::Csv),
            None
        );
    }

    #[test]
    fn finds_pages_and_json() {
        assert_eq!(
            text_kind(b"\n<!DOCTYPE HTML>\n", Format::Csv),
            Some("a web page")
        );
        assert_eq!(
            text_kind(b"<?xml version=\"1.0\"?>", Format::Csv),
            Some("an XML file")
        );
        for json in [
            "{\"id\": 1}\n{\"id\": 2}\n",
            "[{\"id\":1,\"name\":\"ali\"},\n",
            "[\n  {\n    \"id\": 1,\n",
            "{\n  \"rows\": [\n",
        ] {
            assert_eq!(
                text_kind(json.as_bytes(), Format::Csv),
                Some("a JSON file"),
                "{json}"
            );
        }
    }

    #[test]
    fn tables_are_not_json_or_pages() {
        for table in [
            "",
            "id,name\n",
            "[id],[name]\n",
            "{id},{name}\n",
            "<b>id</b>,name\n",
            "{\"id\": 1};ali\n",
            "\"{\"\"id\"\": 1}\",ali\n",
            "data\n{\"id\": 1}\n",
        ] {
            assert_eq!(text_kind(table.as_bytes(), Format::Csv), None, "{table}");
        }
    }
}
