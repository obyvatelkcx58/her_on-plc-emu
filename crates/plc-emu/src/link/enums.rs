use std::net::SocketAddr;

use plc_emu_st::Value;
use serde::{Deserialize, Serialize};

/// How a process that runs a part of a site meets those that run the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// It is the main part, and the others join it at this address.
    Listen(SocketAddr),
    /// It joins the main part at this address, such as `10.0.0.1:7084`.
    Join(String),
    /// It is the main part, and starts the others itself, each for the devices named.
    Split(Vec<Vec<String>>),
}

/// A value on its way: a number as its bits, so that it arrives as it left.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Cell {
    Bits(u64),
    Text(String),
}

impl Cell {
    pub(super) fn of(value: &Value) -> Cell {
        match value {
            Value::Bool(flag) => Cell::Bits(u64::from(*flag)),
            Value::Int(n)
            | Value::Time(n)
            | Value::Date(n)
            | Value::Tod(n)
            | Value::Dt(n)
            | Value::LTime(n)
            | Value::LTod(n)
            | Value::LDt(n) => Cell::Bits(*n as u64),
            Value::Big(n) => Cell::Bits(*n),
            Value::Real(x) => Cell::Bits(x.to_bits()),
            Value::Str(text) => Cell::Text(text.clone()),
            // Never: they come an element and a member at a time, and references stay home.
            Value::Array(_) | Value::Record(_) | Value::Ref(_) => Cell::Bits(0),
        }
    }

    /// The value, of the kind `like` is.
    pub(super) fn value(&self, like: &Value) -> Option<Value> {
        Some(match (self, like) {
            (Cell::Bits(bits), Value::Bool(_)) => Value::Bool(*bits != 0),
            // A ULINT above 2^63 takes its own kind where it is stored.
            (Cell::Bits(bits), Value::Int(_)) => Value::Int(*bits as i64),
            (Cell::Bits(bits), Value::Big(_)) if *bits > i64::MAX as u64 => Value::Big(*bits),
            (Cell::Bits(bits), Value::Big(_)) => Value::Int(*bits as i64),
            (Cell::Bits(bits), Value::LTime(_)) => Value::LTime(*bits as i64),
            (Cell::Bits(bits), Value::LTod(_)) => Value::LTod(*bits as i64),
            (Cell::Bits(bits), Value::LDt(_)) => Value::LDt(*bits as i64),
            (Cell::Bits(bits), Value::Time(_)) => Value::Time(*bits as i64),
            (Cell::Bits(bits), Value::Date(_)) => Value::Date(*bits as i64),
            (Cell::Bits(bits), Value::Tod(_)) => Value::Tod(*bits as i64),
            (Cell::Bits(bits), Value::Dt(_)) => Value::Dt(*bits as i64),
            (Cell::Bits(bits), Value::Real(_)) => Value::Real(f64::from_bits(*bits)),
            (Cell::Text(text), Value::Str(_)) => Value::Str(text.clone()),
            _ => return None,
        })
    }
}
