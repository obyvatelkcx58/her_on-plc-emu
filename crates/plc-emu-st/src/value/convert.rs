use crate::value::{Clock, MS_NS, Type, Value, date_literal, exact, round, timed, unsigned};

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
