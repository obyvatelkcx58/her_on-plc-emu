use std::cmp::Ordering;

use crate::{
    ast::BinOp,
    code::Precision,
    value::{Value, compare},
};

/// To the nearest integer, halves to the even one; what is not a number is 0.
pub(crate) fn round(x: f64) -> i64 {
    if x.is_nan() {
        0
    } else {
        x.round_ties_even() as i64
    }
}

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
pub(super) fn wide(op: BinOp, a: i128, b: i128) -> Result<Value, String> {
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
