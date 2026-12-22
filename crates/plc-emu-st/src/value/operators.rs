use std::cmp::Ordering;

use crate::{
    ast::{BinOp, UnOp},
    value::{Address, Clock, Value, exact, fit, round, timed, unsigned, whole, wide},
};

/// `left` against `right`: `None` when one of them is not a number (NaN). The error is `()`
/// when the two cannot be compared at all.
pub(super) fn compare(left: &Value, right: &Value) -> Result<Option<Ordering>, ()> {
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
