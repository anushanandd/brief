//! Calendar rules shared by forecasts, statements, and benefit windows. Dates are plain
//! calendar days; an instant becomes a day only through an explicit `Zone`.
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc, Weekday};

use crate::finance_contract::Transaction;

/// Converts an instant to the calendar day observed in one place.
pub trait Zone {
    fn date(&self, instant: DateTime<Utc>) -> NaiveDate;
}

/// The Mac's configured time zone.
pub struct LocalZone;

impl Zone for LocalZone {
    fn date(&self, instant: DateTime<Utc>) -> NaiveDate {
        instant.with_timezone(&chrono::Local).date_naive()
    }
}

/// A named IANA time zone, with its daylight-saving rules from the time zone database. Benefit
/// terms name the zone a credit resets in; the market's day is New York's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NamedZone(chrono_tz::Tz);

#[allow(non_upper_case_globals)]
impl NamedZone {
    pub const NewYork: Self = Self(chrono_tz::America::New_York);
    #[cfg(test)]
    pub const Utc: Self = Self(chrono_tz::UTC);
    #[cfg(test)]
    pub const Honolulu: Self = Self(chrono_tz::Pacific::Honolulu);
    #[cfg(test)]
    pub const Chicago: Self = Self(chrono_tz::America::Chicago);
    #[cfg(test)]
    pub const LosAngeles: Self = Self(chrono_tz::America::Los_Angeles);

    /// Any IANA zone name, such as `America/Phoenix`.
    pub fn parse(name: &str) -> Option<Self> {
        name.parse::<chrono_tz::Tz>().ok().map(Self)
    }

    /// The wall-clock time in this zone at `instant`.
    pub fn local(self, instant: DateTime<Utc>) -> chrono::NaiveDateTime {
        instant.with_timezone(&self.0).naive_local()
    }

    /// The instant this zone's clock reads `local`. A time skipped when clocks spring forward
    /// reads as the hour after; a repeated one, as its first occurrence.
    pub fn instant(self, local: chrono::NaiveDateTime) -> DateTime<Utc> {
        use chrono::{LocalResult, TimeZone};
        match self.0.from_local_datetime(&local) {
            LocalResult::Single(at) | LocalResult::Ambiguous(at, _) => at.to_utc(),
            LocalResult::None => self.instant(local + Duration::hours(1)),
        }
    }
}

impl Zone for NamedZone {
    fn date(&self, instant: DateTime<Utc>) -> NaiveDate {
        self.local(instant).date()
    }
}

pub fn nth_weekday(year: i32, month: u32, weekday: Weekday, occurrence: u32) -> NaiveDate {
    NaiveDate::from_weekday_of_month_opt(year, month, weekday, occurrence as u8)
        .expect("every month has the first four weekdays")
}

pub fn last_weekday(year: i32, month: u32, weekday: Weekday) -> NaiveDate {
    let mut date = month_end(year, month);
    while date.weekday() != weekday {
        date = date.pred_opt().expect("date in range");
    }
    date
}

pub fn month_end(year: i32, month: u32) -> NaiveDate {
    first_of_month(year, month as i64 + 1)
        .pred_opt()
        .expect("date in range")
}

/// The first day of a month; `month` may overflow or underflow the year.
pub fn first_of_month(year: i32, month: i64) -> NaiveDate {
    let index = year as i64 * 12 + month - 1;
    NaiveDate::from_ymd_opt(
        index.div_euclid(12) as i32,
        index.rem_euclid(12) as u32 + 1,
        1,
    )
    .expect("date in range")
}

pub fn add_months_first(date: NaiveDate, months: i64) -> NaiveDate {
    first_of_month(date.year(), date.month() as i64 + months)
}

pub fn is_month_end(date: NaiveDate) -> bool {
    date.succ_opt()
        .is_some_and(|next| next.month() != date.month())
}

pub fn month_index(date: NaiveDate) -> i64 {
    date.year() as i64 * 12 + date.month0() as i64
}

pub fn days_between(left: NaiveDate, right: NaiveDate) -> i64 {
    (right - left).num_days()
}

/// A fixed-date holiday as the Federal Reserve observes it: on a Sunday, the Monday after; on a
/// Saturday, not at all, since banks open the Friday before.
fn observed(year: i32, month: u32, day: u32) -> Option<NaiveDate> {
    let date = NaiveDate::from_ymd_opt(year, month, day).expect("fixed holiday");
    match date.weekday() {
        Weekday::Sat => None,
        Weekday::Sun => date.succ_opt(),
        _ => Some(date),
    }
}

/// U.S. federal holidays as observed by banks scheduling ACH settlement.
pub fn is_federal_holiday(date: NaiveDate) -> bool {
    let year = date.year();
    let mut holidays = vec![
        nth_weekday(year, 1, Weekday::Mon, 3),
        nth_weekday(year, 2, Weekday::Mon, 3),
        last_weekday(year, 5, Weekday::Mon),
        nth_weekday(year, 9, Weekday::Mon, 1),
        nth_weekday(year, 10, Weekday::Mon, 2),
        nth_weekday(year, 11, Weekday::Thu, 4),
    ];
    holidays.extend(
        [(1, 1), (7, 4), (11, 11), (12, 25)]
            .into_iter()
            .filter_map(|(month, day)| observed(year, month, day)),
    );
    if year >= 2021 {
        holidays.extend(observed(year, 6, 19));
    }
    holidays.contains(&date)
}

pub fn is_business_day(date: NaiveDate) -> bool {
    !matches!(date.weekday(), Weekday::Sat | Weekday::Sun) && !is_federal_holiday(date)
}

/// Business days after `left` through `right`, counting no further than six.
pub fn business_days_after(left: NaiveDate, right: NaiveDate) -> u32 {
    let mut days = 0;
    let mut date = left;
    while days <= 5 {
        date = date.succ_opt().expect("date in range");
        if date > right {
            break;
        }
        if is_business_day(date) {
            days += 1;
        }
    }
    days
}

pub fn shift_to_business_day(mut date: NaiveDate, direction: i64) -> NaiveDate {
    while !is_business_day(date) {
        date += Duration::days(direction);
    }
    date
}

pub fn iso(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

/// `Sep 5`
pub fn short_label(date: NaiveDate) -> String {
    date.format("%b %-d").to_string()
}

/// `Sep 5, 2026`
pub fn long_label(date: NaiveDate) -> String {
    date.format("%b %-d, %Y").to_string()
}

/// The year, month, and day digits of a `YYYY-MM-DD` that starts `value`.
fn iso_fields(value: &str) -> Option<(i32, u32, u32)> {
    let bytes = value.as_bytes().get(..10)?;
    let number = |range: std::ops::Range<usize>| {
        bytes[range].iter().try_fold(0, |number, &byte| {
            byte.is_ascii_digit()
                .then(|| number * 10 + u32::from(byte - b'0'))
        })
    };
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    Some((number(0..4)? as i32, number(5..7)?, number(8..10)?))
}

/// `NaiveDate::parse_from_str(value, "%Y-%m-%d")`, without chrono's format parser for the
/// padded dates nearly every record writes.
pub fn parse_date(value: &str) -> Option<NaiveDate> {
    match iso_fields(value).filter(|_| value.len() == 10) {
        Some((year, month, day)) => NaiveDate::from_ymd_opt(year, month, day),
        // Chrono also reads unpadded fields and signed years.
        None => NaiveDate::parse_from_str(value, "%Y-%m-%d").ok(),
    }
}

/// An ISO instant or date; a date alone is its UTC midnight.
pub fn parse_instant(value: &str) -> Option<DateTime<Utc>> {
    if let Ok(instant) = DateTime::parse_from_rfc3339(value) {
        return Some(instant.with_timezone(&Utc));
    }
    if value.len() == 10 {
        if let Some(date) = parse_date(value) {
            return Some(date.and_hms_opt(0, 0, 0)?.and_utc());
        }
    }
    None
}

/// The calendar day of an ISO reference in a zone.
pub fn calendar_date(reference: &str, zone: &dyn Zone) -> Option<NaiveDate> {
    parse_instant(reference).map(|instant| zone.date(instant))
}

/// A transaction's calendar day: an ISO date as written, or an RFC 2822 instant's UTC day.
pub fn transaction_date(value: &str) -> Option<NaiveDate> {
    if let Some((year, month, day)) = iso_fields(value) {
        return NaiveDate::from_ymd_opt(year, month, day);
    }
    DateTime::parse_from_rfc2822(value)
        .ok()
        .map(|instant| instant.with_timezone(&Utc).date_naive())
}

/// Which day a transaction belongs to (decision 0029): a month, like the ledger, counts a
/// purchase on the day it was made; a card's statement cycle counts it on the day it posted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    Made,
    Posted,
}

impl Basis {
    pub fn day(self, transaction: &Transaction) -> Option<NaiveDate> {
        transaction_date(match self {
            Self::Made => &transaction.date,
            Self::Posted => transaction.posted_date(),
        })
    }
}

/// Posted transactions dated through `today`, oldest first, and by id within a day.
pub fn posted_through(
    transactions: &[Transaction],
    today: NaiveDate,
) -> Vec<(NaiveDate, &Transaction)> {
    dated_through(
        transactions
            .iter()
            .filter(|transaction| !transaction.pending),
        Basis::Posted,
        today,
    )
}

/// Every transaction made by `today`, pending or posted, on the day it was made, oldest first.
pub fn made_through(
    transactions: &[Transaction],
    today: NaiveDate,
) -> Vec<(NaiveDate, &Transaction)> {
    dated_through(transactions.iter(), Basis::Made, today)
}

fn dated_through<'a>(
    transactions: impl Iterator<Item = &'a Transaction>,
    basis: Basis,
    today: NaiveDate,
) -> Vec<(NaiveDate, &'a Transaction)> {
    let mut dated = transactions
        .filter_map(|transaction| {
            let day = basis.day(transaction)?;
            (day <= today).then_some((day, transaction))
        })
        .collect::<Vec<_>>();
    dated.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.id.cmp(&right.1.id))
    });
    dated
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use regex::Regex;

    use super::*;

    fn date(value: &str) -> NaiveDate {
        NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn named_zones_follow_us_daylight_saving_boundaries() {
        let instant = |value: &str| DateTime::parse_from_rfc3339(value).unwrap().to_utc();
        let chicago = NamedZone::Chicago;
        // 05:30 UTC is 23:30 CST (Jan) but 00:30 CDT (Jul).
        assert_eq!(
            chicago.date(instant("2026-01-02T05:30:00Z")),
            date("2026-01-01")
        );
        assert_eq!(
            chicago.date(instant("2026-07-02T05:30:00Z")),
            date("2026-07-02")
        );
        // Daylight time begins at 08:00 UTC on 2026-03-08 in Chicago.
        assert_eq!(
            chicago.date(instant("2026-03-09T05:30:00Z")),
            date("2026-03-09")
        );
        assert_eq!(
            NamedZone::Honolulu.date(instant("2026-01-01T09:59:00Z")),
            date("2025-12-31")
        );
        assert_eq!(
            NamedZone::LosAngeles.date(instant("2026-11-01T07:30:00Z")),
            date("2026-11-01")
        );
        // Any IANA zone parses, including Arizona's, which keeps standard time all year.
        let phoenix = NamedZone::parse("America/Phoenix").unwrap();
        assert_eq!(
            phoenix.date(instant("2026-07-02T06:30:00Z")),
            date("2026-07-01")
        );
        assert!(NamedZone::parse("Etc/UTC").is_some());
        assert!(NamedZone::parse("Mars/Olympus_Mons").is_none());
    }

    #[test]
    fn local_times_skipped_or_repeated_by_daylight_saving_still_name_an_instant() {
        let new_york = NamedZone::NewYork;
        let local =
            |value: &str| chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M").unwrap();
        let instant = |value: &str| DateTime::parse_from_rfc3339(value).unwrap().to_utc();
        // 2:30 a.m. on 2026-03-08 never happens in New York; it reads as 3:30 a.m. EDT.
        assert_eq!(
            new_york.instant(local("2026-03-08 02:30")),
            instant("2026-03-08T07:30:00Z")
        );
        // 1:30 a.m. on 2026-11-01 happens twice; the first is still daylight time.
        assert_eq!(
            new_york.instant(local("2026-11-01 01:30")),
            instant("2026-11-01T05:30:00Z")
        );
        assert_eq!(
            new_york.local(instant("2026-11-01T06:30:00Z")),
            local("2026-11-01 01:30")
        );
    }

    #[test]
    fn holidays_and_business_days_match_bank_schedules() {
        // July 4, 2026 and Jan 1, 2028 fall on a Saturday, and banks open the Friday before.
        assert!(!is_federal_holiday(date("2026-07-03")));
        assert!(!is_federal_holiday(date("2027-12-31")));
        // Christmas 2022 fell on a Sunday, so the Monday after was the holiday.
        assert!(is_federal_holiday(date("2022-12-26")));
        assert!(is_federal_holiday(date("2026-11-26")));
        assert!(!is_business_day(date("2026-09-07")));
        assert_eq!(
            shift_to_business_day(date("2026-09-05"), 1),
            date("2026-09-08")
        );
        assert_eq!(
            shift_to_business_day(date("2026-09-07"), -1),
            date("2026-09-04")
        );
        assert_eq!(
            business_days_after(date("2026-09-04"), date("2026-09-08")),
            1
        );
    }

    #[test]
    fn transaction_dates_are_iso_or_rfc_2822_days_only() {
        assert_eq!(
            transaction_date("2026-09-01T10:00:00Z"),
            Some(date("2026-09-01"))
        );
        assert_eq!(
            transaction_date("Tue, 1 Sep 2026 23:30:00 -0700"),
            Some(date("2026-09-02"))
        );
        // A month and day without a year names no particular day.
        assert_eq!(transaction_date("Dec 31"), None);
        assert_eq!(parse_instant("Aug 21"), None);
        assert_eq!(transaction_date("unknown"), None);
    }

    /// What `transaction_date` was before the byte-level reader, kept to compare against.
    static ISO_PREFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}").expect("valid pattern"));

    fn regex_transaction_date(value: &str) -> Option<NaiveDate> {
        if ISO_PREFIX.is_match(value) {
            return NaiveDate::parse_from_str(&value[..10], "%Y-%m-%d").ok();
        }
        DateTime::parse_from_rfc2822(value)
            .ok()
            .map(|instant| instant.with_timezone(&Utc).date_naive())
    }

    /// Fixed cases, then a few thousand strings near the ISO and RFC 2822 shapes.
    fn date_inputs() -> Vec<String> {
        let mut inputs = [
            "2026-09-16",
            "2026-09-16T10:00:00Z",
            "2026-09-16 10:00",
            "2026-09-16x",
            "2024-02-29",
            "2026-02-29",
            "2026-02-30",
            "2026-13-01",
            "2026-00-10",
            "2026-01-00",
            "0000-01-01",
            "9999-12-31",
            "2026-9-16",
            "2026-09-6",
            "2026-09-1 ",
            "2026- 9-16",
            " 2026-09-16",
            "+2026-09-16",
            "-2026-09-16",
            "20260916",
            "2026/09/16",
            "2026-09",
            "2026-09-1",
            "",
            "-",
            "Dec 31",
            "unknown",
            "Tue, 1 Sep 2026 23:30:00 -0700",
            "1 Sep 2026 10:00:00 +0000",
            "Wed, 31 Feb 2026 10:00:00 +0000",
        ]
        .map(str::to_owned)
        .to_vec();
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % bound as u64) as usize
        };
        let alphabet = b"0123456789--- T:+Z,SepTueDec";
        for _ in 0..4000 {
            let mut text = match next(3) {
                0 => format!("{:04}-{:02}-{:02}", next(10_000), next(15), next(34)),
                1 => format!("{} Sep 2026 1{}:00:00 -0{}00", next(40), next(10), next(10)),
                _ => String::new(),
            };
            for _ in 0..next(12) {
                let at = next(text.len() + 1);
                text.insert(at, alphabet[next(alphabet.len())] as char);
            }
            if next(4) == 0 && !text.is_empty() {
                text.truncate(next(text.len()));
            }
            inputs.push(text);
        }
        inputs
    }

    #[test]
    fn byte_level_dates_read_like_the_regex_and_chrono() {
        let mut read = 0;
        for input in date_inputs() {
            assert_eq!(
                transaction_date(&input),
                regex_transaction_date(&input),
                "{input:?}"
            );
            assert_eq!(
                parse_date(&input),
                NaiveDate::parse_from_str(&input, "%Y-%m-%d").ok(),
                "{input:?}"
            );
            read += usize::from(transaction_date(&input).is_some());
        }
        assert!(read > 100, "{read}");
        assert_eq!(transaction_date("2026-9-16"), None);
        assert_eq!(parse_date("2026-9-16"), Some(date("2026-09-16")));
    }
}
