//! Clock readings as milliseconds and as UTC dates, without a date crate.

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `YYYY-MM-DD` in UTC.
pub fn date(ms: i64) -> String {
    let (y, m, d) = civil(ms.div_euclid(86_400_000));
    format!("{y:04}-{m:02}-{d:02}")
}

/// `YYYY-MM-DD HH:MM:SS` in UTC, for people (convention 6.5).
pub fn stamp(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let of_day = secs.rem_euclid(86_400);
    format!(
        "{} {:02}:{:02}:{:02}",
        date(ms),
        of_day / 3600,
        (of_day % 3600) / 60,
        of_day % 60
    )
}

/// RFC 3339 in UTC, `YYYY-MM-DDTHH:MM:SSZ`, for JSON (convention 6.5).
pub fn rfc3339(ms: i64) -> String {
    stamp(ms).replacen(' ', "T", 1) + "Z"
}

pub fn today() -> String {
    date(now_ms())
}

/// Year, month and day from days since 1970-01-01 (Howard Hinnant's
/// algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// The first millisecond of a `YYYY-MM-DD` day in UTC.
pub fn day_start(text: &str) -> Option<i64> {
    if !is_date(text) {
        return None;
    }
    let y: i64 = text[0..4].parse().ok()?;
    let m: i64 = text[5..7].parse().ok()?;
    let d: i64 = text[8..10].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Days since 1970-01-01, the inverse of `civil`.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let ms = days * 86_400_000;
    (date(ms) == text).then_some(ms)
}

/// True for a `YYYY-MM-DD` date.
pub fn is_date(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_utc_calendar_days() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_765_411_200_000), "2025-12-11");
        assert_eq!(stamp(1_765_411_200_000 + 3_723_000), "2025-12-11 01:02:03");
        assert_eq!(rfc3339(1_765_411_200_000 + 3_723_000), "2025-12-11T01:02:03Z");
        assert!(is_date("2026-12-11") && !is_date("2026-1-11"));
        assert_eq!(day_start("2025-12-11"), Some(1_765_411_200_000));
        assert_eq!(day_start("1970-01-01"), Some(0));
        assert_eq!(day_start("2024-02-29").map(date).as_deref(), Some("2024-02-29"));
        assert_eq!(day_start("2025-02-30"), None);
    }
}
