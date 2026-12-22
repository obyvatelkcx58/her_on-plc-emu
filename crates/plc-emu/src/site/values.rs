use anyhow::{Context as _, Result, bail};
use plc_emu_core::Scalar;
use plc_emu_st::Value;

/// A value of the site as a program's value: a `T#` string is a duration, a `D#`, `TOD#` or
/// `DT#` one a date, a time of day or both.
pub fn value(value: &toml::Value) -> Result<Value> {
    Ok(match value {
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Integer(n) => Value::Int(*n),
        toml::Value::Float(x) => Value::Real(*x),
        toml::Value::String(text) => literal(text).unwrap_or_else(|| Value::Str(text.clone())),
        toml::Value::Array(items) => {
            Value::Array(items.iter().map(self::value).collect::<Result<_>>()?)
        }
        other => bail!(
            "{other} is not a value a program holds: give a number, TRUE or FALSE, a string, T#5s or a list"
        ),
    })
}

/// The milliseconds of a duration written `T#1m30s` or `TIME#500ms`.
pub fn duration(text: &str) -> Option<i64> {
    let upper = text.trim().to_uppercase();
    if !(upper.starts_with("T#") || upper.starts_with("TIME#") || upper.starts_with("LTIME#")) {
        return None;
    }
    let tokens = plc_emu_st::lexer::tokens(&upper, "value").ok()?;
    match tokens.first().map(|t| &t.0) {
        Some(plc_emu_st::lexer::Tok::Time(Value::Time(ms))) => Some(*ms),
        Some(plc_emu_st::lexer::Tok::Time(Value::LTime(ns))) => Some(ns.div_euclid(1_000_000)),
        _ => None,
    }
}

/// The value of a text that is a literal of a duration, of a date or of a time of day and
/// nothing else: `T#1m30s`, `D#2026-12-16`, `TOD#14:30:00`, `DT#2026-12-16-14:30:00`, and the
/// long ones, `LTOD#14:30:00.000000001`.
pub fn literal(text: &str) -> Option<Value> {
    if let Some(ms) = duration(text) {
        return Some(Value::Time(ms));
    }
    let upper = text.trim().to_uppercase();
    upper.split_once('#')?;
    let tokens = plc_emu_st::lexer::tokens(&upper, "value").ok()?;
    match tokens.as_slice() {
        [
            (plc_emu_st::lexer::Tok::Time(value), _),
            (plc_emu_st::lexer::Tok::Eof, _),
        ] => Some(value.clone()),
        _ => None,
    }
}

pub(super) fn params(table: &toml::Table) -> Result<Vec<(String, Value)>> {
    table
        .iter()
        .map(|(name, v)| Ok((name.clone(), value(v).with_context(|| name.clone())?)))
        .collect()
}

pub(super) fn initial(table: &toml::Table) -> Result<Vec<(String, Scalar)>> {
    table
        .iter()
        .map(|(name, v)| Ok((name.clone(), scalar(v).with_context(|| name.clone())?)))
        .collect()
}

/// A value of a map as a site or a scenario gives it: a number, `true` or `false`, or text.
pub(crate) fn scalar(value: &toml::Value) -> Result<Scalar> {
    Ok(match value {
        toml::Value::Boolean(b) => Scalar::Number(f64::from(u8::from(*b))),
        toml::Value::Integer(n) => Scalar::Number(*n as f64),
        toml::Value::Float(x) => Scalar::Number(*x),
        toml::Value::String(text) => Scalar::Text(text.clone()),
        other => bail!("{other} is not a number, true, false or text"),
    })
}
