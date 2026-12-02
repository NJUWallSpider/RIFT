//! Number and time formatting shared by the display.

/// Objective values with thin-space thousands grouping and trimmed decimals.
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

/// Short axis labels.
pub fn compact(value: f64) -> String {
    let magnitude = value.abs();
    if value == 0.0 {
        "0".into()
    } else if !(1e-3..1e12).contains(&magnitude) {
        format!("{value:.2e}")
    } else if magnitude >= 1e9 {
        format!("{:.2}G", value / 1e9)
    } else if magnitude >= 1e6 {
        format!("{:.2}M", value / 1e6)
    } else if magnitude >= 1e4 {
        format!("{:.1}k", value / 1e3)
    } else if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        let text = format!("{value:.3}");
        text.trim_end_matches('0').trim_end_matches('.').into()
    }
}

pub fn percent(gap: f64) -> String {
    let p = gap * 100.0;
    if p == 0.0 {
        "0 %".into()
    } else if p >= 100.0 {
        format!("{p:.0} %")
    } else if p >= 1.0 {
        format!("{p:.2} %")
    } else if p >= 0.01 {
        format!("{p:.3} %")
    } else {
        format!("{p:.1e} %")
    }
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
    if count >= 1_000_000 {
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
        assert_eq!(percent(0.0031), "0.310 %");
        assert_eq!(percent(0.25), "25.00 %");
        assert_eq!(compact(48_200.0), "48.2k");
        assert_eq!(span(192_000), "3 m 12 s");
        assert_eq!(clock(3_725_000), "1:02:05");
    }
}
