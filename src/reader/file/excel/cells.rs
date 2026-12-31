use calamine::{Data, ExcelDateTime};

/// Turns a cell into the text that you see in Excel.
pub fn cell_text(cell: Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(text) => text,
        Data::Int(number) => number.to_string(),
        Data::Float(number) => number_text(number),
        Data::Bool(value) => value.to_string(),
        Data::DateTime(date) => date_text(&date),
        Data::DateTimeIso(text) => text.replacen('T', " ", 1),
        Data::DurationIso(text) => text,
        Data::Error(error) => error.to_string(), // like #N/A
    }
}

/// Excel stores 0.3 as 0.30000000000000004, but it only shows 15 digits.
fn number_text(number: f64) -> String {
    let rounded = format!("{number:.14e}").parse().unwrap_or(number);
    // -0 is only a number format
    if rounded == 0.0 {
        return "0".to_string();
    }
    rounded.to_string()
}

/// Excel stores dates as the number of days since 1900.
fn date_text(date: &ExcelDateTime) -> String {
    const DAY: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
    let days = date.as_f64();

    // 27:30 hours of work, or a time without a date
    if date.is_duration() || (0.0..1.0).contains(&days) {
        let total = (days.abs() * DAY).round() as u64;
        let sign = if days < 0.0 { "-" } else { "" };
        let (seconds, millis) = (total / 1000, total % 1000);
        let hours = seconds / 3600;
        let time = clock(hours, seconds / 60 % 60, seconds % 60, millis);
        return format!("{sign}{time}");
    }
    if days < 0.0 {
        return number_text(days); // Excel has no dates before 1900
    }

    let (year, month, day, hour, minute, second, millis) = date.to_ymd_hms_milli();
    let date = format!("{year:04}-{month:02}-{day:02}");
    if (hour, minute, second, millis) == (0, 0, 0, 0) {
        return date;
    }
    let time = clock(hour.into(), minute.into(), second.into(), millis.into());
    format!("{date} {time}")
}

fn clock(hours: u64, minutes: u64, seconds: u64, millis: u64) -> String {
    let time = format!("{hours:02}:{minutes:02}:{seconds:02}");
    if millis == 0 {
        time
    } else {
        format!("{time}.{millis:03}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::ExcelDateTimeType::{DateTime, TimeDelta};

    #[test]
    fn numbers_look_like_in_excel() {
        for (number, text) in [
            (1.0, "1"),
            (-2.5, "-2.5"),
            (0.1 + 0.2, "0.3"),
            (123456789012345.0, "123456789012345"),
            (0.00001, "0.00001"),
            (-0.0, "0"),
        ] {
            assert_eq!(cell_text(Data::Float(number)), text);
        }
        assert_eq!(cell_text(Data::Bool(true)), "true");
    }

    #[test]
    fn dates_and_times() {
        let text = |days, kind| date_text(&ExcelDateTime::new(days, kind, false));
        assert_eq!(text(45943.0, DateTime), "2025-10-13");
        assert_eq!(text(45943.5, DateTime), "2025-10-13 12:00:00");
        assert_eq!(text(0.75, DateTime), "18:00:00");
        assert_eq!(text(1.5, TimeDelta), "36:00:00");
        assert_eq!(text(-3.0, DateTime), "-3");
    }
}
