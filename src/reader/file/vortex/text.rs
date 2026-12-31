use std::fmt::Write;

use arrow_array::cast::AsArray;
use arrow_array::{Array, StructArray};
use arrow_cast::cast;
use arrow_cast::display::{ArrayFormatter, FormatOptions};
use arrow_schema::{ArrowError, DataType, Field};

const DATE_TIME: &str = "%Y-%m-%d %H:%M:%S%.f";
const DATE_TIME_ZONE: &str = "%Y-%m-%d %H:%M:%S%.f%:z";
const FORMAT: FormatOptions = FormatOptions::new()
    .with_display_error(false)
    .with_datetime_format(Some(DATE_TIME))
    .with_timestamp_format(Some(DATE_TIME))
    .with_timestamp_tz_format(Some(DATE_TIME_ZONE));

/// Gives the text of every value in a column. NULL is an empty text.
pub fn column_texts(array: &dyn Array, field: &Field) -> Result<Vec<String>, ArrowError> {
    let rows = 0..array.len();
    if is_nested(array.data_type()) {
        let json = |row| match array.is_null(row) {
            true => Ok(String::new()),
            false => json(array, field, row),
        };
        return rows.map(json).collect();
    }

    let formatter = ArrayFormatter::try_new(array, &FORMAT)?;
    rows.map(|row| match array.is_null(row) {
        true => Ok(String::new()),
        false => text(array, field, &formatter, row),
    })
    .collect()
}

fn is_nested(kind: &DataType) -> bool {
    kind.is_nested() && !matches!(kind, DataType::Dictionary(..) | DataType::RunEndEncoded(..))
}

fn text(
    array: &dyn Array,
    field: &Field,
    formatter: &ArrayFormatter,
    row: usize,
) -> Result<String, ArrowError> {
    let text = match formatter.value(row).try_to_string() {
        Ok(text) => text,
        // A date that is too far away has no text, so give the number in the file.
        Err(_) => {
            let number = cast(&array.slice(row, 1), &DataType::Int64)?;
            return ArrayFormatter::try_new(&number, &FORMAT)?
                .value(0)
                .try_to_string();
        }
    };
    Ok(match array.data_type() {
        DataType::FixedSizeBinary(16) if field.extension_type_name() == Some("arrow.uuid") => {
            let parts = [
                &text[..8],
                &text[8..12],
                &text[12..16],
                &text[16..20],
                &text[20..],
            ];
            parts.join("-")
        }
        kind if kind.is_binary() => format!("\\x{text}"),
        _ => text,
    })
}

/// Lists and objects become JSON, as in the other formats.
fn json(array: &dyn Array, field: &Field, row: usize) -> Result<String, ArrowError> {
    let mut out = String::new();
    write_json(&mut out, array, field, row)?;
    Ok(out)
}

fn write_json(
    out: &mut String,
    array: &dyn Array,
    field: &Field,
    row: usize,
) -> Result<(), ArrowError> {
    if array.is_null(row) || array.data_type() == &DataType::Null {
        out.push_str("null");
        return Ok(());
    }
    match array.data_type() {
        DataType::Struct(_) => write_object(out, array.as_struct(), row),
        DataType::List(item) => write_list(out, &array.as_list::<i32>().value(row), item),
        DataType::LargeList(item) => write_list(out, &array.as_list::<i64>().value(row), item),
        DataType::ListView(item) => write_list(out, &array.as_list_view::<i32>().value(row), item),
        DataType::LargeListView(item) => {
            write_list(out, &array.as_list_view::<i64>().value(row), item)
        }
        DataType::FixedSizeList(item, _) => {
            write_list(out, &array.as_fixed_size_list().value(row), item)
        }
        DataType::Map(entry, _) => write_list(out, &array.as_map().value(row), entry),
        kind => {
            let formatter = ArrayFormatter::try_new(array, &FORMAT)?;
            let text = text(array, field, &formatter, row)?;
            // JSON has no NaN and no infinity.
            let is_number = kind.is_numeric() && text.ends_with(|end: char| end.is_ascii_digit());
            match is_number || kind == &DataType::Boolean {
                true => out.push_str(&text),
                false => write_text(out, &text),
            }
            Ok(())
        }
    }
}

fn write_list(out: &mut String, items: &dyn Array, field: &Field) -> Result<(), ArrowError> {
    out.push('[');
    for row in 0..items.len() {
        if row > 0 {
            out.push_str(", ");
        }
        write_json(out, items, field, row)?;
    }
    out.push(']');
    Ok(())
}

fn write_object(out: &mut String, object: &StructArray, row: usize) -> Result<(), ArrowError> {
    out.push('{');
    for (index, field) in object.fields().iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        write_text(out, field.name());
        out.push_str(": ");
        write_json(out, object.column(index), field, row)?;
    }
    out.push('}');
    Ok(())
}

fn write_text(out: &mut String, text: &str) {
    out.push('"');
    for letter in text.chars() {
        match letter {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0'..='\x1f' => {
                let _ = write!(out, "\\u{:04x}", letter as u32); // cannot fail
            }
            _ => out.push(letter),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use arrow_array::types::{Int32Type, TimestampMicrosecondType};
    use arrow_array::*;

    fn texts(array: impl Array + 'static) -> Vec<String> {
        let field = Field::new("a", array.data_type().clone(), true);
        column_texts(&array, &field).unwrap()
    }

    #[test]
    fn makes_text() {
        assert_eq!(texts(Int64Array::from(vec![Some(-1), None])), ["-1", ""]);
        assert_eq!(
            texts(BooleanArray::from(vec![true, false])),
            ["true", "false"]
        );
        assert_eq!(
            texts(Float64Array::from(vec![1.5, f64::NAN])),
            ["1.5", "NaN"]
        );
        assert_eq!(
            texts(BinaryArray::from(vec![&b"\0\xff"[..], b""])),
            ["\\x00ff", "\\x"]
        );
        assert_eq!(texts(NullArray::new(2)), ["", ""]);
        let price = Decimal128Array::from(vec![150, -5]);
        assert_eq!(
            texts(price.with_precision_and_scale(9, 2).unwrap()),
            ["1.50", "-0.05"]
        );
    }

    #[test]
    fn makes_dates_and_times() {
        let times = [0, 1_577_934_245_678_000];
        let array = || PrimitiveArray::<TimestampMicrosecondType>::from_iter_values(times);
        let expected = ["1970-01-01 00:00:00", "2020-01-02 03:04:05.678"];
        assert_eq!(texts(array()), expected);
        let expected = ["1970-01-01 01:00:00+01:00", "2020-01-02 04:04:05.678+01:00"];
        assert_eq!(texts(array().with_timezone("Europe/Berlin")), expected);

        assert_eq!(
            texts(Date32Array::from(vec![0, i32::MAX])),
            ["1970-01-01", "2147483647"]
        );
    }

    #[test]
    fn makes_a_uuid() {
        let bytes = FixedSizeBinaryArray::try_from_iter([[0xAB_u8; 16]].iter()).unwrap();
        let name = [("ARROW:extension:name".to_string(), "arrow.uuid".to_string())];
        let field = Field::new("id", bytes.data_type().clone(), true)
            .with_metadata(std::collections::HashMap::from(name));
        let expected = ["abababab-abab-abab-abab-abababababab"];
        assert_eq!(column_texts(&bytes, &field).unwrap(), expected);
    }

    #[test]
    fn makes_json() {
        let list = [Some(vec![Some(1), None]), None, Some(vec![])];
        let list = ListArray::from_iter_primitive::<Int32Type, _, _>(list);
        assert_eq!(texts(list), ["[1, null]", "", "[]"]);

        let object = StructArray::from(vec![
            (
                Arc::new(Field::new("a\"b", DataType::Utf8, true)),
                Arc::new(StringArray::from(vec!["é\\\n\u{1}"])) as ArrayRef,
            ),
            (
                Arc::new(Field::new("x", DataType::Float64, true)),
                Arc::new(Float64Array::from(vec![f64::INFINITY])),
            ),
        ]);
        let [text] = &texts(object)[..] else {
            panic!("one row");
        };
        assert_eq!(text, r#"{"a\"b": "é\\\n\u0001", "x": "inf"}"#);
        assert!(serde_json::from_str::<serde_json::Value>(text).is_ok());
    }
}
