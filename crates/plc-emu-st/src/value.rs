//! Values, types, and the arithmetic between them.

use std::{cmp::Ordering, fmt};

use crate::{
    ast::{BinOp, UnOp},
    builtins::StdFb,
    code::Precision,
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

/// To the nearest integer, halves to the even one; what is not a number is 0.
pub(crate) fn round(x: f64) -> i64 {
    if x.is_nan() {
        0
    } else {
        x.round_ties_even() as i64
    }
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

/// The lowest bits of a number, so many of them, as a mask.
pub(crate) fn low_bits(count: usize) -> u64 {
    u64::MAX.checked_shr(64 - count.min(64) as u32).unwrap_or(0)
}

/// `n` as an integer of so many bits holds it, as a value: what does not fit wraps around.
pub(crate) fn fit(n: i64, bits: u8, signed: bool) -> Value {
    match (bits, signed) {
        (64, false) => unsigned(n as u64),
        _ => Value::Int(wrap(n, bits, signed)),
    }
}

/// The integer nearest to a real number, halves to the even one; what is not a number is 0.
pub(crate) fn nearest(x: f64) -> Value {
    if x >= i64::MAX as f64 {
        unsigned(x as u64)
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

    /// The bytes of one character on a controller.
    fn unit(self) -> usize {
        if self.coding == Coding::Utf16 { 2 } else { 1 }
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

/// What the declaration of an integer says besides its bits and its sign. It does not make
/// another type of it: a `WORD` and a `UINT` go into each other, and so does an `INT(0..100)`
/// into an `INT`.
#[derive(Debug, Clone, Default)]
pub struct Declared {
    /// A bit string, such as `WORD`, and not a number, such as `UINT`.
    pub is_word: bool,
    /// The lowest and the highest value of a subrange, `INT(0..100)`.
    pub range: Option<Box<(i128, i128)>>,
    /// The names that its type gives some of its values, by their number in the machine:
    /// `DWORD (RED := 16#FF0000)`.
    pub(crate) names: Option<usize>,
}

impl PartialEq for Declared {
    fn eq(&self, _: &Declared) -> bool {
        true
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
        /// Which of the two it is, and its limits.
        declared: Declared,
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
    pub const SINT: Type = Type::int(8, true);
    /// `INT`.
    pub const INT: Type = Type::int(16, true);
    /// `DINT`.
    pub const DINT: Type = Type::int(32, true);
    /// `LINT`.
    pub const LINT: Type = Type::int(64, true);
    /// `USINT`.
    pub const USINT: Type = Type::int(8, false);
    /// `UINT`.
    pub const UINT: Type = Type::int(16, false);
    /// `UDINT`.
    pub const UDINT: Type = Type::int(32, false);
    /// `ULINT`.
    pub const ULINT: Type = Type::int(64, false);

    /// A number of so many bits.
    pub const fn int(bits: u8, signed: bool) -> Type {
        Type::Int {
            bits,
            signed,
            declared: Declared {
                is_word: false,
                range: None,
                names: None,
            },
        }
    }

    /// A bit string of so many bits: `BYTE`, `WORD`, `DWORD`, `LWORD`.
    pub const fn word(bits: u8) -> Type {
        Type::Int {
            bits,
            signed: false,
            declared: Declared {
                is_word: true,
                range: None,
                names: None,
            },
        }
    }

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
            "USINT" => Type::USINT,
            "UINT" => Type::UINT,
            "UDINT" => Type::UDINT,
            "ULINT" => Type::ULINT,
            "BYTE" => Type::word(8),
            "WORD" => Type::word(16),
            "DWORD" => Type::word(32),
            "LWORD" => Type::word(64),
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
            Type::Int {
                bits,
                signed,
                declared,
            } => {
                let name = match (bits, signed, declared.is_word) {
                    (8, true, _) => "SINT",
                    (16, true, _) => "INT",
                    (32, true, _) => "DINT",
                    (_, true, _) => "LINT",
                    (8, _, false) => "USINT",
                    (16, _, false) => "UINT",
                    (32, _, false) => "UDINT",
                    (_, _, false) => "ULINT",
                    (8, ..) => "BYTE",
                    (16, ..) => "WORD",
                    (32, ..) => "DWORD",
                    _ => "LWORD",
                };
                match declared.range.as_deref() {
                    Some((low, high)) => format!("{name}({low}..{high})"),
                    None => name.into(),
                }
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

    /// Its value before anything is stored: zero, false, an empty string, the lowest value of a
    /// subrange. A structure or a function block comes out empty: its members are the machine's
    /// to fill.
    pub fn zero(&self) -> Value {
        match self {
            Type::Bool => Value::Bool(false),
            Type::Int { declared, .. } => match &declared.range {
                Some(range) => whole(range.0),
                None => Value::Int(0),
            },
            Type::Enum(_) => Value::Int(0),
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

    /// The lowest and the highest value of an integer type, or of a subrange of one.
    pub(crate) fn limits(&self) -> Option<(i128, i128)> {
        let Type::Int {
            bits,
            signed,
            declared,
        } = self
        else {
            return None;
        };
        Some(match &declared.range {
            Some(range) => **range,
            None if *signed => (-(1 << (bits - 1)), (1 << (bits - 1)) - 1),
            None => (0, (1 << bits) - 1),
        })
    }

    /// Whether a subrange limits its values, or those of its elements.
    pub(crate) fn is_limited(&self) -> bool {
        match self {
            Type::Int { declared, .. } => declared.range.is_some(),
            Type::Array { elem, .. } => elem.is_limited(),
            _ => false,
        }
    }

    /// Whether a variable of one type may be used as one of the other, which is the same but for
    /// its limits.
    pub(crate) fn limits_alike(&self, other: &Type) -> bool {
        match (self, other) {
            (Type::Array { elem, .. }, Type::Array { elem: of, .. }) => elem.limits_alike(of),
            _ => self.limits() == other.limits(),
        }
    }

    /// The type without the limits of a subrange: that of what is worked out of its values.
    pub(crate) fn unlimited(&self) -> Type {
        match self {
            Type::Int {
                bits,
                signed,
                declared,
            } if declared.is_word && !signed => Type::word(*bits),
            Type::Int { bits, signed, .. } => Type::int(*bits, *signed),
            Type::Array { low, len, elem } => Type::Array {
                low: *low,
                len: *len,
                elem: Box::new(elem.unlimited()),
            },
            other => other.clone(),
        }
    }

    /// How many bytes a value of it takes on a controller; `None` where that is the controller's
    /// own matter, or the matter of what it is made of.
    pub(crate) fn bytes(&self) -> Option<usize> {
        Some(match self {
            Type::Bool => 1,
            Type::Int { bits, .. } => usize::from(bits / 8),
            Type::Real | Type::Time | Type::Date | Type::Tod | Type::Dt => 4,
            Type::LReal | Type::LTime | Type::LTod | Type::LDt => 8,
            Type::Ref(_) | Type::Alias(_) | Type::Interface(_) => 8,
            Type::Char(text) => text.unit(),
            Type::Str(text) if text.coding != Coding::Utf8 => {
                (text.max? as usize + 1) * text.unit()
            }
            _ => return None,
        })
    }

    /// The bits of one value of it, as the lowest ones of a number: a date is its seconds, a
    /// character its code.
    pub(crate) fn to_bits(&self, value: &Value) -> u64 {
        let bits = match (self, value) {
            (Type::Real, Value::Real(x)) => u64::from((*x as f32).to_bits()),
            (_, Value::Real(x)) => x.to_bits(),
            (_, Value::Str(s)) => s.chars().next().map_or(0, |c| u32::from(c).into()),
            (_, value) => convert(&Type::LINT, value.clone())
                .ok()
                .and_then(|value| value.bits())
                .unwrap_or(0),
        };
        bits & low_bits(self.bytes().unwrap_or(0) * 8)
    }

    /// The value that has these bits: what [`Type::to_bits`] makes of it.
    pub(crate) fn value_of_bits(&self, bits: u64) -> Value {
        let value = match self {
            Type::Bool => return Value::Bool(bits & 1 == 1),
            Type::Real => return Value::Real(f32::from_bits(bits as u32).into()),
            Type::LReal => return Value::Real(f64::from_bits(bits)),
            Type::Char(_) => {
                let c = char::from_u32(bits as u32).unwrap_or('\0');
                return Value::Str(c.into());
            }
            Type::Int {
                bits: size, signed, ..
            } => return fit(bits as i64, *size, *signed),
            // The others are numbers with a sign.
            other => wrap(bits as i64, (other.bytes().unwrap_or(8) * 8) as u8, true),
        };
        convert(self, Value::Int(value)).unwrap_or_else(|_| self.zero())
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
    /// the characters it has room for, and what is outside of a subrange is an error. Numbers,
    /// conditions and durations go into one another; a date, a time of day, a string, an array
    /// or a structure only into its like.
    pub fn coerce(&self, value: Value) -> Result<Value, String> {
        let mismatch = |value: &Value| format!("{} does not go into {}", value.kind(), self.name());
        Ok(match self {
            Type::Bool => match &value {
                Value::Bool(_) => value,
                Value::Int(_) | Value::Big(_) => Value::Bool(value != Value::Int(0)),
                _ => return Err(mismatch(&value)),
            },
            Type::Int {
                bits,
                signed,
                declared,
            } => {
                let held = match &value {
                    Value::Int(n) | Value::Time(n) | Value::LTime(n) => fit(*n, *bits, *signed),
                    Value::Big(n) => fit(*n as i64, *bits, *signed),
                    Value::Bool(b) => Value::Int(i64::from(*b)),
                    Value::Real(x) if (*bits, *signed) == (64, false) && *x > 0.0 => nearest(*x),
                    Value::Real(x) => fit(round(*x), *bits, *signed),
                    _ => return Err(mismatch(&value)),
                };
                if let Some((low, high)) = declared.range.as_deref() {
                    let n = exact(&value).or(exact(&held)).unwrap_or(*low);
                    if !(*low..=*high).contains(&n) {
                        return Err(format!("{n} is outside {low}..{high}"));
                    }
                }
                held
            }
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

/// Whether the standard has a conversion take the bits of a value and not its number: between a
/// real number and the bit string of its size, and from a number with a sign to a longer bit
/// string.
pub(crate) fn copies_bits(from: &Type, to: &Type) -> bool {
    let word = |ty: &Type| match ty {
        Type::Int { bits, declared, .. } if declared.is_word => Some(*bits),
        _ => None,
    };
    match (from, to) {
        (Type::Real, other) | (other, Type::Real) => word(other) == Some(32),
        (Type::LReal, other) | (other, Type::LReal) => word(other) == Some(64),
        (
            Type::Int {
                bits, signed: true, ..
            },
            to,
        ) => word(to).is_some_and(|size| size > *bits),
        _ => false,
    }
}

/// `value`, of type `from`, with its bits as the lowest ones of a value of type `to`: the others
/// are 0.
pub(crate) fn transfer(from: &Type, to: &Type, value: Value) -> Result<Value, String> {
    Ok(to.value_of_bits(from.to_bits(&from.coerce(value)?)))
}

/// The value of a literal of type `ty`, such as `INT#5`: one that the type does not have is an
/// error. With `bits`, the literal gives its base, `INT#16#FFFF`, and so the bits of its value.
pub(crate) fn literal_of(ty: &Type, value: Value, bits: bool) -> Result<Value, String> {
    let fits = match (ty, &value) {
        (Type::Bool, Value::Int(n)) => matches!(n, 0 | 1),
        (Type::Bool, Value::Bool(_)) => true,
        (_, Value::Bool(_)) | (Type::Int { .. }, Value::Real(_)) => false,
        (Type::Int { bits: size, .. }, _) => {
            let n = exact(&value).unwrap_or(0);
            let (low, high) = ty.limits().unwrap_or_default();
            (low..=high).contains(&n) || (bits && (0..1 << size).contains(&n))
        }
        (Type::Char(_), Value::Int(_)) => return convert(ty, value),
        _ => true,
    };
    if !fits {
        return Err(format!("{} has no value {value}", ty.name()));
    }
    ty.coerce(value)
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

/// A number as a real one; what is no number stays as it is.
pub(crate) fn real(precision: Precision, value: Value) -> Value {
    let Some(x) = value.as_f64().filter(|_| !matches!(value, Value::Bool(_))) else {
        return value;
    };
    Value::Real(match precision {
        Precision::Single => f64::from(x as f32),
        Precision::Double => x,
        Precision::Decimal => (x as f32).to_string().parse().unwrap_or(x),
    })
}

/// Whether `value` is one from `low` to `high`; `None` when it cannot be compared with them.
pub(crate) fn within(value: &Value, low: &Value, high: &Value) -> Option<bool> {
    let (low, high) = (compare(value, low).ok()?, compare(value, high).ok()?);
    Some(low.is_some_and(Ordering::is_ge) && high.is_some_and(Ordering::is_le))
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
            if matches!(
                (&left, &right),
                (Value::Array(_), Value::Array(_))
                    | (Value::Record(_), Value::Record(_))
                    | (Value::Ref(_), Value::Ref(_))
            ) =>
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
        assert_eq!(Type::UINT.coerce(Value::Real(2.5)), Ok(Value::Int(2)));
        assert_eq!(Type::UINT.coerce(Value::Real(3.5)), Ok(Value::Int(4)));
        assert_eq!(Type::INT.coerce(Value::Real(-2.5)), Ok(Value::Int(-2)));
        assert_eq!(Type::DINT.coerce(Value::Real(f64::NAN)), Ok(Value::Int(0)));
        assert_eq!(Type::Bool.coerce(Value::Int(2)), Ok(Value::Bool(true)));
        assert!(Type::Bool.coerce(Value::Real(1.0)).is_err());
        assert!(Type::INT.coerce(Value::Str("1".into())).is_err());
    }

    #[test]
    fn days_of_the_calendar() {
        let days_of = |year, month, day| date_of(year, month, day).map(|ms| ms / DAY_MS);
        assert_eq!(days_of(1970, 1, 1), Some(0));
        assert_eq!(days_of(2000, 2, 29), Some(11_016));
        assert_eq!(days_of(2026, 12, 16), Some(20_803));
        assert_eq!(days_of(1969, 12, 31), Some(-1));
        // Every day there and back, over the leap years of four centuries.
        let mut days = days_of(1899, 12, 31).unwrap();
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
                    assert_eq!(days_of(year, month, day), Some(days));
                    assert_eq!(date_parts(days * DAY_MS), [year, month, day]);
                }
            }
        }
        for (year, month, day) in [(2026, 2, 29), (2100, 2, 29), (2026, 13, 1), (2026, 4, 31)] {
            assert_eq!(days_of(year, month, day), None, "{year}-{month}-{day}");
        }
        assert_eq!(days_of(0, 1, 1), None);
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
