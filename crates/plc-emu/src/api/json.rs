use plc_emu_st::Value;
use serde_json::{Value as Json_, json};

use crate::site;

/// A program's value as JSON: a duration as `T#..ms`, a date or a time of day as its literal.
pub fn to_json(value: &Value) -> Json_ {
    match value {
        Value::Bool(b) => json!(b),
        Value::Int(n) => json!(n),
        Value::Big(n) => json!(n),
        Value::Real(x) if x.is_finite() => json!(x),
        Value::Real(_) => Json_::Null,
        Value::Time(_)
        | Value::Date(_)
        | Value::Tod(_)
        | Value::Dt(_)
        | Value::LTime(_)
        | Value::LTod(_)
        | Value::LDt(_) => json!(value.to_string()),
        Value::Str(s) => json!(s),
        Value::Array(items) | Value::Record(items) => {
            Json_::Array(items.iter().map(to_json).collect())
        }
        Value::Ref(_) => json!(value.to_string()),
    }
}

/// JSON as a program's value: `"T#5s"` is a duration, `"DT#2026-12-16-14:30:00"` a date and
/// time.
pub fn from_json(value: &Json_) -> Result<Value, String> {
    Ok(match value {
        Json_::Bool(b) => Value::Bool(*b),
        Json_::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => Value::Int(i),
            (None, Some(u)) => Value::Big(u),
            (None, None) => Value::Real(n.as_f64().unwrap_or(0.0)),
        },
        Json_::String(text) => site::literal(text).unwrap_or_else(|| Value::Str(text.clone())),
        Json_::Array(items) => Value::Array(items.iter().map(from_json).collect::<Result<_, _>>()?),
        other => return Err(format!("{other} is not a value a program holds")),
    })
}
