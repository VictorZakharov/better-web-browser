//! RFC 6265 cookie-date parsing, which is deliberately more permissive than HTTP-date parsing.

use std::time::{Duration, SystemTime, UNIX_EPOCH};
use time::{Date, Month};

pub(super) fn parse_cookie_date(input: &str) -> Option<SystemTime> {
    let mut fields = Fields::default();
    for token in input
        .split(is_date_delimiter)
        .filter(|token| !token.is_empty())
    {
        fields.accept(token);
    }

    let year = full_year(fields.year?);
    let (hour, minute, second) = fields.time?;
    if year < 1601 || !is_clock_time(hour, minute, second) {
        return None;
    }
    let timestamp = Date::from_calendar_date(year, fields.month?, fields.day?)
        .ok()?
        .with_hms(hour, minute, second)
        .ok()?
        .assume_utc()
        .unix_timestamp();
    if timestamp >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(timestamp as u64))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(timestamp.unsigned_abs()))
    }
}

/// The first token of each kind, as RFC 6265 section 5.1.1 collects them.
#[derive(Default)]
struct Fields {
    time: Option<(u8, u8, u8)>,
    day: Option<u8>,
    month: Option<Month>,
    year: Option<i32>,
}

impl Fields {
    fn accept(&mut self, token: &str) {
        if self.time.is_none()
            && let Some(time) = parse_time(token)
        {
            self.time = Some(time);
            return;
        }
        if self.day.is_none()
            && token.len() <= 2
            && let Ok(value) = token.parse::<u8>()
        {
            self.day = Some(value);
            return;
        }
        if self.month.is_none()
            && let Some(value) = parse_month(token)
        {
            self.month = Some(value);
            return;
        }
        if self.year.is_none() && is_year(token) {
            self.year = token.parse::<i32>().ok();
        }
    }
}

fn is_year(token: &str) -> bool {
    (2..=4).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_digit())
}

fn full_year(year: i32) -> i32 {
    match year {
        70..=99 => year + 1900,
        0..=69 => year + 2000,
        _ => year,
    }
}

fn is_clock_time(hour: u8, minute: u8, second: u8) -> bool {
    hour <= 23 && minute <= 59 && second <= 59
}

fn parse_time(token: &str) -> Option<(u8, u8, u8)> {
    let mut fields = token.split(':');
    let hour = parse_one_or_two_digits(fields.next()?)?;
    let minute = parse_one_or_two_digits(fields.next()?)?;
    let second = parse_one_or_two_digits(fields.next()?)?;
    fields.next().is_none().then_some((hour, minute, second))
}

fn parse_one_or_two_digits(value: &str) -> Option<u8> {
    (!value.is_empty() && value.len() <= 2 && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.parse().ok())?
}

fn parse_month(token: &str) -> Option<Month> {
    let prefix = token.get(..3)?.to_ascii_lowercase();
    Some(match prefix.as_str() {
        "jan" => Month::January,
        "feb" => Month::February,
        "mar" => Month::March,
        "apr" => Month::April,
        "may" => Month::May,
        "jun" => Month::June,
        "jul" => Month::July,
        "aug" => Month::August,
        "sep" => Month::September,
        "oct" => Month::October,
        "nov" => Month::November,
        "dec" => Month::December,
        _ => return None,
    })
}

fn is_date_delimiter(character: char) -> bool {
    matches!(character as u32, 0x09 | 0x20..=0x2f | 0x3b..=0x40 | 0x5b..=0x60 | 0x7b..=0x7e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_legacy_cookie_date_tokens_and_rejects_invalid_dates() {
        assert_eq!(
            parse_cookie_date("Wed, 21 Oct 2015 07:28:00 GMT")
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            1_445_412_480
        );
        assert!(parse_cookie_date("Wed Oct 21 07:28:00 15").is_some());
        assert!(parse_cookie_date("32 Oct 2015 07:28:00 GMT").is_none());
        assert!(parse_cookie_date("21 Oct 1500 07:28:00 GMT").is_none());
    }
}
