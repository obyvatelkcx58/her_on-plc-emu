use std::fmt;

use crate::value::Value;

/// The milliseconds of a day.
pub(crate) const DAY_MS: i64 = 86_400_000;

/// The nanoseconds of a millisecond.
pub(crate) const MS_NS: i64 = 1_000_000;

/// The nanoseconds of a second.
pub(crate) const SECOND_NS: i64 = 1_000_000_000;

/// What a value of time counts: the length of a span, the time to a date, the time since
/// midnight, or the time since the start of 1970.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Clock {
    Span,
    Date,
    Tod,
    Moment,
}

/// The value of time of so many nanoseconds, kept in them or in milliseconds: a span comes to
/// the nearest one, and of a moment the rest is dropped.
pub(super) fn timed(clock: Clock, ns: i128, long: bool) -> Result<Value, String> {
    let (ms, day) = (i128::from(MS_NS), i128::from(DAY_MS) * i128::from(MS_NS));
    let count = match clock {
        Clock::Span if long => ns,
        Clock::Span => (ns + ms / 2 * ns.signum()) / ms,
        Clock::Date => ns.div_euclid(day) * i128::from(DAY_MS),
        Clock::Tod if long => ns.rem_euclid(day),
        Clock::Tod => ns.rem_euclid(day) / ms,
        Clock::Moment if long => ns,
        Clock::Moment => ns.div_euclid(ms),
    };
    let count = i64::try_from(count)
        .map_err(|_| "a time too long for nanoseconds: they reach some 292 years".to_string())?;
    Ok(match (clock, long) {
        (Clock::Span, true) => Value::LTime(count),
        (Clock::Span, false) => Value::Time(count),
        (Clock::Date, _) => Value::Date(count),
        (Clock::Tod, true) => Value::LTod(count),
        (Clock::Tod, false) => Value::Tod(count),
        (Clock::Moment, true) => Value::LDt(count),
        (Clock::Moment, false) => Value::Dt(count),
    })
}

/// The milliseconds from the start of 1970 to the midnight of a day of the calendar, if there
/// is such a day.
pub(crate) fn date_of(year: i64, month: i64, day: i64) -> Option<i64> {
    let past = usize::try_from(month).ok()?.checked_sub(1)?;
    let months = months(year);
    if !(1..=9999).contains(&year) || !(1..=*months.get(past)?).contains(&day) {
        return None;
    }
    let days = new_year(year) + months[..past].iter().sum::<i64>() + day - 1;
    Some(days * DAY_MS)
}

/// The year, the month and the day `ms` from the start of 1970 falls on.
pub(crate) fn date_parts(ms: i64) -> [i64; 3] {
    let days = ms.div_euclid(DAY_MS);
    // 400 years have 146097 days: by their average, this is the year or the one beside it.
    let mut year = 1970 + (days * 400).div_euclid(146_097);
    while new_year(year) > days {
        year -= 1;
    }
    while new_year(year + 1) <= days {
        year += 1;
    }
    let (mut month, mut day) = (1, days - new_year(year) + 1);
    for length in months(year) {
        if day <= length {
            break;
        }
        day -= length;
        month += 1;
    }
    [year, month, day]
}

/// How many days each month of a year has.
fn months(year: i64) -> [i64; 12] {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let february = if leap { 29 } else { 28 };
    [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

/// The days from the start of 1970 to that of a year.
fn new_year(year: i64) -> i64 {
    let past = year - 1;
    let leap_days = past.div_euclid(4) - past.div_euclid(100) + past.div_euclid(400);
    // The year 1970 starts 719162 days after the year 1.
    past * 365 + leap_days - 719_162
}

/// The milliseconds since midnight of a time of day, if there is such a time.
pub(crate) fn tod_of(hour: i64, minute: i64, second: i64, ms: i64) -> Option<i64> {
    let fits = (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..60).contains(&second)
        && (0..1000).contains(&ms);
    fits.then(|| hour * 3_600_000 + minute * 60_000 + second * 1000 + ms)
}

/// The hour, the minute, the second and the millisecond of `ms` since midnight.
pub(crate) fn tod_parts(ms: i64) -> [i64; 4] {
    [ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000]
}

/// `2026-12-16` as the milliseconds to its midnight.
fn parse_date(text: &str) -> Option<i64> {
    let mut parts = text.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    date_of(year, month, day)
}

/// `14:30:00` or `14:30:00.25` as the nanoseconds since midnight.
fn parse_tod(text: &str) -> Option<i64> {
    let mut parts = text.splitn(3, ':');
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    let (seconds, rest) = seconds.split_once('.').unwrap_or((seconds, "0"));
    let digits = |part: &&str| part.bytes().all(|b| b.is_ascii_digit()) && !part.is_empty();
    if ![hours, minutes, seconds, rest].iter().all(digits) {
        return None;
    }
    let number = |part: &str| part.parse::<i64>().ok();
    let rest: String = rest.chars().chain(std::iter::repeat('0')).take(9).collect();
    let ms = tod_of(number(hours)?, number(minutes)?, number(seconds)?, 0)?;
    Some(ms * MS_NS + number(&rest)?)
}

/// `2026-12-16-14:30:00` as the nanoseconds since the start of 1970.
fn parse_dt(text: &str) -> Option<i128> {
    let (date, tod) = text.split_at_checked(text.rfind('-')?)?;
    let date = i128::from(parse_date(date)?) * i128::from(MS_NS);
    Some(date + i128::from(parse_tod(&tod[1..])?))
}

/// What comes after the `#` of a literal of dates, for the word before it: `D#2026-12-16`,
/// `TOD#14:30:00`, `DT#2026-12-16-14:30:00`, and their long and `L` names. `None` when the
/// word is not of dates; an error when what follows is no such date or time.
///
/// What has a part of a millisecond is of the `L` type, whichever the word is.
pub fn date_literal(word: &str, text: &str) -> Option<Result<Value, String>> {
    let text = text.replace('_', "");
    let long = word.starts_with('L');
    let precise = |clock: Clock, ns: i128| {
        timed(clock, ns, long || ns % i128::from(MS_NS) != 0).map_err(|e| format!("{text}: {e}"))
    };
    let (value, like) = match word {
        "D" | "DATE" | "LD" | "LDATE" => (
            parse_date(&text).map(|ms| Ok(Value::Date(ms))),
            "D#2026-12-16",
        ),
        "TOD" | "TIME_OF_DAY" | "LTOD" | "LTIME_OF_DAY" => (
            parse_tod(&text).map(|ns| precise(Clock::Tod, ns.into())),
            "TOD#14:30:00",
        ),
        "DT" | "DATE_AND_TIME" | "LDT" | "LDATE_AND_TIME" => (
            parse_dt(&text).map(|ns| precise(Clock::Moment, ns)),
            "DT#2026-12-16-14:30:00",
        ),
        _ => return None,
    };
    Some(value.unwrap_or_else(|| Err(format!("{word}#{text} is not a literal such as {like}"))))
}

/// A duration of so many nanoseconds as a literal has it: an `LTIME` where it is said to be one
/// or has a part of a millisecond, or else a `TIME`.
pub(crate) fn duration(ns: i128, long: bool) -> Result<Value, String> {
    timed(Clock::Span, ns, long || ns % i128::from(MS_NS) != 0)
}

/// `14:30:00`, and the rest of the second when there is one, in so many digits.
pub(super) fn write_tod(
    f: &mut fmt::Formatter<'_>,
    ms: i64,
    rest: i64,
    digits: usize,
) -> fmt::Result {
    let [hours, minutes, seconds, _] = tod_parts(ms);
    write!(f, "{hours:02}:{minutes:02}:{seconds:02}")?;
    match rest {
        0 => Ok(()),
        rest => write!(f, ".{rest:0digits$}"),
    }
}

/// `2026-12-16`, the day `ms` from the start of 1970 falls on.
pub(super) fn write_date(f: &mut fmt::Formatter<'_>, ms: i64) -> fmt::Result {
    let [year, month, day] = date_parts(ms);
    write!(f, "{year:04}-{month:02}-{day:02}")
}
