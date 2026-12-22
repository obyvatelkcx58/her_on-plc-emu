use plc_emu_st::Value;
use serde::{Deserialize, Serialize};

/// A program's value in the file. A duration is `{ "ms": 5000 }`, an `LTIME` `{ "ns": 5 }`,
/// and a date or a time of day `{ "at": "DT#2026-12-16-14:30:00" }`: no text is taken for one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Stored {
    Flag(bool),
    Whole(i64),
    /// A `ULINT` above 2^63.
    Large(u64),
    Number(f64),
    Text(String),
    Time {
        ms: i64,
    },
    LongTime {
        ns: i64,
    },
    Moment {
        at: String,
    },
}

impl Stored {
    pub(super) fn of(value: &Value) -> Option<Stored> {
        Some(match value {
            Value::Bool(flag) => Stored::Flag(*flag),
            Value::Int(n) => Stored::Whole(*n),
            Value::Big(n) => Stored::Large(*n),
            Value::Real(x) if x.is_finite() => Stored::Number(*x),
            Value::Time(ms) => Stored::Time { ms: *ms },
            Value::LTime(ns) => Stored::LongTime { ns: *ns },
            Value::Date(_) | Value::Tod(_) | Value::Dt(_) | Value::LTod(_) | Value::LDt(_) => {
                Stored::Moment {
                    at: value.to_string(),
                }
            }
            Value::Str(text) => Stored::Text(text.clone()),
            Value::Real(_) | Value::Array(_) | Value::Record(_) | Value::Ref(_) => return None,
        })
    }

    pub(super) fn value(&self) -> Option<Value> {
        Some(match self {
            Stored::Flag(flag) => Value::Bool(*flag),
            Stored::Whole(n) => Value::Int(*n),
            Stored::Large(n) => Value::Big(*n),
            Stored::Number(x) => Value::Real(*x),
            Stored::Text(text) => Value::Str(text.clone()),
            Stored::Time { ms } => Value::Time(*ms),
            Stored::LongTime { ns } => Value::LTime(*ns),
            Stored::Moment { at } => {
                crate::site::literal(at).filter(|v| !matches!(v, Value::Time(_)))?
            }
        })
    }
}
