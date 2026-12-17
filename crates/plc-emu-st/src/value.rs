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
    /// `REAL` or `LREAL`.
    Real(f64),
    /// `TIME`, in milliseconds.
    Time(i64),
    /// `DATE`: the milliseconds from the start of 1970 to its midnight.
    Date(i64),
    /// `TIME_OF_DAY`: the milliseconds since midnight.
    Tod(i64),
    /// `DATE_AND_TIME`: the milliseconds since the start of 1970.
    Dt(i64),
    /// `STRING`.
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

/// `14:30:00` or `14:30:00.25` as the milliseconds since midnight.
fn parse_tod(text: &str) -> Option<i64> {
    let mut parts = text.splitn(3, ':');
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit()) && !part.is_empty();
    if !digits(hours) || !digits(minutes) || !digits(&seconds.replacen('.', "", 1)) {
        return None;
    }
    let (hours, minutes) = (hours.parse::<i64>().ok()?, minutes.parse::<i64>().ok()?);
    let seconds = seconds.parse::<f64>().ok()?;
    if hours > 23 || minutes > 59 || seconds >= 60.0 {
        return None;
    }
    Some(hours * 3_600_000 + minutes * 60_000 + (seconds * 1000.0).round() as i64)
}

/// `2026-12-16-14:30:00` as the milliseconds since the start of 1970.
fn parse_dt(text: &str) -> Option<i64> {
    let (date, tod) = text.split_at_checked(text.rfind('-')?)?;
    Some(parse_date(date)? + parse_tod(&tod[1..])?)
}

/// What comes after the `#` of a literal of dates, for the word before it: `D#2026-12-16`,
/// `TOD#14:30:00`, `DT#2026-12-16-14:30:00`, and their long and `L` names. `None` when the
/// word is not of dates; an error when what follows is no such date or time.
pub fn date_literal(word: &str, text: &str) -> Option<Result<Value, String>> {
    let text = text.replace('_', "");
    let (value, like) = match word {
        "D" | "DATE" | "LD" | "LDATE" => (parse_date(&text).map(Value::Date), "D#2026-12-16"),
        "TOD" | "TIME_OF_DAY" | "LTOD" | "LTIME_OF_DAY" => {
            (parse_tod(&text).map(Value::Tod), "TOD#14:30:00")
        }
        "DT" | "DATE_AND_TIME" | "LDT" | "LDATE_AND_TIME" => {
            (parse_dt(&text).map(Value::Dt), "DT#2026-12-16-14:30:00")
        }
        _ => return None,
    };
    Some(value.ok_or_else(|| format!("{word}#{text} is not a literal such as {like}")))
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
            Value::Int(_) => "an integer",
            Value::Real(_) => "a real number",
            Value::Time(_) => "a duration",
            Value::Date(_) => "a date",
            Value::Tod(_) => "a time of day",
            Value::Dt(_) => "a date and time",
            Value::Str(_) => "a string",
            Value::Array(_) => "an array",
            Value::Record(_) => "a structure",
            Value::Ref(_) => "a reference",
        }
    }

    /// As a number: a `BOOL` is 0 or 1, a duration its milliseconds.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Bool(b) => Some(f64::from(u8::from(*b))),
            Value::Int(n) | Value::Time(n) => Some(*n as f64),
            Value::Real(x) => Some(*x),
            _ => None,
        }
    }

    /// As an integer: a real number is rounded.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Bool(b) => Some(i64::from(*b)),
            Value::Int(n) | Value::Time(n) => Some(*n),
            Value::Real(x) => Some(round(*x)),
            _ => None,
        }
    }

    /// As a condition: an integer is true when it is not 0.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Int(n) => Some(*n != 0),
            _ => None,
        }
    }
}

/// `14:30:00`, with the milliseconds when there are some.
fn write_tod(f: &mut fmt::Formatter<'_>, ms: i64) -> fmt::Result {
    let [hours, minutes, seconds, rest] = tod_parts(ms);
    write!(f, "{hours:02}:{minutes:02}:{seconds:02}")?;
    match rest {
        0 => Ok(()),
        rest => write!(f, ".{rest:03}"),
    }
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
            Value::Real(x) => write!(f, "{x}"),
            Value::Time(ms) => write!(f, "T#{ms}ms"),
            Value::Date(ms) => {
                let (year, month, day) = civil_from_days(ms.div_euclid(DAY_MS));
                write!(f, "D#{year:04}-{month:02}-{day:02}")
            }
            Value::Tod(ms) => {
                f.write_str("TOD#")?;
                write_tod(f, *ms)
            }
            Value::Dt(ms) => {
                let (year, month, day) = civil_from_days(ms.div_euclid(DAY_MS));
                write!(f, "DT#{year:04}-{month:02}-{day:02}-")?;
                write_tod(f, ms.rem_euclid(DAY_MS))
            }
            Value::Str(s) => f.write_str(s),
            Value::Array(items) => list(f, items, "[", "]"),
            Value::Record(items) => list(f, items, "(", ")"),
            Value::Ref(None) => f.write_str("NULL"),
            Value::Ref(Some(_)) => f.write_str("a reference"),
        }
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
    /// `DATE`.
    Date,
    /// `TIME_OF_DAY`, `TOD`.
    Tod,
    /// `DATE_AND_TIME`, `DT`.
    Dt,
    /// `STRING`.
    Str,
    /// `CHAR`, `WCHAR`: a string of one character.
    Char,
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
            "TIME" | "LTIME" => Type::Time,
            "DATE" | "LDATE" => Type::Date,
            "TIME_OF_DAY" | "TOD" | "LTIME_OF_DAY" | "LTOD" => Type::Tod,
            "DATE_AND_TIME" | "DT" | "LDATE_AND_TIME" | "LDT" => Type::Dt,
            "STRING" | "WSTRING" => Type::Str,
            "CHAR" | "WCHAR" => Type::Char,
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
            Type::Date => "DATE".into(),
            Type::Tod => "TIME_OF_DAY".into(),
            Type::Dt => "DATE_AND_TIME".into(),
            Type::Str => "STRING".into(),
            Type::Char => "CHAR".into(),
            Type::Ref(to) => format!("REF_TO {}", to.name()),
            Type::Alias(to) => format!("REFERENCE TO {}", to.name()),
            Type::Interface(_) => "an interface".into(),
            Type::Open { elem, .. } => format!("ARRAY[*] OF {}", elem.name()),
            Type::Array { elem, .. } => format!("ARRAY OF {}", elem.name()),
            Type::Struct(_) => "a structure".into(),
            Type::Enum(_) => "an enumeration".into(),
            Type::Fb(_) => "a function block".into(),
            Type::StdFb(kind) => kind.name().into(),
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
            Type::Date => Value::Date(0),
            Type::Tod => Value::Tod(0),
            Type::Dt => Value::Dt(0),
            Type::Str => Value::Str(String::new()),
            Type::Char => Value::Str("\0".into()),
            Type::Ref(_) | Type::Alias(_) | Type::Interface(_) | Type::Open { .. } => {
                Value::Ref(None)
            }
            Type::Array { len, elem, .. } => Value::Array(vec![elem.zero(); *len]),
            Type::Struct(_) | Type::Fb(_) | Type::StdFb(_) => Value::Record(Vec::new()),
        }
    }

    /// `value` as a variable of this type holds it. An integer wraps to the type's bits, a real
    /// number going into an integer is rounded, a `REAL` keeps 32 bits of precision. Numbers,
    /// conditions and durations go into one another; a date, a time of day, a string, an array
    /// or a structure only into its like.
    pub fn coerce(&self, value: Value) -> Result<Value, String> {
        let mismatch = |value: &Value| format!("{} does not go into {}", value.kind(), self.name());
        Ok(match self {
            Type::Bool => Value::Bool(match &value {
                Value::Bool(b) => *b,
                Value::Int(n) => *n != 0,
                _ => return Err(mismatch(&value)),
            }),
            Type::Int { bits, signed } => {
                let n = match &value {
                    Value::Int(n) | Value::Time(n) => *n,
                    Value::Bool(b) => i64::from(*b),
                    Value::Real(x) => round(*x),
                    _ => return Err(mismatch(&value)),
                };
                Value::Int(wrap(n, *bits, *signed))
            }
            Type::Enum(_) => Value::Int(match &value {
                Value::Int(n) => *n,
                Value::Bool(b) => i64::from(*b),
                Value::Real(x) => round(*x),
                _ => return Err(mismatch(&value)),
            }),
            Type::Real => match value.as_f64() {
                Some(x) => Value::Real(f64::from(x as f32)),
                None => return Err(mismatch(&value)),
            },
            Type::LReal => match value.as_f64() {
                Some(x) => Value::Real(x),
                None => return Err(mismatch(&value)),
            },
            Type::Time => Value::Time(match &value {
                Value::Time(ms) | Value::Int(ms) => *ms,
                Value::Real(x) => round(*x),
                _ => return Err(mismatch(&value)),
            }),
            Type::Date => match value {
                Value::Date(_) => value,
                other => return Err(mismatch(&other)),
            },
            Type::Tod => match value {
                Value::Tod(_) => value,
                other => return Err(mismatch(&other)),
            },
            Type::Dt => match value {
                Value::Dt(_) => value,
                other => return Err(mismatch(&other)),
            },
            Type::Str => match value {
                Value::Str(_) => value,
                other => return Err(mismatch(&other)),
            },
            Type::Char => match value {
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
/// of day is the milliseconds since midnight, as a duration is its milliseconds. A date and
/// time gives its date and its time of day, a date the date and time of its midnight. A number
/// gives the character of that code, a string its first one.
pub fn convert(to: &Type, value: Value) -> Result<Value, String> {
    let number = matches!(
        to,
        Type::Int { .. } | Type::Real | Type::LReal | Type::Enum(_)
    );
    match (to, value) {
        (Type::Str, Value::Str(s)) => Ok(Value::Str(s)),
        (Type::Char, Value::Str(s)) => Ok(Value::Str(s.chars().next().unwrap_or('\0').into())),
        (Type::Char, Value::Int(n)) => u32::try_from(n)
            .ok()
            .and_then(char::from_u32)
            .map(|c| Value::Str(c.into()))
            .ok_or_else(|| format!("no character has the code {n}")),
        (Type::Str, other) => Ok(Value::Str(other.to_string())),
        (Type::Date, Value::Dt(ms)) => Ok(Value::Date(ms - ms.rem_euclid(DAY_MS))),
        (Type::Tod, Value::Dt(ms) | Value::Time(ms)) => Ok(Value::Tod(ms.rem_euclid(DAY_MS))),
        (Type::Dt, Value::Date(ms)) => Ok(Value::Dt(ms)),
        (Type::Time, Value::Tod(ms)) => Ok(Value::Time(ms)),
        (Type::Date | Type::Dt | Type::Tod, value @ (Value::Int(_) | Value::Real(_))) => {
            let x = value.as_f64().unwrap_or(0.0);
            Ok(match to {
                Type::Tod => Value::Tod(round(x).rem_euclid(DAY_MS)),
                Type::Dt => Value::Dt(round(x * 1000.0)),
                _ => {
                    let ms = round(x * 1000.0);
                    Value::Date(ms - ms.rem_euclid(DAY_MS))
                }
            })
        }
        (to, Value::Tod(ms)) if number => to.coerce(Value::Int(ms)),
        (Type::Int { .. } | Type::Enum(_), Value::Date(ms) | Value::Dt(ms)) => {
            to.coerce(Value::Int(ms.div_euclid(1000)))
        }
        (to, Value::Date(ms) | Value::Dt(ms)) if number => {
            to.coerce(Value::Real(ms as f64 / 1000.0))
        }
        (to @ (Type::Date | Type::Tod | Type::Dt), Value::Str(s)) => {
            let text = s.trim().to_ascii_uppercase();
            let (word, body) = match (text.split_once('#'), to) {
                (Some((word, body)), _) => (word, body),
                (None, Type::Date) => ("D", text.as_str()),
                (None, Type::Tod) => ("TOD", text.as_str()),
                (None, _) => ("DT", text.as_str()),
            };
            let parsed =
                date_literal(word, body).ok_or_else(|| format!("'{s}' is not {}", to.name()))??;
            to.coerce(parsed)
        }
        (to, Value::Str(s)) => {
            let text = s.trim();
            let parsed = match to {
                Type::Bool => match text.to_ascii_uppercase().as_str() {
                    "TRUE" | "1" => Some(Value::Bool(true)),
                    "FALSE" | "0" => Some(Value::Bool(false)),
                    _ => None,
                },
                Type::Int { .. } | Type::Enum(_) | Type::Time => text.parse().ok().map(Value::Int),
                Type::Real | Type::LReal => text.parse().ok().map(Value::Real),
                _ => None,
            };
            let parsed = parsed.ok_or_else(|| format!("'{s}' is not {}", to.name()))?;
            to.coerce(parsed)
        }
        (to, other) => to.coerce(other),
    }
}

/// `left` against `right`: `None` when one of them is not a number (NaN). The error is `()`
/// when the two cannot be compared at all.
fn compare(left: &Value, right: &Value) -> Result<Option<Ordering>, ()> {
    match (left, right) {
        (Value::Int(a), Value::Int(b))
        | (Value::Time(a), Value::Time(b))
        | (Value::Date(a), Value::Date(b))
        | (Value::Tod(a), Value::Tod(b))
        | (Value::Dt(a), Value::Dt(b)) => Ok(Some(a.cmp(b))),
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
        _ => match (left.as_f64(), right.as_f64()) {
            (Some(a), Some(b)) => Ok(a.partial_cmp(&b)),
            _ => Err(()),
        },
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
    use Value::{Bool, Date, Dt, Int, Real, Time, Tod};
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
            (Int(a), Int(b)) => Int(match op {
                BinOp::Add => a.wrapping_add(*b),
                BinOp::Sub => a.wrapping_sub(*b),
                BinOp::Mul => a.wrapping_mul(*b),
                BinOp::Div if *b == 0 => return Err("division by zero".into()),
                BinOp::Div => a.wrapping_div(*b),
                _ if *b == 0 => 0,
                _ => a.wrapping_rem(*b),
            }),
            (Time(a), Time(b)) => match op {
                BinOp::Add => Time(a.wrapping_add(*b)),
                BinOp::Sub => Time(a.wrapping_sub(*b)),
                BinOp::Div if *b == 0 => return Err("division by zero".into()),
                BinOp::Div => Real(*a as f64 / *b as f64),
                _ => return Err(bad(&left, &right)),
            },
            (Dt(a), Time(b)) => match op {
                BinOp::Add => Dt(a.wrapping_add(*b)),
                BinOp::Sub => Dt(a.wrapping_sub(*b)),
                _ => return Err(bad(&left, &right)),
            },
            (Tod(a), Time(b)) => match op {
                BinOp::Add => Tod(a.wrapping_add(*b).rem_euclid(DAY_MS)),
                BinOp::Sub => Tod(a.wrapping_sub(*b).rem_euclid(DAY_MS)),
                _ => return Err(bad(&left, &right)),
            },
            (Date(a), Date(b)) | (Tod(a), Tod(b)) | (Dt(a), Dt(b)) if op == BinOp::Sub => {
                Time(a.wrapping_sub(*b))
            }
            (Time(a), Int(_) | Real(_)) => {
                let factor = right.as_f64().unwrap_or(0.0);
                match op {
                    BinOp::Mul => Time(round(*a as f64 * factor)),
                    BinOp::Div if factor == 0.0 => return Err("division by zero".into()),
                    BinOp::Div => Time(round(*a as f64 / factor)),
                    _ => return Err(bad(&left, &right)),
                }
            }
            (Int(_) | Real(_), Time(b)) if op == BinOp::Mul => {
                Time(round(left.as_f64().unwrap_or(0.0) * *b as f64))
            }
            (Int(_) | Real(_), Int(_) | Real(_)) => {
                let (a, b) = (left.as_f64().unwrap_or(0.0), right.as_f64().unwrap_or(0.0));
                Real(match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div => a / b,
                    _ => a % b,
                })
            }
            _ => return Err(bad(&left, &right)),
        },
        BinOp::Pow => match (&left, &right) {
            (Int(_) | Real(_), Int(_) | Real(_)) => Real(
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
            _ => match (left.as_bool(), right.as_bool()) {
                (Some(a), Some(b)) => Bool(match op {
                    BinOp::And => a && b,
                    BinOp::Or => a || b,
                    _ => a != b,
                }),
                _ => return Err(bad(&left, &right)),
            },
        },
    })
}

/// `op value`. `NOT` of an integer flips its bits; `width` is the integer's type, bits and
/// sign, when the program tells, so that `NOT` of a `WORD` stays a `WORD`.
pub fn unary(op: UnOp, value: Value, width: Option<(u8, bool)>) -> Result<Value, String> {
    match (op, value) {
        (UnOp::Neg, Value::Int(n)) => Ok(Value::Int(n.wrapping_neg())),
        (UnOp::Neg, Value::Real(x)) => Ok(Value::Real(-x)),
        (UnOp::Neg, Value::Time(ms)) => Ok(Value::Time(ms.wrapping_neg())),
        (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
        (UnOp::Not, Value::Int(n)) => Ok(Value::Int(match width {
            Some((bits, signed)) => wrap(!n, bits, signed),
            None => !n,
        })),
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
            convert(&Type::Str, dt.clone()),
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
            convert(&Type::Str, Value::Int(42)),
            Ok(Value::Str("42".into()))
        );
        assert_eq!(
            convert(&Type::Str, Value::Bool(true)),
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
}
