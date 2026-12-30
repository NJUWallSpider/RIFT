//! Number and time formatting shared by the display.

/// Shorten to terminal cells without leaving a partial value unmarked.
pub(super) fn clipped(text: &str, width: usize) -> String {
    use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
    if text.width() <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut remaining = width - 1;
    let mut out = String::new();
    for c in text.chars() {
        let Some(left) = remaining.checked_sub(c.width().unwrap_or(0)) else {
            break;
        };
        remaining = left;
        out.push(c);
    }
    out.push('…');
    out
}

/// Objective values with comma thousands grouping and trimmed decimals.
pub fn value(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if !(1e-3..1e12).contains(&value.abs()) {
        return format!("{value:.4e}");
    }
    let decimals = if value.abs() >= 1e6 {
        2
    } else if value.abs() >= 1.0 {
        4
    } else {
        6
    };
    let text = format!("{value:.decimals$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    };
    group(&text)
}

fn group(text: &str) -> String {
    let (sign, rest) = text
        .strip_prefix('-')
        .map_or(("", text), |rest| ("-", rest));
    let (integer, fraction) = rest
        .split_once('.')
        .map_or((rest, None), |(i, f)| (i, Some(f)));
    let mut grouped = String::new();
    for (index, digit) in integer.chars().enumerate() {
        if index > 0 && (integer.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped}.{fraction}"),
        None => format!("{sign}{grouped}"),
    }
}

pub fn percent(gap: f64) -> String {
    let p = gap * 100.0;
    if p > 0.0 && !(0.001..1e7).contains(&p) {
        return format!("{p:.2e}%");
    }
    let precision = if p >= 100. {
        1
    } else if p >= 1. {
        2
    } else {
        4
    };
    let number = format!("{p:.precision$}");
    format!("{}%", number.trim_end_matches('0').trim_end_matches('.'))
}

pub fn clock(milliseconds: u64) -> String {
    let seconds = milliseconds / 1_000;
    if seconds >= 3_600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3_600,
            (seconds / 60) % 60,
            seconds % 60
        )
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

/// Human spans such as `8.4 s`, `3 m 12 s`, `1 h 04 m`.
pub fn span(milliseconds: u64) -> String {
    let seconds = milliseconds / 1_000;
    if milliseconds < 10_000 {
        format!("{:.1} s", milliseconds as f64 / 1_000.0)
    } else if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3_600 {
        format!("{} m {:02} s", seconds / 60, seconds % 60)
    } else {
        format!("{} h {:02} m", seconds / 3_600, (seconds / 60) % 60)
    }
}

pub fn tokens(count: u64) -> String {
    if count == 0 {
        "—".into()
    } else if count >= 1_000_000 {
        format!("{:.2}M", count as f64 / 1e6)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1e3)
    } else {
        count.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_grouped_and_trimmed() {
        assert_eq!(value(4.0), "4");
        assert_eq!(value(-1234567.891), "-1,234,567.89");
        assert_eq!(value(4015.25), "4,015.25");
        assert_eq!(value(0.000_25), "2.5000e-4");
        assert_eq!(percent(0.0031), "0.31%");
        assert_eq!(percent(0.25), "25%");
        assert_eq!(percent(1.), "100%");
        assert_eq!(percent(0.), "0%");
        assert_eq!(percent(0.0001), "0.01%");
        assert_eq!(percent(0.0000001), "1.00e-5%");
        assert_eq!(span(192_000), "3 m 12 s");
        assert_eq!(clock(3_725_000), "1:02:05");
    }
}
