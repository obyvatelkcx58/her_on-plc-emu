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
    /// `STRING`.
    Str(String),
    /// An array, its elements in order.
    Array(Vec<Value>),
    /// A structure or a function block instance: its members in the order they are declared.
    Record(Vec<Value>),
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
            Value::Str(_) => "a string",
            Value::Array(_) => "an array",
            Value::Record(_) => "a structure",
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
            Value::Str(s) => f.write_str(s),
            Value::Array(items) => list(f, items, "[", "]"),
            Value::Record(items) => list(f, items, "(", ")"),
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
    /// `STRING`.
    Str,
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
    /// A function block of the program, by its number in the machine.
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
            "STRING" | "WSTRING" => Type::Str,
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
            Type::Str => "STRING".into(),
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
            Type::Array { .. } | Type::Struct(_) | Type::Fb(_) | Type::StdFb(_)
        )
    }

    /// Its value before anything is stored: zero, false, an empty string. A structure or a
    /// function block comes out empty: its members are the machine's to fill.
    pub fn zero(&self) -> Value {
        match self {
            Type::Bool => Value::Bool(false),
            Type::Int { .. } | Type::Enum(_) => Value::Int(0),
            Type::Real | Type::LReal => Value::Real(0.0),
            Type::Time => Value::Time(0),
            Type::Str => Value::Str(String::new()),
            Type::Array { len, elem, .. } => Value::Array(vec![elem.zero(); *len]),
            Type::Struct(_) | Type::Fb(_) | Type::StdFb(_) => Value::Record(Vec::new()),
        }
    }

    /// `value` as a variable of this type holds it. An integer wraps to the type's bits, a real
    /// number going into an integer is rounded, a `REAL` keeps 32 bits of precision. Numbers,
    /// conditions and durations go into one another; a string, an array or a structure only
    /// into its like.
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
            Type::Str => match value {
                Value::Str(_) => value,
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
pub fn convert(to: &Type, value: Value) -> Result<Value, String> {
    match (to, value) {
        (Type::Str, Value::Str(s)) => Ok(Value::Str(s)),
        (Type::Str, other) => Ok(Value::Str(other.to_string())),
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
        (Value::Int(a), Value::Int(b)) | (Value::Time(a), Value::Time(b)) => Ok(Some(a.cmp(b))),
        (Value::Bool(a), Value::Bool(b)) => Ok(Some(a.cmp(b))),
        (Value::Str(a), Value::Str(b)) => Ok(Some(a.cmp(b))),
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
pub fn binary(op: BinOp, left: Value, right: Value) -> Result<Value, String> {
    use Value::{Bool, Int, Real, Time};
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
            if matches!(left, Value::Array(_) | Value::Record(_))
                || matches!(right, Value::Array(_) | Value::Record(_)) =>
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
