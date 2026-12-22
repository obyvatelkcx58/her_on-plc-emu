use std::fmt;

use crate::value::{Clock, DAY_MS, MS_NS, SECOND_NS, round, write_date, write_tod};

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
    pub(super) fn clock(&self) -> Option<(Clock, i64, bool)> {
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
    pub(super) fn span(&self) -> Option<(Clock, i128)> {
        let (clock, n, long) = self.clock()?;
        let unit = if long { 1 } else { MS_NS };
        Some((clock, i128::from(n) * i128::from(unit)))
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
