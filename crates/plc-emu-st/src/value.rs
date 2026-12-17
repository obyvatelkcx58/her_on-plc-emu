//! Values, types, and the arithmetic between them.

use std::{cmp::Ordering, fmt};

use crate::{
    ast::{BinOp, UnOp},
    builtins::StdFb,
};

/// A value a program holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `BOOL`.
    Bool(bool),
    /// Any integer or bit string, `SINT` to `ULINT` and `BYTE` to `LWORD`.
    Int(i64),
    /// A `ULINT` or an `LWORD` above `i64::MAX`, for which `Int` has no room. One that `Int` has
    /// room for is never a `Big`.
    Big(u64),
    /// `REAL` or `LREAL`.
    Real(f64),
    /// `TIME`, in milliseconds.
    Time(i64),
    /// `LTIME`, in nanoseconds.
    LTime(i64),
    /// `DATE`: the milliseconds from the start of 1970 to its midnight.
    Date(i64),
    /// `TIME_OF_DAY`: the milliseconds since midnight.
    Tod(i64),
    /// `LTIME_OF_DAY`: the nanoseconds since midnight.
    LTod(i64),
    /// `DATE_AND_TIME`: the milliseconds since the start of 1970.
    Dt(i64),
    /// `LDATE_AND_TIME`: the nanoseconds since the start of 1970.
    LDt(i64),
    /// `STRING` and its kin.
    Str(String),
    /// An array, its elements in order.
    Array(Vec<Value>),
    /// A structure or a function block instance: its members in the order they are declared.
    Record(Vec<Value>),
    /// `REF_TO` and its kin, and a variable of an interface: what it refers to, `None` for
    /// `NULL`. It means something only in the machine it is from.
    Ref(Option<Box<Reference>>),
}

/// What a reference refers to, in the machine it is from.
#[derive(Debug, Clone)]
pub struct Reference {
    pub(crate) to: Address,
    /// The call whose variable it refers to, which is there while that call lasts; 0 for a
    /// variable that stays.
    pub(crate) call: u64,
    /// The function block or class of the object there, which may extend the one the reference
    /// is declared with.
    pub(crate) class: Option<usize>,
    /// The cells of the array the variable is an element of, where a pointer may move; the
    /// elements themselves, when the array is the host's.
    pub(crate) range: (usize, usize),
    /// What an `ARRAY[*]` is connected to: the first index and the length of each dimension.
    pub(crate) bounds: Vec<(i64, usize)>,
}

impl PartialEq for Reference {
    fn eq(&self, other: &Reference) -> bool {
        self.to == other.to && self.call == other.call
    }
}

/// Where a variable lives.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Address {
    /// In a cell of the machine's memory.
    Cell(usize),
    /// Outside, by the host's number for it; the path leads to an element of an array.
    Host(u32, Vec<usize>),
}

impl Default for Value {
    fn default() -> Value {
        Value::Bool(false)
    }
}

/// To the nearest integer, halves away from zero; what is not a number is 0.
pub(crate) fn round(x: f64) -> i64 {
    if x.is_nan() { 0 } else { x.round() as i64 }
}

/// The milliseconds of a day.
pub(crate) const DAY_MS: i64 = 86_400_000;
/// The nanoseconds of a millisecond.
pub(crate) const MS_NS: i64 = 1_000_000;
/// The nanoseconds of a second.
pub(crate) const SECOND_NS: i64 = 1_000_000_000;

/// An integer of 64 bits without a sign, as a value.
pub(crate) fn unsigned(n: u64) -> Value {
    i64::try_from(n).map_or(Value::Big(n), Value::Int)
}

/// `n` as a value: what has no room in 64 bits wraps around.
pub(crate) fn whole(n: i128) -> Value {
    i64::try_from(n).map_or_else(|_| unsigned(n as u64), Value::Int)
}

/// `n` as an integer of so many bits holds it, as a value: what does not fit wraps around.
pub(crate) fn fit(n: i64, bits: u8, signed: bool) -> Value {
    match (bits, signed) {
        (64, false) => unsigned(n as u64),
        _ => Value::Int(wrap(n, bits, signed)),
    }
}

/// The integer nearest to a real number, halves away from zero; what is not a number is 0.
pub(crate) fn nearest(x: f64) -> Value {
    if x >= i64::MAX as f64 {
        unsigned(x.round() as u64)
    } else {
        Value::Int(round(x))
    }
}

/// What a value of time counts: the length of a span, the time to a date, the time since
/// midnight, or the time since the start of 1970.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clock {
    Span,
    Date,
    Tod,
    Moment,
}

/// The value of time of so many nanoseconds, kept in them or in milliseconds: a span comes to
/// the nearest one, and of a moment the rest is dropped.
fn timed(clock: Clock, ns: i128, long: bool) -> Result<Value, String> {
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
    Some(days_from_civil(year, month, day)? * DAY_MS)
}

/// The year, the month and the day `ms` from the start of 1970 falls on.
pub(crate) fn date_parts(ms: i64) -> [i64; 3] {
    let (year, month, day) = civil_from_days(ms.div_euclid(DAY_MS));
    [year, month, day]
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

/// The days from the start of 1970 to a day of the calendar, if there is such a day.
fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let length = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=9999).contains(&year) || !(1..=length).contains(&day) {
        return None;
    }
    // The year from March on: the leap day is its last one. 146097 days make 400 years.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

/// The year, month and day that lie `days` from the start of 1970.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let of_year = day_of_era - (365 * of_era + of_era / 4 - of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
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

/// `n` as an integer of so many bits holds it: what does not fit wraps around.
pub fn wrap(n: i64, bits: u8, signed: bool) -> i64 {
    if bits >= 64 {
        return n;
    }
    let mask = (1u64 << bits) - 1;
    let low = (n as u64) & mask;
    if signed && low >> (bits - 1) == 1 {
        (low | !mask) as i64
    } else {
        low as i64
    }
}

impl Value {
    /// What a message calls it.
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Bool(_) => "a BOOL",
            Value::Int(_) | Value::Big(_) => "an integer",
            Value::Real(_) => "a real number",
            Value::Time(_) | Value::LTime(_) => "a duration",
            Value::Date(_) => "a date",
            Value::Tod(_) | Value::LTod(_) => "a time of day",
            Value::Dt(_) | Value::LDt(_) => "a date and time",
            Value::Str(_) => "a string",
            Value::Array(_) => "an array",
            Value::Record(_) => "a structure",
            Value::Ref(_) => "a reference",
        }
    }

    /// As a number: a `BOOL` is 0 or 1, a `TIME` its milliseconds, an `LTIME` its nanoseconds.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Bool(b) => Some(f64::from(u8::from(*b))),
            Value::Int(n) | Value::Time(n) | Value::LTime(n) => Some(*n as f64),
            Value::Big(n) => Some(*n as f64),
            Value::Real(x) => Some(*x),
            _ => None,
        }
    }

    /// As an integer: a real number is rounded, and what is above `i64::MAX` is that.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Bool(b) => Some(i64::from(*b)),
            Value::Int(n) | Value::Time(n) | Value::LTime(n) => Some(*n),
            Value::Big(_) => Some(i64::MAX),
            Value::Real(x) => Some(round(*x)),
            _ => None,
        }
    }

    /// The 64 bits of an integer.
    pub fn bits(&self) -> Option<u64> {
        match self {
            Value::Int(n) => Some(*n as u64),
            Value::Big(n) => Some(*n),
            _ => None,
        }
    }

    /// As a condition: an integer is true when it is not 0.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Int(n) => Some(*n != 0),
            Value::Big(_) => Some(true),
            _ => None,
        }
    }

    /// What a value of time counts, how many of its units, and whether they are nanoseconds and
    /// not milliseconds.
    fn clock(&self) -> Option<(Clock, i64, bool)> {
        Some(match self {
            Value::Time(n) => (Clock::Span, *n, false),
            Value::LTime(n) => (Clock::Span, *n, true),
            Value::Date(n) => (Clock::Date, *n, false),
            Value::Tod(n) => (Clock::Tod, *n, false),
            Value::LTod(n) => (Clock::Tod, *n, true),
            Value::Dt(n) => (Clock::Moment, *n, false),
            Value::LDt(n) => (Clock::Moment, *n, true),
            _ => return None,
        })
    }

    /// What a value of time counts, and how many nanoseconds.
    fn span(&self) -> Option<(Clock, i128)> {
        let (clock, n, long) = self.clock()?;
        let unit = if long { 1 } else { MS_NS };
        Some((clock, i128::from(n) * i128::from(unit)))
    }
}

/// `14:30:00`, and the rest of the second when there is one, in so many digits.
fn write_tod(f: &mut fmt::Formatter<'_>, ms: i64, rest: i64, digits: usize) -> fmt::Result {
    let [hours, minutes, seconds, _] = tod_parts(ms);
    write!(f, "{hours:02}:{minutes:02}:{seconds:02}")?;
    match rest {
        0 => Ok(()),
        rest => write!(f, ".{rest:0digits$}"),
    }
}

/// `2026-12-16`, the day `ms` from the start of 1970 falls on.
fn write_date(f: &mut fmt::Formatter<'_>, ms: i64) -> fmt::Result {
    let [year, month, day] = date_parts(ms);
    write!(f, "{year:04}-{month:02}-{day:02}")
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |f: &mut fmt::Formatter<'_>, items: &[Value], open: &str, close: &str| {
            f.write_str(open)?;
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{item}")?;
            }
            f.write_str(close)
        };
        match self {
            Value::Bool(true) => f.write_str("TRUE"),
            Value::Bool(false) => f.write_str("FALSE"),
            Value::Int(n) => write!(f, "{n}"),
            Value::Big(n) => write!(f, "{n}"),
            Value::Real(x) => write!(f, "{x}"),
            Value::Time(ms) => write!(f, "T#{ms}ms"),
            Value::LTime(ns) => write!(f, "LT#{ns}ns"),
            Value::Date(ms) => {
                f.write_str("D#")?;
                write_date(f, *ms)
            }
            Value::Tod(ms) => {
                f.write_str("TOD#")?;
                write_tod(f, *ms, ms % 1000, 3)
            }
            Value::LTod(ns) => {
                f.write_str("LTOD#")?;
                write_tod(f, ns / MS_NS, ns % SECOND_NS, 9)
            }
            Value::Dt(ms) => {
                f.write_str("DT#")?;
                write_date(f, *ms)?;
                f.write_str("-")?;
                write_tod(f, ms.rem_euclid(DAY_MS), ms.rem_euclid(1000), 3)
            }
            Value::LDt(ns) => {
                let ms = ns.div_euclid(MS_NS);
                f.write_str("LDT#")?;
                write_date(f, ms)?;
                f.write_str("-")?;
                write_tod(f, ms.rem_euclid(DAY_MS), ns.rem_euclid(SECOND_NS), 9)
            }
            Value::Str(s) => f.write_str(s),
            Value::Array(items) => list(f, items, "[", "]"),
            Value::Record(items) => list(f, items, "(", ")"),
            Value::Ref(None) => f.write_str("NULL"),
            Value::Ref(Some(_)) => f.write_str("a reference"),
        }
    }
}

/// The characters a string without a length has room for: what `LEN_MAX` says of it.
pub(crate) const STRING_LIMIT: u32 = 32_767;

/// The units the characters of a string are kept in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    /// A byte each: `STRING`, `CHAR`.
    Byte,
    /// UTF-16: `WSTRING`, `WCHAR`.
    Utf16,
    /// UTF-8: `USTRING`, `UCHAR`.
    Utf8,
}

/// How a string is kept. It does not make another type of it: any string goes into any other.
#[derive(Debug, Clone, Copy)]
pub struct Text {
    /// The characters there is room for, where the declaration says: 80 in `STRING[80]`.
    pub max: Option<u32>,
    /// What they are kept in.
    pub coding: Coding,
}

impl PartialEq for Text {
    fn eq(&self, _: &Text) -> bool {
        true
    }
}

impl Text {
    const fn of(coding: Coding) -> Text {
        Text { max: None, coding }
    }

    /// `s` without the characters there is no room for.
    fn cut(self, mut s: String) -> String {
        let room = self.max.unwrap_or(STRING_LIMIT) as usize;
        let end = (s.len() > room)
            .then(|| s.char_indices().nth(room))
            .flatten()
            .map(|(end, _)| end);
        if let Some(end) = end {
            s.truncate(end);
        }
        s
    }
}

/// The type of a variable.
#[derive(Debug, Clone, PartialEq)]
pub enum Type {
    /// `BOOL`.
    Bool,
    /// An integer or a bit string of so many bits.
    Int {
        /// 8, 16, 32 or 64.
        bits: u8,
        /// Whether it has a sign: `INT` has, `UINT` and `WORD` have not.
        signed: bool,
    },
    /// `REAL`: 32 bits.
    Real,
    /// `LREAL`: 64 bits.
    LReal,
    /// `TIME`.
    Time,
    /// `LTIME`.
    LTime,
    /// `DATE`, `LDATE`.
    Date,
    /// `TIME_OF_DAY`, `TOD`.
    Tod,
    /// `LTIME_OF_DAY`, `LTOD`.
    LTod,
    /// `DATE_AND_TIME`, `DT`.
    Dt,
    /// `LDATE_AND_TIME`, `LDT`.
    LDt,
    /// `STRING`, `WSTRING`, `USTRING`.
    Str(Text),
    /// `CHAR`, `WCHAR`, `UCHAR`: a string of one character.
    Char(Text),
    /// `REF_TO type`, `POINTER TO type`.
    Ref(Box<Type>),
    /// `REFERENCE TO type`: a reference that is used as the variable it refers to.
    Alias(Box<Type>),
    /// An interface, by its number in the machine: a reference to an object that implements it.
    Interface(usize),
    /// `ARRAY[*] OF type`: whatever array the parameter is connected to.
    Open {
        /// How many dimensions it has.
        dims: usize,
        /// What its elements are.
        elem: Box<Type>,
    },
    /// An array of one dimension; more dimensions are arrays of arrays.
    Array {
        /// The first index.
        low: i64,
        /// How many elements.
        len: usize,
        /// What they are.
        elem: Box<Type>,
    },
    /// A structure, by its number in the machine.
    Struct(usize),
    /// An enumeration, by its number in the machine. Its values are integers.
    Enum(usize),
    /// A function block or a class of the program, by its number in the machine.
    Fb(usize),
    /// A standard function block.
    StdFb(StdFb),
}

impl Type {
    /// `SINT`.
    pub const SINT: Type = Type::Int {
        bits: 8,
        signed: true,
    };
    /// `INT`.
    pub const INT: Type = Type::Int {
        bits: 16,
        signed: true,
    };
    /// `DINT`.
    pub const DINT: Type = Type::Int {
        bits: 32,
        signed: true,
    };
    /// `LINT`.
    pub const LINT: Type = Type::Int {
        bits: 64,
        signed: true,
    };
    /// `USINT`, `BYTE`.
    pub const USINT: Type = Type::Int {
        bits: 8,
        signed: false,
    };
    /// `UINT`, `WORD`.
    pub const UINT: Type = Type::Int {
        bits: 16,
        signed: false,
    };
    /// `UDINT`, `DWORD`.
    pub const UDINT: Type = Type::Int {
        bits: 32,
        signed: false,
    };
    /// `ULINT`, `LWORD`.
    pub const ULINT: Type = Type::Int {
        bits: 64,
        signed: false,
    };

    /// `STRING`.
    pub const STRING: Type = Type::Str(Text::of(Coding::Byte));
    /// `CHAR`.
    pub const CHAR: Type = Type::Char(Text::of(Coding::Byte));

    /// The elementary type of this name, in upper case.
    pub fn elementary(name: &str) -> Option<Type> {
        Some(match name {
            "BOOL" => Type::Bool,
            "SINT" => Type::SINT,
            "INT" => Type::INT,
            "DINT" => Type::DINT,
            "LINT" => Type::LINT,
            "USINT" | "BYTE" => Type::USINT,
            "UINT" | "WORD" => Type::UINT,
            "UDINT" | "DWORD" => Type::UDINT,
            "ULINT" | "LWORD" => Type::ULINT,
            "REAL" => Type::Real,
            "LREAL" => Type::LReal,
            "TIME" => Type::Time,
            "LTIME" => Type::LTime,
            "DATE" | "LDATE" => Type::Date,
            "TIME_OF_DAY" | "TOD" => Type::Tod,
            "LTIME_OF_DAY" | "LTOD" => Type::LTod,
            "DATE_AND_TIME" | "DT" => Type::Dt,
            "LDATE_AND_TIME" | "LDT" => Type::LDt,
            "STRING" => Type::STRING,
            "WSTRING" => Type::Str(Text::of(Coding::Utf16)),
            "USTRING" => Type::Str(Text::of(Coding::Utf8)),
            "CHAR" => Type::CHAR,
            "WCHAR" => Type::Char(Text::of(Coding::Utf16)),
            "UCHAR" => Type::Char(Text::of(Coding::Utf8)),
            _ => return None,
        })
    }

    /// What a message calls it.
    pub fn name(&self) -> String {
        match self {
            Type::Bool => "BOOL".into(),
            Type::Int { bits, signed } => {
                let name = match (bits, signed) {
                    (8, true) => "SINT",
                    (16, true) => "INT",
                    (32, true) => "DINT",
                    (_, true) => "LINT",
                    (8, false) => "USINT",
                    (16, false) => "UINT",
                    (32, false) => "UDINT",
                    (_, false) => "ULINT",
                };
                name.into()
            }
            Type::Real => "REAL".into(),
            Type::LReal => "LREAL".into(),
            Type::Time => "TIME".into(),
            Type::LTime => "LTIME".into(),
            Type::Date => "DATE".into(),
            Type::Tod => "TIME_OF_DAY".into(),
            Type::LTod => "LTIME_OF_DAY".into(),
            Type::Dt => "DATE_AND_TIME".into(),
            Type::LDt => "LDATE_AND_TIME".into(),
            Type::Str(text) | Type::Char(text) => {
                let letter = match text.coding {
                    Coding::Byte => "",
                    Coding::Utf16 => "W",
                    Coding::Utf8 => "U",
                };
                let name = if matches!(self, Type::Str(_)) {
                    "STRING"
                } else {
                    "CHAR"
                };
                format!("{letter}{name}")
            }
            Type::Ref(to) => format!("REF_TO {}", to.name()),
            Type::Alias(to) => format!("REFERENCE TO {}", to.name()),
            Type::Interface(_) => "an interface".into(),
            Type::Open { elem, .. } => format!("ARRAY[*] OF {}", elem.name()),
            Type::Array { elem, .. } => format!("ARRAY OF {}", elem.name()),
            Type::Struct(_) => "a structure".into(),
            Type::Enum(_) => "an enumeration".into(),
            Type::Fb(_) => "a function block".into(),
            Type::StdFb(kind) => kind.name(),
        }
    }

    /// Whether it is one value, not an array, a structure or a function block.
    pub fn is_elementary(&self) -> bool {
        !matches!(
            self,
            Type::Array { .. } | Type::Struct(_) | Type::Fb(_) | Type::StdFb(_) | Type::Open { .. }
        )
    }

    /// Whether a variable of it holds a reference: what it refers to matters, and only inside
    /// its machine.
    pub fn is_reference(&self) -> bool {
        matches!(self, Type::Ref(_) | Type::Alias(_) | Type::Interface(_))
    }

    /// Its value before anything is stored: zero, false, an empty string. A structure or a
    /// function block comes out empty: its members are the machine's to fill.
    pub fn zero(&self) -> Value {
        match self {
            Type::Bool => Value::Bool(false),
            Type::Int { .. } | Type::Enum(_) => Value::Int(0),
            Type::Real | Type::LReal => Value::Real(0.0),
            Type::Time => Value::Time(0),
            Type::LTime => Value::LTime(0),
            Type::Date => Value::Date(0),
            Type::Tod => Value::Tod(0),
            Type::LTod => Value::LTod(0),
            Type::Dt => Value::Dt(0),
            Type::LDt => Value::LDt(0),
            Type::Str(_) => Value::Str(String::new()),
            Type::Char(_) => Value::Str("\0".into()),
            Type::Ref(_) | Type::Alias(_) | Type::Interface(_) | Type::Open { .. } => {
                Value::Ref(None)
            }
            Type::Array { len, elem, .. } => Value::Array(vec![elem.zero(); *len]),
            Type::Struct(_) | Type::Fb(_) | Type::StdFb(_) => Value::Record(Vec::new()),
        }
    }

    /// What a value of time of this type counts, and whether in nanoseconds.
    fn clock(&self) -> Option<(Clock, bool)> {
        Some(match self {
            Type::Time => (Clock::Span, false),
            Type::LTime => (Clock::Span, true),
            Type::Date => (Clock::Date, false),
            Type::Tod => (Clock::Tod, false),
            Type::LTod => (Clock::Tod, true),
            Type::Dt => (Clock::Moment, false),
            Type::LDt => (Clock::Moment, true),
            _ => return None,
        })
    }

    /// `value` as a variable of this type holds it. An integer wraps to the type's bits, a real
    /// number going into an integer is rounded, a `REAL` keeps 32 bits of precision, a string
    /// the characters it has room for. Numbers, conditions and durations go into one another; a
    /// date, a time of day, a string, an array or a structure only into its like.
    pub fn coerce(&self, value: Value) -> Result<Value, String> {
        let mismatch = |value: &Value| format!("{} does not go into {}", value.kind(), self.name());
        Ok(match self {
            Type::Bool => match &value {
                Value::Bool(_) => value,
                Value::Int(_) | Value::Big(_) => Value::Bool(value != Value::Int(0)),
                _ => return Err(mismatch(&value)),
            },
            Type::Int { bits, signed } => match &value {
                Value::Int(n) | Value::Time(n) | Value::LTime(n) => fit(*n, *bits, *signed),
                Value::Big(n) => fit(*n as i64, *bits, *signed),
                Value::Bool(b) => Value::Int(i64::from(*b)),
                Value::Real(x) if (*bits, *signed) == (64, false) && *x > 0.0 => nearest(*x),
                Value::Real(x) => fit(round(*x), *bits, *signed),
                _ => return Err(mismatch(&value)),
            },
            Type::Enum(_) => match &value {
                Value::Int(_) | Value::Big(_) => value,
                Value::Bool(b) => Value::Int(i64::from(*b)),
                Value::Real(x) => Value::Int(round(*x)),
                _ => return Err(mismatch(&value)),
            },
            Type::Real => match value.as_f64() {
                Some(x) => Value::Real(f64::from(x as f32)),
                None => return Err(mismatch(&value)),
            },
            Type::LReal => match value.as_f64() {
                Some(x) => Value::Real(x),
                None => return Err(mismatch(&value)),
            },
            Type::Time => match &value {
                Value::Time(_) => value,
                Value::LTime(ns) => timed(Clock::Span, i128::from(*ns), false)?,
                Value::Int(_) | Value::Real(_) => Value::Time(value.as_i64().unwrap_or(0)),
                _ => return Err(mismatch(&value)),
            },
            Type::LTime | Type::Date | Type::Tod | Type::LTod | Type::Dt | Type::LDt => {
                match (self.clock(), value.span()) {
                    (Some((clock, long)), Some((like, ns))) if clock == like => {
                        timed(clock, ns, long)?
                    }
                    (Some((Clock::Span, _)), None)
                        if matches!(value, Value::Int(_) | Value::Real(_)) =>
                    {
                        Value::LTime(value.as_i64().unwrap_or(0))
                    }
                    _ => return Err(mismatch(&value)),
                }
            }
            Type::Str(text) => match value {
                Value::Str(s) => Value::Str(text.cut(s)),
                other => return Err(mismatch(&other)),
            },
            Type::Char(_) => match value {
                Value::Str(s) if s.chars().count() == 1 => Value::Str(s),
                Value::Str(s) => return Err(format!("'{s}' is not one character")),
                other => return Err(mismatch(&other)),
            },
            Type::Ref(_) | Type::Alias(_) | Type::Interface(_) | Type::Open { .. } => match value {
                Value::Ref(_) => value,
                other => return Err(mismatch(&other)),
            },
            Type::Array { len, elem, .. } => match value {
                Value::Array(items) if items.len() == *len => Value::Array(
                    items
                        .into_iter()
                        .map(|item| elem.coerce(item))
                        .collect::<Result<_, _>>()?,
                ),
                other => return Err(mismatch(&other)),
            },
            Type::Struct(_) | Type::Fb(_) | Type::StdFb(_) => match value {
                Value::Record(_) => value,
                other => return Err(mismatch(&other)),
            },
        })
    }
}

/// `value` converted to `to`, as `INT_TO_REAL` and its kin do: what [`Type::coerce`] does, and
/// besides, anything to a string and a string to a number.
///
/// A date and a date and time are, as numbers, the seconds since the start of 1970, and a time
/// of day is the milliseconds since midnight, as a duration is its milliseconds; the `L` types
/// are their nanoseconds. A date and time gives its date and its time of day, a date the date
/// and time of its midnight. A number gives the character of that code, a string its first one.
pub fn convert(to: &Type, value: Value) -> Result<Value, String> {
    let number = matches!(
        to,
        Type::Int { .. } | Type::Real | Type::LReal | Type::Enum(_)
    );
    let seconds = matches!(value, Value::Date(_) | Value::Dt(_));
    match (to, value) {
        (Type::Char(_), Value::Str(s)) => Ok(Value::Str(s.chars().next().unwrap_or('\0').into())),
        (Type::Char(_), Value::Int(n)) => u32::try_from(n)
            .ok()
            .and_then(char::from_u32)
            .map(|c| Value::Str(c.into()))
            .ok_or_else(|| format!("no character has the code {n}")),
        (Type::Str(_), other) if !matches!(other, Value::Str(_)) => {
            to.coerce(Value::Str(other.to_string()))
        }
        (_, Value::Str(s)) if !matches!(to, Type::Str(_)) => parse(to, &s),
        (_, value) => match (to.clock(), value.clock()) {
            // A moment has a date and a time of day, a date a midnight, and a time of day is a
            // span since one.
            (Some((clock, long)), Some((from, ..)))
                if matches!(
                    (from, clock),
                    (Clock::Moment, Clock::Date | Clock::Tod)
                        | (Clock::Date, Clock::Moment)
                        | (Clock::Span, Clock::Tod)
                        | (Clock::Tod, Clock::Span)
                ) =>
            {
                let ns = value.span().map_or(0, |(_, ns)| ns);
                timed(clock, ns, long)
            }
            (None, Some((_, n, _)))
                if number && seconds && !matches!(to, Type::Real | Type::LReal) =>
            {
                to.coerce(Value::Int(n.div_euclid(1000)))
            }
            (None, Some((_, n, _))) if number && seconds => {
                to.coerce(Value::Real(n as f64 / 1000.0))
            }
            (None, Some((_, n, _))) if number => to.coerce(Value::Int(n)),
            (Some((clock, long)), None) if clock != Clock::Span && value.as_f64().is_some() => {
                let unit = match clock {
                    Clock::Date | Clock::Moment if !long => 1000,
                    _ => 1,
                };
                let count = match value {
                    Value::Real(x) => i128::from(round(x * f64::from(unit))),
                    _ => i128::from(value.as_i64().unwrap_or(0)) * i128::from(unit),
                };
                timed(
                    clock,
                    count * if long { 1 } else { i128::from(MS_NS) },
                    long,
                )
            }
            _ => to.coerce(value),
        },
    }
}

/// The value of a type a text spells.
fn parse(to: &Type, text: &str) -> Result<Value, String> {
    let body = text.trim();
    let upper = body.to_ascii_uppercase();
    let parsed = match to {
        Type::Date | Type::Tod | Type::LTod | Type::Dt | Type::LDt => {
            let bare = match to {
                Type::Date => "D",
                Type::Tod => "TOD",
                Type::LTod => "LTOD",
                Type::Dt => "DT",
                _ => "LDT",
            };
            let (word, rest) = upper.split_once('#').unwrap_or((bare, upper.as_str()));
            date_literal(word, rest).transpose()?
        }
        Type::Bool => match upper.as_str() {
            "TRUE" | "1" => Some(Value::Bool(true)),
            "FALSE" | "0" => Some(Value::Bool(false)),
            _ => None,
        },
        Type::Time | Type::LTime if upper.contains('#') => crate::lexer::time_literal(&upper),
        Type::Int { .. } | Type::Enum(_) | Type::Time | Type::LTime => {
            let signed = body.parse::<i64>().ok().map(Value::Int);
            signed.or_else(|| body.parse::<u64>().ok().map(unsigned))
        }
        Type::Real | Type::LReal => body.parse().ok().map(Value::Real),
        _ => None,
    };
    to.coerce(parsed.ok_or_else(|| format!("'{text}' is not {}", to.name()))?)
}

/// `left` against `right`: `None` when one of them is not a number (NaN). The error is `()`
/// when the two cannot be compared at all.
fn compare(left: &Value, right: &Value) -> Result<Option<Ordering>, ()> {
    match (left, right) {
        (Value::Int(a), Value::Int(b)) | (Value::Time(a), Value::Time(b)) => Ok(Some(a.cmp(b))),
        (Value::Big(a), Value::Big(b)) => Ok(Some(a.cmp(b))),
        (Value::Big(_), Value::Int(_)) => Ok(Some(Ordering::Greater)),
        (Value::Int(_), Value::Big(_)) => Ok(Some(Ordering::Less)),
        (Value::Bool(a), Value::Bool(b)) => Ok(Some(a.cmp(b))),
        (Value::Str(a), Value::Str(b)) => Ok(Some(a.cmp(b))),
        // Pointers into the same memory, or into the same array of the host's.
        (Value::Ref(Some(a)), Value::Ref(Some(b))) => match (&a.to, &b.to) {
            (Address::Cell(a), Address::Cell(b)) => Ok(Some(a.cmp(b))),
            (Address::Host(a, path), Address::Host(b, other)) if a == b => {
                Ok(Some(path.cmp(other)))
            }
            _ => Err(()),
        },
        _ => match (left.span(), right.span()) {
            (Some((a, x)), Some((b, y))) if a == b => Ok(Some(x.cmp(&y))),
            _ => match (left.as_f64(), right.as_f64()) {
                (Some(a), Some(b)) => Ok(a.partial_cmp(&b)),
                _ => Err(()),
            },
        },
    }
}

/// `a op b` of integers, exact in more than 64 bits before it comes back to them.
fn wide(op: BinOp, a: i128, b: i128) -> Result<Value, String> {
    Ok(whole(match op {
        BinOp::Add => a + b,
        BinOp::Sub => a - b,
        BinOp::Mul => a.wrapping_mul(b),
        BinOp::Div if b == 0 => return Err("division by zero".into()),
        BinOp::Div => a / b,
        _ if b == 0 => 0,
        _ => a % b,
    }))
}

/// An integer, exact.
pub(crate) fn exact(value: &Value) -> Option<i128> {
    match value {
        Value::Int(n) => Some(i128::from(*n)),
        Value::Big(n) => Some(i128::from(*n)),
        _ => None,
    }
}

/// `left op right` where one of them is a value of time; `None` when it makes no sense.
///
/// What has nanoseconds gives nanoseconds.
fn time_math(op: BinOp, left: &Value, right: &Value) -> Option<Result<Value, String>> {
    let by_zero = || Some(Err("division by zero".to_string()));
    let long = |value: &Value| value.clock().is_some_and(|(_, _, long)| long);
    match (left.span(), right.span()) {
        (Some((a, x)), Some((b, y))) => match (a, op, b) {
            (Clock::Span | Clock::Tod | Clock::Moment, BinOp::Add, Clock::Span) => {
                Some(timed(a, x + y, long(left) || long(right)))
            }
            (Clock::Span | Clock::Tod | Clock::Moment, BinOp::Sub, Clock::Span) => {
                Some(timed(a, x - y, long(left) || long(right)))
            }
            (Clock::Span, BinOp::Div, Clock::Span) if y == 0 => by_zero(),
            (Clock::Span, BinOp::Div, Clock::Span) => Some(Ok(Value::Real(x as f64 / y as f64))),
            (_, BinOp::Sub, _) if a == b => {
                Some(timed(Clock::Span, x - y, long(left) || long(right)))
            }
            _ => None,
        },
        (Some(_), None) | (None, Some(_)) => {
            let (span, factor) = match op {
                BinOp::Mul if right.span().is_some() => (right, left),
                BinOp::Mul | BinOp::Div if left.span().is_some() => (left, right),
                _ => return None,
            };
            let (Clock::Span, n, long) = span.clock()? else {
                return None;
            };
            if matches!(factor, Value::Bool(_)) {
                return None;
            }
            let by = factor.as_f64()?;
            let count = match (op, exact(factor)) {
                (BinOp::Div, _) if by == 0.0 => return by_zero(),
                (BinOp::Mul, Some(by)) => i128::from(n).wrapping_mul(by) as i64,
                (BinOp::Mul, None) => round(n as f64 * by),
                _ => round(n as f64 / by),
            };
            Some(Ok(if long {
                Value::LTime(count)
            } else {
                Value::Time(count)
            }))
        }
        (None, None) => None,
    }
}

/// `left op right`.
///
/// Integers are 64 bits wide here and wrap to their type when they are stored. `/` between
/// integers drops the remainder and fails by zero; `MOD` by zero is 0, as the standard has it.
/// `AND`, `OR` and `XOR` are logical between conditions and bitwise between integers.
///
/// A date and time plus or minus a duration is a date and time, and a time of day one too, round
/// midnight; the difference of two dates, two times of day or two dates and times is a duration.
pub fn binary(op: BinOp, left: Value, right: Value) -> Result<Value, String> {
    use Value::{Big, Bool, Int, Real, Time};
    let bad = |left: &Value, right: &Value| {
        format!(
            "{} {} {} makes no sense",
            left.kind(),
            op.symbol(),
            right.kind()
        )
    };
    Ok(match op {
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => match (&left, &right) {
            (Int(a), Int(b)) => {
                let narrow = match op {
                    BinOp::Add => a.checked_add(*b),
                    BinOp::Sub => a.checked_sub(*b),
                    BinOp::Mul => a.checked_mul(*b),
                    BinOp::Div => a.checked_div(*b),
                    _ => a.checked_rem(*b),
                };
                match narrow {
                    Some(n) => Int(n),
                    None => return wide(op, i128::from(*a), i128::from(*b)),
                }
            }
            (Time(a), Time(b)) if matches!(op, BinOp::Add | BinOp::Sub) => {
                Time(if op == BinOp::Add {
                    a.wrapping_add(*b)
                } else {
                    a.wrapping_sub(*b)
                })
            }
            (Int(_) | Big(_), Int(_) | Big(_)) => {
                return wide(
                    op,
                    exact(&left).unwrap_or_default(),
                    exact(&right).unwrap_or_default(),
                );
            }
            (Int(_) | Big(_) | Real(_), Int(_) | Big(_) | Real(_)) => {
                let (a, b) = (left.as_f64().unwrap_or(0.0), right.as_f64().unwrap_or(0.0));
                Real(match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div => a / b,
                    _ => a % b,
                })
            }
            _ => return time_math(op, &left, &right).unwrap_or_else(|| Err(bad(&left, &right))),
        },
        BinOp::Pow => match (&left, &right) {
            (Int(_) | Big(_) | Real(_), Int(_) | Big(_) | Real(_)) => Real(
                left.as_f64()
                    .unwrap_or(0.0)
                    .powf(right.as_f64().unwrap_or(0.0)),
            ),
            _ => return Err(bad(&left, &right)),
        },
        BinOp::Eq | BinOp::Ne
            if [&left, &right]
                .iter()
                .any(|side| matches!(side, Value::Array(_) | Value::Record(_) | Value::Ref(_))) =>
        {
            Bool((left == right) == (op == BinOp::Eq))
        }
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
            let Ok(ordering) = compare(&left, &right) else {
                return Err(bad(&left, &right));
            };
            Bool(match ordering {
                // Not a number is not equal to anything, itself included.
                None => op == BinOp::Ne,
                Some(ordering) => match op {
                    BinOp::Eq => ordering == Ordering::Equal,
                    BinOp::Ne => ordering != Ordering::Equal,
                    BinOp::Lt => ordering == Ordering::Less,
                    BinOp::Le => ordering != Ordering::Greater,
                    BinOp::Gt => ordering == Ordering::Greater,
                    _ => ordering != Ordering::Less,
                },
            })
        }
        BinOp::And | BinOp::Or | BinOp::Xor => match (&left, &right) {
            (Int(a), Int(b)) => Int(match op {
                BinOp::And => a & b,
                BinOp::Or => a | b,
                _ => a ^ b,
            }),
            _ => match (left.bits(), right.bits()) {
                (Some(a), Some(b)) => unsigned(match op {
                    BinOp::And => a & b,
                    BinOp::Or => a | b,
                    _ => a ^ b,
                }),
                _ => match (left.as_bool(), right.as_bool()) {
                    (Some(a), Some(b)) => Bool(match op {
                        BinOp::And => a && b,
                        BinOp::Or => a || b,
                        _ => a != b,
                    }),
                    _ => return Err(bad(&left, &right)),
                },
            },
        },
    })
}

/// `op value`. `NOT` of an integer flips its bits; `width` is the integer's type, bits and
/// sign, when the program tells, so that `NOT` of a `WORD` stays a `WORD`.
pub fn unary(op: UnOp, value: Value, width: Option<(u8, bool)>) -> Result<Value, String> {
    match (op, value) {
        (UnOp::Neg, Value::Int(n)) => Ok(n
            .checked_neg()
            .map_or_else(|| whole(-i128::from(n)), Value::Int)),
        (UnOp::Neg, Value::Big(n)) => Ok(whole(-i128::from(n))),
        (UnOp::Neg, Value::Real(x)) => Ok(Value::Real(-x)),
        (UnOp::Neg, Value::Time(ms)) => Ok(Value::Time(ms.wrapping_neg())),
        (UnOp::Neg, Value::LTime(ns)) => Ok(Value::LTime(ns.wrapping_neg())),
        (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
        (UnOp::Not, Value::Int(n)) => Ok(match width {
            Some((bits, signed)) => fit(!n, bits, signed),
            None => Value::Int(!n),
        }),
        (UnOp::Not, Value::Big(n)) => Ok(unsigned(!n)),
        (UnOp::Neg, other) => Err(format!("- {} makes no sense", other.kind())),
        (UnOp::Not, other) => Err(format!("NOT {} makes no sense", other.kind())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_wrap_to_their_type() {
        assert_eq!(wrap(32768, 16, true), -32768);
        assert_eq!(wrap(-1, 16, false), 65535);
        assert_eq!(wrap(300, 8, false), 44);
        assert_eq!(wrap(-1, 64, false), -1);
        assert_eq!(Type::INT.coerce(Value::Int(40000)), Ok(Value::Int(-25536)));
        assert_eq!(Type::UINT.coerce(Value::Real(2.5)), Ok(Value::Int(3)));
        assert_eq!(Type::INT.coerce(Value::Real(-2.5)), Ok(Value::Int(-3)));
        assert_eq!(Type::DINT.coerce(Value::Real(f64::NAN)), Ok(Value::Int(0)));
        assert_eq!(Type::Bool.coerce(Value::Int(2)), Ok(Value::Bool(true)));
        assert!(Type::Bool.coerce(Value::Real(1.0)).is_err());
        assert!(Type::INT.coerce(Value::Str("1".into())).is_err());
    }

    #[test]
    fn days_of_the_calendar() {
        assert_eq!(days_from_civil(1970, 1, 1), Some(0));
        assert_eq!(days_from_civil(2000, 2, 29), Some(11_016));
        assert_eq!(days_from_civil(2026, 12, 16), Some(20_803));
        assert_eq!(days_from_civil(1969, 12, 31), Some(-1));
        // Every day there and back, over the leap years of four centuries.
        let mut days = days_from_civil(1899, 12, 31).unwrap();
        for year in 1900..=2400 {
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            for (month, length) in [
                31,
                28 + i64::from(leap),
                31,
                30,
                31,
                30,
                31,
                31,
                30,
                31,
                30,
                31,
            ]
            .into_iter()
            .enumerate()
            {
                for day in 1..=length {
                    days += 1;
                    let month = month as i64 + 1;
                    assert_eq!(days_from_civil(year, month, day), Some(days));
                    assert_eq!(civil_from_days(days), (year, month, day));
                }
            }
        }
        for (year, month, day) in [(2026, 2, 29), (2100, 2, 29), (2026, 13, 1), (2026, 4, 31)] {
            assert_eq!(
                days_from_civil(year, month, day),
                None,
                "{year}-{month}-{day}"
            );
        }
        assert_eq!(days_from_civil(0, 1, 1), None);
    }

    #[test]
    fn dates_and_times_of_day_are_written_as_they_are_read() {
        let read = |word: &str, text: &str| date_literal(word, text).unwrap();
        let dt = read("DT", "2026-12-16-14:30:00.25").unwrap();
        assert_eq!(dt, Value::Dt(1_797_431_400_250));
        assert_eq!(dt.to_string(), "DT#2026-12-16-14:30:00.250");
        assert_eq!(
            read("DATE_AND_TIME", "1970-01-01-00:00:00"),
            Ok(Value::Dt(0))
        );
        let date = read("D", "2026-12-16").unwrap();
        assert_eq!(date, Value::Date(1_797_379_200_000));
        assert_eq!(date.to_string(), "D#2026-12-16");
        assert_eq!(
            read("LDATE", "1969-12-31").unwrap().to_string(),
            "D#1969-12-31"
        );
        let tod = read("TIME_OF_DAY", "23:59:59.999").unwrap();
        assert_eq!(tod, Value::Tod(DAY_MS - 1));
        assert_eq!(tod.to_string(), "TOD#23:59:59.999");
        assert_eq!(read("TOD", "07:05:00").unwrap().to_string(), "TOD#07:05:00");
        for (word, text) in [
            ("D", "2026-02-30"),
            ("D", "2026-12"),
            ("TOD", "24:00:00"),
            ("TOD", "12:60:00"),
            ("TOD", "12:00"),
            ("TOD", "12:00:-1"),
            ("DT", "2026-12-16"),
            ("DT", "2026-12-16-25:00:00"),
        ] {
            let error = read(word, text).unwrap_err();
            assert!(error.contains("is not a literal such as"), "{error}");
        }
        assert!(date_literal("INT", "5").is_none());
    }

    #[test]
    fn dates_add_up_as_the_standard_has_it() {
        let read = |word: &str, text: &str| date_literal(word, text).unwrap().unwrap();
        let (noon, late) = (read("TOD", "12:00:00"), read("TOD", "23:30:00"));
        let hour = Value::Time(3_600_000);
        let eve = read("DT", "2026-12-31-23:30:00");
        assert_eq!(
            binary(BinOp::Add, eve.clone(), hour.clone())
                .unwrap()
                .to_string(),
            "DT#2027-01-01-00:30:00"
        );
        assert_eq!(
            binary(BinOp::Sub, eve.clone(), Value::Time(DAY_MS))
                .unwrap()
                .to_string(),
            "DT#2026-12-30-23:30:00"
        );
        // A time of day goes round midnight.
        assert_eq!(
            binary(BinOp::Add, late.clone(), hour.clone())
                .unwrap()
                .to_string(),
            "TOD#00:30:00"
        );
        assert_eq!(
            binary(BinOp::Sub, noon.clone(), Value::Time(13 * 3_600_000))
                .unwrap()
                .to_string(),
            "TOD#23:00:00"
        );
        assert_eq!(
            binary(BinOp::Sub, late.clone(), noon.clone()),
            Ok(Value::Time(41_400_000))
        );
        assert_eq!(
            binary(BinOp::Sub, read("D", "2027-01-01"), read("D", "2026-12-16")),
            Ok(Value::Time(16 * DAY_MS))
        );
        assert_eq!(
            binary(BinOp::Sub, eve.clone(), read("DT", "2026-12-31-22:00:00")),
            Ok(Value::Time(5_400_000))
        );
        assert_eq!(
            binary(BinOp::Lt, noon.clone(), late.clone()),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            binary(BinOp::Eq, eve.clone(), eve.clone()),
            Ok(Value::Bool(true))
        );
        // What the standard does not have.
        assert!(binary(BinOp::Add, eve.clone(), eve.clone()).is_err());
        assert!(binary(BinOp::Add, hour.clone(), eve.clone()).is_err());
        assert!(binary(BinOp::Add, read("D", "2026-12-16"), hour).is_err());
        assert!(binary(BinOp::Lt, noon, eve.clone()).is_err());
        assert!(binary(BinOp::Mul, eve.clone(), Value::Int(2)).is_err());
        assert!(binary(BinOp::Eq, eve, Value::Int(2)).is_err());
    }

    #[test]
    fn dates_convert_to_their_parts_and_to_numbers() {
        let read = |word: &str, text: &str| date_literal(word, text).unwrap().unwrap();
        let dt = read("DT", "2026-12-16-14:30:00.5");
        assert_eq!(
            convert(&Type::Date, dt.clone()),
            Ok(read("D", "2026-12-16"))
        );
        assert_eq!(
            convert(&Type::Tod, dt.clone()),
            Ok(read("TOD", "14:30:00.5"))
        );
        assert_eq!(
            convert(&Type::Dt, read("D", "2026-12-16")),
            Ok(read("DT", "2026-12-16-00:00:00"))
        );
        // The seconds since 1970 for a date; the milliseconds since midnight for a time of day.
        assert_eq!(
            convert(&Type::UDINT, dt.clone()),
            Ok(Value::Int(1_797_431_400))
        );
        assert_eq!(
            convert(&Type::LReal, dt.clone()),
            Ok(Value::Real(1_797_431_400.5))
        );
        assert_eq!(
            convert(&Type::Dt, Value::Int(1_797_431_400)),
            Ok(read("DT", "2026-12-16-14:30:00"))
        );
        assert_eq!(convert(&Type::Dt, Value::Real(0.25)), Ok(Value::Dt(250)));
        assert_eq!(
            convert(&Type::Date, Value::Int(1_797_431_400)),
            Ok(read("D", "2026-12-16"))
        );
        assert_eq!(
            convert(&Type::UDINT, read("TOD", "00:00:01.5")),
            Ok(Value::Int(1500))
        );
        assert_eq!(
            convert(&Type::Tod, Value::Int(90_000_000)),
            Ok(read("TOD", "01:00:00"))
        );
        assert_eq!(
            convert(&Type::Time, read("TOD", "01:00:00")),
            Ok(Value::Time(3_600_000))
        );
        assert_eq!(
            convert(&Type::Tod, Value::Time(3_600_000)),
            Ok(read("TOD", "01:00:00"))
        );
        assert_eq!(
            convert(&Type::STRING, dt.clone()),
            Ok(Value::Str("DT#2026-12-16-14:30:00.500".into()))
        );
        assert_eq!(
            convert(&Type::Dt, Value::Str("dt#2026-12-16-14:30:00.5".into())),
            Ok(dt.clone())
        );
        assert_eq!(
            convert(&Type::Dt, Value::Str(" 2026-12-16-14:30:00.5 ".into())),
            Ok(dt.clone())
        );
        assert_eq!(
            convert(&Type::Tod, Value::Str("14:30:00".into())),
            Ok(read("TOD", "14:30:00"))
        );
        assert!(convert(&Type::Dt, Value::Str("D#2026-12-16".into())).is_err());
        assert!(convert(&Type::Date, Value::Str("yesterday".into())).is_err());
        // Without a conversion, only its like goes into a date.
        assert!(Type::Dt.coerce(Value::Int(5)).is_err());
        assert!(Type::Date.coerce(dt.clone()).is_err());
        assert!(Type::DINT.coerce(dt.clone()).is_err());
        assert_eq!(Type::Dt.coerce(dt.clone()), Ok(dt));
    }

    #[test]
    fn a_real_keeps_32_bits() {
        let Ok(Value::Real(x)) = Type::Real.coerce(Value::Real(0.1)) else {
            panic!()
        };
        assert_eq!(x, f64::from(0.1f32));
        assert_eq!(Type::LReal.coerce(Value::Real(0.1)), Ok(Value::Real(0.1)));
        assert_eq!(Type::Real.coerce(Value::Int(3)), Ok(Value::Real(3.0)));
    }

    #[test]
    fn arithmetic() {
        let int = Value::Int;
        assert_eq!(binary(BinOp::Div, int(7), int(2)), Ok(int(3)));
        assert_eq!(binary(BinOp::Div, int(-7), int(2)), Ok(int(-3)));
        assert_eq!(
            binary(BinOp::Div, int(7), Value::Real(2.0)),
            Ok(Value::Real(3.5))
        );
        assert!(binary(BinOp::Div, int(7), int(0)).is_err());
        assert_eq!(binary(BinOp::Mod, int(7), int(0)), Ok(int(0)));
        assert_eq!(binary(BinOp::Mod, int(-7), int(3)), Ok(int(-1)));
        assert_eq!(binary(BinOp::Pow, int(2), int(10)), Ok(Value::Real(1024.0)));
        assert_eq!(
            binary(BinOp::Add, Value::Time(1500), Value::Time(500)),
            Ok(Value::Time(2000))
        );
        assert_eq!(
            binary(BinOp::Mul, Value::Time(1000), Value::Real(1.5)),
            Ok(Value::Time(1500))
        );
        assert!(binary(BinOp::Add, Value::Bool(true), int(1)).is_err());
        assert!(binary(BinOp::Add, Value::Str("a".into()), Value::Str("b".into())).is_err());
    }

    #[test]
    fn comparisons_and_logic() {
        let int = Value::Int;
        assert_eq!(
            binary(BinOp::Lt, int(1), Value::Real(1.5)),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            binary(BinOp::Ge, Value::Time(5), Value::Time(5)),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            binary(BinOp::Eq, Value::Real(f64::NAN), Value::Real(f64::NAN)),
            Ok(Value::Bool(false))
        );
        assert_eq!(
            binary(BinOp::Ne, Value::Real(f64::NAN), int(1)),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            binary(BinOp::Lt, Value::Str("a".into()), Value::Str("b".into())),
            Ok(Value::Bool(true))
        );
        assert!(binary(BinOp::Lt, Value::Str("a".into()), int(1)).is_err());
        assert_eq!(
            binary(BinOp::And, int(0b1100), int(0b1010)),
            Ok(int(0b1000))
        );
        assert_eq!(
            binary(BinOp::Xor, Value::Bool(true), Value::Bool(true)),
            Ok(Value::Bool(false))
        );
        assert_eq!(
            binary(BinOp::And, Value::Bool(true), int(4)),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            unary(UnOp::Not, int(0x00FF), Some((16, false))),
            Ok(int(0xFF00))
        );
        assert_eq!(unary(UnOp::Not, int(0), None), Ok(int(-1)));
        assert_eq!(
            binary(
                BinOp::Eq,
                Value::Array(vec![int(1)]),
                Value::Array(vec![int(1)])
            ),
            Ok(Value::Bool(true))
        );
    }

    #[test]
    fn conversions() {
        assert_eq!(
            convert(&Type::STRING, Value::Int(42)),
            Ok(Value::Str("42".into()))
        );
        assert_eq!(
            convert(&Type::STRING, Value::Bool(true)),
            Ok(Value::Str("TRUE".into()))
        );
        assert_eq!(
            convert(&Type::INT, Value::Str(" 42 ".into())),
            Ok(Value::Int(42))
        );
        assert_eq!(
            convert(&Type::Real, Value::Str("1.5".into())),
            Ok(Value::Real(1.5))
        );
        assert!(convert(&Type::INT, Value::Str("x".into())).is_err());
        assert_eq!(convert(&Type::Time, Value::Int(250)), Ok(Value::Time(250)));
        assert_eq!(convert(&Type::DINT, Value::Time(250)), Ok(Value::Int(250)));
    }

    #[test]
    fn ulint_above_2_63_and_ltime_in_nanoseconds() {
        let top = Value::Big(u64::MAX);
        assert_eq!(Type::ULINT.coerce(Value::Int(-1)), Ok(top.clone()));
        assert_eq!(
            binary(BinOp::Add, top.clone(), Value::Int(1)).and_then(|v| Type::ULINT.coerce(v)),
            Ok(Value::Int(0))
        );
        assert_eq!(
            binary(BinOp::Gt, top.clone(), Value::Int(i64::MAX)),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            convert(&Type::STRING, top),
            Ok(Value::Str(u64::MAX.to_string()))
        );
        assert_eq!(
            convert(&Type::LTime, Value::Time(2)),
            Ok(Value::LTime(2_000_000))
        );
        // A span comes to the nearest millisecond.
        assert_eq!(
            convert(&Type::Time, Value::LTime(2_499_999)),
            Ok(Value::Time(2))
        );
        assert_eq!(
            convert(&Type::Time, Value::LTime(2_500_000)),
            Ok(Value::Time(3))
        );
        assert_eq!(Value::LTime(1_000_005).to_string(), "LT#1000005ns");
    }

    #[test]
    fn a_string_of_a_length_keeps_so_many_characters() {
        let four = Type::Str(Text {
            max: Some(4),
            coding: Coding::Utf8,
        });
        assert_eq!(
            four.coerce(Value::Str("d\u{e9}j\u{e0} vu".into())),
            Ok(Value::Str("d\u{e9}j\u{e0}".into()))
        );
        let long = "x".repeat(STRING_LIMIT as usize + 5);
        let Ok(Value::Str(kept)) = Type::STRING.coerce(Value::Str(long)) else {
            panic!()
        };
        assert_eq!(kept.len(), STRING_LIMIT as usize);
    }
}
